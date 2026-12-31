//! [V1-Must] Interruptible speech. The host supplies the actual audio sink.
use crate::{
    http::{self, VoiceHttp},
    policy::{now, Charge, Fallback},
    VoiceAttempt, VoiceAuth, VoiceAvailability, VoiceError, VoicePolicy,
};
use async_trait::async_trait;
use pet_core::{BillingSource, InterventionMode, PetId, ProviderId, RiskLevel};
use pet_security::{
    CustomPolicy, PermissionDecision, PermissionRequest, PermissionSource, Redactor, Rung,
};
use std::sync::{LazyLock, Mutex};
use tokio_util::sync::CancellationToken;

pub struct VoiceProfile {
    pub voice_id: String,
    rate: f32,
    pitch: f32,
    volume: f32,
}
impl VoiceProfile {
    pub fn new(voice_id: impl Into<String>, rate: f32, pitch: f32, volume: f32) -> Self {
        fn bound(value: f32, min: f32, max: f32, default: f32) -> f32 {
            if value.is_nan() {
                default
            } else {
                value.clamp(min, max)
            }
        }
        Self {
            voice_id: voice_id.into(),
            rate: bound(rate, 0.5, 2., 1.),
            pitch: bound(pitch, -12., 12., 0.),
            volume: bound(volume, 0., 1., 0.),
        }
    }
    pub fn rate(&self) -> f32 {
        self.rate
    }
    /// Semitones.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }
    pub fn volume(&self) -> f32 {
        self.volume
    }
}

pub struct TtsRequest {
    pub text: String,
    pub profile: VoiceProfile,
    pub pet_id: PetId,
}
pub struct TtsDescriptor {
    pub id: ProviderId,
    pub display_name: String,
    pub billing_source: BillingSource,
    pub usd_per_million_characters: f64,
}

#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn descriptor(&self) -> &TtsDescriptor;
    fn availability(&self) -> VoiceAvailability;
    async fn speak(&self, req: TtsRequest, cancel: CancellationToken) -> Result<(), VoiceError>;
    /// Synchronous, idempotent emergency stop.
    fn stop(&self);
}

#[derive(Clone, Default)]
pub struct UnconfiguredNativeTts;
#[async_trait]
impl TtsProvider for UnconfiguredNativeTts {
    fn descriptor(&self) -> &TtsDescriptor {
        static DESC: LazyLock<TtsDescriptor> = LazyLock::new(|| TtsDescriptor {
            id: ProviderId::new("windows-native").unwrap(),
            display_name: "Windows SAPI / WinRT".into(),
            billing_source: BillingSource::LocalFree,
            usd_per_million_characters: 0.,
        });
        &DESC
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::NotConfigured
    }
    async fn speak(&self, _: TtsRequest, _: CancellationToken) -> Result<(), VoiceError> {
        Err(VoiceError::NotConfigured)
    }
    fn stop(&self) { /* No native stream exists. */
    }
}

pub struct TtsController<'a> {
    provider: Box<dyn TtsProvider + 'a>,
    policy: &'a VoicePolicy<'a>,
    active: Mutex<PlaybackState>,
    last_attempt: Mutex<VoiceAttempt>,
    pub mode: InterventionMode,
    pub focus_or_fullscreen_dnd: bool,
    pub custom: CustomPolicy,
    /// Set only when this route is being used to replace a failed primary.
    pub fallback_from: Option<BillingSource>,
    pub allow_paid_fallback: bool,
}

enum PlaybackState {
    Idle,
    Speaking(CancellationToken),
    Stopped,
}

struct Utterance<'a, 'p> {
    controller: &'a TtsController<'p>,
    finished: bool,
}
impl Drop for Utterance<'_, '_> {
    fn drop(&mut self) {
        if !self.finished {
            self.controller.stop();
        }
        *self.controller.active.lock().unwrap() = PlaybackState::Idle;
    }
}

