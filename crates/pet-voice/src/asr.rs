//! [V1-Must] Whisper-compatible transcription and consent-aware routing.
use crate::{
    http::{self, VoiceHttp},
    policy::{Charge, Fallback},
    AudioBuffer, VoiceAttempt, VoiceAuth, VoicePolicy,
};
use async_trait::async_trait;
use pet_core::{BillingSource, ProviderId};
use pet_security::BudgetCheckResult;
use std::fmt;
use tokio_util::{bytes::Bytes, sync::CancellationToken};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceAvailability {
    Ready,
    Disabled,
    NotConfigured,
}
impl VoiceAvailability {
    pub(crate) fn check(self) -> Result<(), VoiceError> {
        match self {
            Self::Ready => Ok(()),
            Self::Disabled => Err(VoiceError::Disabled),
            Self::NotConfigured => Err(VoiceError::NotConfigured),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VoiceError {
    #[error("invalid voice endpoint")]
    InvalidEndpoint,
    #[error("remote transfer not disclosed")]
    PrivacyUndisclosed,
    #[error("voice credential unavailable")]
    Credential,
    #[error("voice provider not configured")]
    NotConfigured,
    #[error("voice disabled")]
    Disabled,
    #[error("voice HTTP status {0}")]
    Http(u16),
    #[error("voice transport failed")]
    Transport,
    #[error("voice timeout")]
    Timeout,
    #[error("voice cancelled")]
    Cancelled,
    #[error("voice response too large")]
    OutputLimit,
    #[error("invalid voice response")]
    Protocol,
    #[error("invalid audio")]
    AudioInvalid,
    #[error("voice busy")]
    Busy,
    #[error("voice budget: {0:?}")]
    Budget(BudgetCheckResult),
    #[error("paid voice fallback denied")]
    PaidFallbackDenied,
    #[error("voice accounting unavailable")]
    AccountingUnavailable,
}

pub struct AsrDescriptor {
    pub id: ProviderId,
    pub display_name: String,
    pub billing_source: BillingSource,
    pub is_local: bool,
    pub remote_audio_upload_disclosed: bool,
}
#[derive(PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub duration_ms: u64,
    pub usage_estimated: bool,
}
impl fmt::Debug for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transcript")
            .field("duration_ms", &self.duration_ms)
            .field("usage_estimated", &self.usage_estimated)
            .finish_non_exhaustive()
    }
}

/// Low-level adapters. Use AsrRouter for admission and accounting.
#[async_trait]
pub trait AsrProvider: Send + Sync {
    fn descriptor(&self) -> &AsrDescriptor;
    fn availability(&self) -> VoiceAvailability;
    async fn transcribe(
        &self,
        audio: AudioBuffer,
        cancel: CancellationToken,
    ) -> Result<Transcript, VoiceError>;
}

pub struct WhisperHttpAsrProvider {
    descriptor: AsrDescriptor,
    http: VoiceHttp,
    model: String,
    language: Option<String>,
}

impl WhisperHttpAsrProvider {
    pub fn new(
        id: ProviderId,
        base_url: &str,
        auth: VoiceAuth,
        model: &str,
        language: Option<&str>,
        remote_audio_upload_disclosed: bool,
    ) -> Result<Self, VoiceError> {
        let http = VoiceHttp::new(base_url, auth, remote_audio_upload_disclosed)?;
        for field in [Some(model), language].into_iter().flatten() {
            if field.trim().is_empty() || field.chars().any(char::is_control) {
                return Err(VoiceError::NotConfigured);
            }
        }
        Ok(Self {
            descriptor: AsrDescriptor {
                id,
                display_name: "Whisper HTTP".into(),
                billing_source: http.billing(),
                is_local: http.local,
                remote_audio_upload_disclosed,
            },
            http,
            model: model.into(),
            language: language.map(String::from),
        })
    }

    fn multipart(&self, audio: &AudioBuffer) -> (String, Bytes) {
        let boundary = uuid::Uuid::new_v4().simple().to_string();
        let mut head = String::new();
        for (name, field) in [
            ("model", Some(&self.model)),
            ("language", self.language.as_ref()),
        ] {
            if let Some(value) = field {
                head.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"));
            }
        }
        head.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ptt.wav\"\r\nContent-Type: audio/wav\r\n\r\n"));
        let end = format!("\r\n--{boundary}--\r\n");
        let mut body = Zeroizing::new(Vec::with_capacity(
            head.len() + audio.byte_count() + end.len(),
        ));
        body.extend_from_slice(head.as_bytes());
        body.extend_from_slice(audio.as_bytes());
        body.extend_from_slice(end.as_bytes());
        // Keep the zeroizing owner through reqwest's last reference, including aborts.
        (
            format!("multipart/form-data; boundary={boundary}"),
            Bytes::from_owner(body),
        )
    }
}

#[async_trait]
impl AsrProvider for WhisperHttpAsrProvider {
    fn descriptor(&self) -> &AsrDescriptor {
        &self.descriptor
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::Ready
    }