impl<'a> TtsController<'a> {
    pub fn new(provider: impl TtsProvider + 'a, policy: &'a VoicePolicy<'a>) -> Self {
        Self {
            provider: Box::new(provider),
            policy,
            active: Mutex::new(PlaybackState::Idle),
            last_attempt: Mutex::new(VoiceAttempt::default()),
            mode: InterventionMode::Standard,
            focus_or_fullscreen_dnd: false,
            custom: CustomPolicy::default(),
            fallback_from: None,
            allow_paid_fallback: false,
        }
    }
    pub fn last_attempt(&self) -> VoiceAttempt {
        *self.last_attempt.lock().unwrap()
    }
    pub fn availability(&self) -> VoiceAvailability {
        self.provider.availability()
    }

    /// Called by the host emergency hotkey. Keep the slot occupied until the
    /// previous future unwinds so its cleanup cannot stop the next utterance.
    pub fn stop(&self) {
        let mut active = self.active.lock().unwrap();
        if let PlaybackState::Speaking(token) = &*active {
            token.cancel();
            *active = PlaybackState::Stopped;
            self.provider.stop();
        }
    }

    pub async fn speak(
        &self,
        mut req: TtsRequest,
        cancel: CancellationToken,
    ) -> Result<(), VoiceError> {
        self.availability().check()?;
        if cancel.is_cancelled() {
            return Err(VoiceError::Cancelled);
        }
        let d = self.provider.descriptor();
        let decision = self.policy.gateway.evaluate(&PermissionRequest {
            source: PermissionSource::Agent,
            principal: req.pet_id.as_str(),
            skill_trust: Default::default(),
            mcp_server_reviewed: false,
            mcp_read_only: None,
            tool_id: "voice.tts",
            target_scope: d.id.as_str(),
            args: &serde_json::Value::Null,
            risk: RiskLevel::L1,
            rung: Rung::R2,
            mode: self.mode,
            custom: self.custom,
            focus_or_fullscreen_dnd: self.focus_or_fullscreen_dnd,
            now_ms: now(),
        });
        if decision != PermissionDecision::Allowed {
            return Err(VoiceError::Disabled);
        }
        req.text = Redactor::default().redact(&req.text);
        if req.text.trim().is_empty() {
            return Err(VoiceError::Protocol);
        }
        let chars = req.text.chars().count() as u64;
        let charge = Charge {
            id: &d.id,
            billing: d.billing_source,
            tokens: chars,
            cost: chars as f64 * d.usd_per_million_characters / 1_000_000.,
            fallback: self.fallback_from.map(|primary| Fallback {
                primary,
                allow_paid: self.allow_paid_fallback,
            }),
        };
        let token = cancel.child_token();
        {
            let mut active = self.active.lock().unwrap();
            if !matches!(*active, PlaybackState::Idle) {
                return Err(VoiceError::Busy);
            }
            *active = PlaybackState::Speaking(token.clone());
        }
        let mut guard = Utterance {
            controller: self,
            finished: true,
        };
        let mut attempt = VoiceAttempt::default();
        let result = self
            .policy
            .run(charge, &mut attempt, &token, async {
                guard.finished = false;
                let result = self.provider.speak(req, token.child_token()).await;
                guard.finished = result.is_ok();
                result
            })
            .await;
        attempt.error = result.as_ref().err().copied();
        *self.last_attempt.lock().unwrap() = attempt;
        result
    }
}

/// [V1-Optional] The sink must actually play the WAV and report playback errors.
#[async_trait]
pub trait WavPlayback: Send + Sync {
    async fn play(
        &self,
        wav: &[u8],
        profile: &VoiceProfile,
        cancel: CancellationToken,
    ) -> Result<(), VoiceError>;
    fn stop(&self);
}

struct HttpSpeech<'a> {
    descriptor: TtsDescriptor,
    http: VoiceHttp,
    model: String,
    sink: &'a dyn WavPlayback,
}
#[async_trait]
impl TtsProvider for HttpSpeech<'_> {
    fn descriptor(&self) -> &TtsDescriptor {
        &self.descriptor
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::Ready
    }
    async fn speak(&self, req: TtsRequest, cancel: CancellationToken) -> Result<(), VoiceError> {
        let request = self
            .http
            .post(&self.descriptor.id, "/audio/speech", &cancel)?
            .json(&serde_json::json!({
                "model": self.model, "input": req.text, "voice": req.profile.voice_id,
                "speed": req.profile.rate(), "response_format": "wav",
            }));
        let wav = http::send(request, &cancel).await?;
        if wav.len() <= 44 || !wav.starts_with(b"RIFF") || &wav[8..12] != b"WAVE" {
            return Err(VoiceError::Protocol);
        }
        self.sink.play(&wav, &req.profile, cancel).await
    }
    fn stop(&self) {
        self.sink.stop();
    }
}