    async fn transcribe(
        &self,
        audio: AudioBuffer,
        cancel: CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        let request = self
            .http
            .post(&self.descriptor.id, "/audio/transcriptions", &cancel)?;
        let (content_type, body) = self.multipart(&audio);
        let duration_ms = audio.duration_ms();
        drop(audio);
        let bytes = http::send(
            request.header("content-type", content_type).body(body),
            &cancel,
        )
        .await?;
        #[derive(serde::Deserialize)]
        struct Reply {
            text: String,
            language: Option<String>,
        }
        let reply: Reply = serde_json::from_slice(&bytes).map_err(|_| VoiceError::Protocol)?;
        if reply.text.trim().is_empty() {
            return Err(VoiceError::Protocol);
        }
        Ok(Transcript {
            text: reply.text,
            language: reply.language.or_else(|| self.language.clone()),
            duration_ms,
            usage_estimated: true,
        })
    }
}

/// [Future] No model or offline recognizer is bundled.
pub struct LocalWhisperCppAsr;
#[async_trait]
impl AsrProvider for LocalWhisperCppAsr {
    fn descriptor(&self) -> &AsrDescriptor {
        static DESCRIPTOR: std::sync::LazyLock<AsrDescriptor> =
            std::sync::LazyLock::new(|| AsrDescriptor {
                id: ProviderId::new("whisper.cpp").unwrap(),
                display_name: "whisper.cpp".into(),
                billing_source: BillingSource::LocalFree,
                is_local: true,
                remote_audio_upload_disclosed: false,
            });
        &DESCRIPTOR
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::NotConfigured
    }
    async fn transcribe(
        &self,
        _: AudioBuffer,
        _: CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        Err(VoiceError::NotConfigured)
    }
}

#[derive(Clone, Copy)]
pub struct AsrRoute<'a> {
    pub provider: &'a dyn AsrProvider,
    pub usd_per_minute: f64,
    pub tokens_per_second: u32,
}

pub struct AsrRouter<'a> {
    pub primary: AsrRoute<'a>,
    pub fallback: Option<AsrRoute<'a>>,
    pub allow_paid_fallback: bool,
    policy: &'a VoicePolicy<'a>,
    attempts: Vec<VoiceAttempt>,
}
impl<'a> AsrRouter<'a> {
    pub fn new(primary: AsrRoute<'a>, policy: &'a VoicePolicy<'a>) -> Self {
        Self {
            primary,
            policy,
            fallback: None,
            allow_paid_fallback: false,
            attempts: Vec::new(),
        }
    }
    /// Primary first, then any fallback. Remains available on error or denial.
    pub fn attempts(&self) -> &[VoiceAttempt] {
        &self.attempts
    }

    pub async fn transcribe(
        &mut self,
        audio: AudioBuffer,
        cancel: CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        self.attempts.clear();
        let mut attempt = VoiceAttempt::default();
        let result = self
            .call(
                self.primary,
                None,
                audio.for_attempt(),
                &cancel,
                &mut attempt,
            )
            .await;
        attempt.error = result.as_ref().err().copied();
        self.attempts.push(attempt);
        let Some(route) = self.fallback else {
            return result;
        };
        if matches!(
            result,
            Ok(_)
                | Err(VoiceError::Cancelled
                    | VoiceError::AccountingUnavailable
                    | VoiceError::PrivacyUndisclosed
                    | VoiceError::AudioInvalid
                    | VoiceError::Busy)
        ) {
            return result;
        }
        if cancel.is_cancelled() {
            return Err(VoiceError::Cancelled);
        }
        let fallback = Fallback {
            primary: self.primary.provider.descriptor().billing_source,
            allow_paid: self.allow_paid_fallback,
        };
        let mut attempt = VoiceAttempt::default();
        let result = self
            .call(route, Some(fallback), audio, &cancel, &mut attempt)
            .await;
        attempt.error = result.as_ref().err().copied();
        self.attempts.push(attempt);
        result
    }

    async fn call(
        &self,
        route: AsrRoute<'_>,
        fallback: Option<Fallback>,
        audio: AudioBuffer,
        cancel: &CancellationToken,
        attempt: &mut VoiceAttempt,
    ) -> Result<Transcript, VoiceError> {
        let d = route.provider.descriptor();
        if !d.is_local && !d.remote_audio_upload_disclosed {
            return Err(VoiceError::PrivacyUndisclosed);
        }
        route.provider.availability().check()?;
        let ms = audio.duration_ms();
        let charge = Charge {
            id: &d.id,
            billing: d.billing_source,
            tokens: (ms * u64::from(route.tokens_per_second)).div_ceil(1000),
            cost: ms as f64 * route.usd_per_minute / 60_000.,
            fallback,
        };
        self.policy
            .run(charge, attempt, cancel, async {
                route.provider.transcribe(audio, cancel.child_token()).await
            })
            .await
    }
}