/// [V1-Optional] A configured external provider owns its admission controller.
/// Use into_controller for pipeline wiring; the raw HTTP backend is private.
#[derive(Default)]
pub struct ExternalHttpTtsProvider<'a> {
    enabled: Option<TtsController<'a>>,
}
pub struct HttpTtsConfig<'a> {
    pub id: ProviderId,
    pub base_url: &'a str,
    pub auth: VoiceAuth,
    pub disclosed: bool,
    pub model: &'a str,
    pub usd_per_million_characters: f64,
}

impl<'a> ExternalHttpTtsProvider<'a> {
    pub fn enable(
        config: HttpTtsConfig<'_>,
        sink: &'a dyn WavPlayback,
        policy: &'a VoicePolicy<'a>,
    ) -> Result<Self, VoiceError> {
        if !config.disclosed {
            return Err(VoiceError::PrivacyUndisclosed);
        }
        if config.model.trim().is_empty() {
            return Err(VoiceError::NotConfigured);
        }
        let http = VoiceHttp::new(config.base_url, config.auth, config.disclosed)?;
        let descriptor = TtsDescriptor {
            id: config.id,
            display_name: "HTTP TTS".into(),
            billing_source: http.billing(),
            usd_per_million_characters: config.usd_per_million_characters,
        };
        let backend = HttpSpeech {
            descriptor,
            http,
            model: config.model.into(),
            sink,
        };
        Ok(Self {
            enabled: Some(TtsController::new(backend, policy)),
        })
    }
    pub fn into_controller(self) -> Result<TtsController<'a>, VoiceError> {
        self.enabled.ok_or(VoiceError::Disabled)
    }
}

#[async_trait]
impl TtsProvider for ExternalHttpTtsProvider<'_> {
    fn descriptor(&self) -> &TtsDescriptor {
        static DISABLED: LazyLock<TtsDescriptor> = LazyLock::new(|| TtsDescriptor {
            id: ProviderId::new("external-tts").unwrap(),
            display_name: "HTTP TTS".into(),
            billing_source: BillingSource::ApiPayAsYouGo,
            usd_per_million_characters: 0.,
        });
        self.enabled
            .as_ref()
            .map_or(&DISABLED, |c| c.provider.descriptor())
    }
    fn availability(&self) -> VoiceAvailability {
        self.enabled
            .as_ref()
            .map_or(VoiceAvailability::Disabled, TtsController::availability)
    }
    async fn speak(&self, req: TtsRequest, cancel: CancellationToken) -> Result<(), VoiceError> {
        self.enabled
            .as_ref()
            .ok_or(VoiceError::Disabled)?
            .speak(req, cancel)
            .await
    }
    fn stop(&self) {
        if let Some(c) = &self.enabled {
            c.stop();
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Default)]
pub struct NativeTts(pet_platform::speech::NativeSpeech);
#[cfg(windows)]
#[async_trait]
impl TtsProvider for NativeTts {
    fn descriptor(&self) -> &TtsDescriptor {
        UnconfiguredNativeTts.descriptor()
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::Ready
    }
    async fn speak(&self, req: TtsRequest, cancel: CancellationToken) -> Result<(), VoiceError> {
        let p = req.profile;
        self.0
            .speak(
                req.text,
                p.voice_id.clone(),
                p.rate(),
                p.pitch(),
                p.volume(),
                cancel.clone(),
            )
            .await
            .map_err(|_| VoiceError::Transport)?;
        if cancel.is_cancelled() {
            Err(VoiceError::Cancelled)
        } else {
            Ok(())
        }
    }
    fn stop(&self) {
        self.0.stop()
    }
}
#[cfg(not(windows))]
pub type NativeTts = UnconfiguredNativeTts;
