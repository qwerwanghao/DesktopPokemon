use super::*;
use pet_voice::*;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceSettings {
    pub base_url: String,
    pub model: String,
    pub language: Option<String>,
    pub remote_audio_upload_disclosed: bool,
    pub usd_per_minute: f64,
    pub tts_enabled: bool,
    pub voice: String,
    pub rate: f32,
    pub pitch: f32,
    pub volume: f32,
}
impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            model: "whisper-1".into(),
            language: Some("zh".into()),
            remote_audio_upload_disclosed: false,
            usd_per_minute: 0.,
            tts_enabled: false,
            voice: "default".into(),
            rate: 1.,
            pitch: 0.,
            volume: 0.7,
        }
    }
}
impl Workspace {
    fn whisper(&self, v: &VoiceSettings, auth: VoiceAuth) -> Result<WhisperHttpAsrProvider> {
        if v.base_url.is_empty() {
            return Err("语音识别未配置".into());
        }
        Ok(WhisperHttpAsrProvider::new(
            ProviderId::new("whisper")?,
            &v.base_url,
            auth,
            &v.model,
            v.language.as_deref(),
            v.remote_audio_upload_disclosed,
        )?)
    }
    pub(super) fn validate_voice(&self, v: &VoiceSettings) -> Result<()> {
        if !(0.5..=2.).contains(&v.rate)
            || !(-12.0..=12.).contains(&v.pitch)
            || !(0.0..=1.).contains(&v.volume)
            || v.usd_per_minute < 0.
            || v.voice.contains([';', '=', '\0'])
        {
            return Err("语音参数无效".into());
        }
        if !v.base_url.is_empty() {
            self.whisper(v, VoiceAuth::ApiKeyDpapi(self.secrets.clone()))?;
        }
        Ok(())
    }
    fn asr(&self, v: &VoiceSettings) -> Result<WhisperHttpAsrProvider> {
        self.whisper(
            v,
            if self.secrets.get_secret("whisper", "api_key")?.is_some() {
                VoiceAuth::ApiKeyDpapi(self.secrets.clone())
            } else {
                VoiceAuth::NoneLocal
            },
        )
    }
    pub fn voice_status(&self) -> Result<Value> {
        self.running()?;
        let v = self.current().voice;
        let asr = self.asr(&v);
        Ok(json!({"asr":if asr.is_ok(){"Ready"}else{"NotConfigured"},
          "active_pet_id": self.db.active_pet().map(|p| p.pet_id).unwrap_or_else(|_| "pikachu".into()),
          "remote":asr.as_ref().is_ok_and(|a|!a.descriptor().is_local),
          "tts":if !v.tts_enabled{"Disabled".into()}else{format!("{:?}",self.native.availability())},
          "cloud_tts":"NotConfigured","local_whisper_cpp":"Disabled"}))
    }
    pub async fn transcribe_ptt_pcm(&self, pcm: &[u8]) -> Result<String> {
        let cancel = self.active.lock().unwrap().child_token();
        let _lock = tokio::select! {
            _=cancel.cancelled()=>return Err(VoiceError::Cancelled.into()),
            guard=self.budget.lock()=>guard,
        };
        self.gateway("voice.asr", None, &Value::Null)?;
        let c = self.current();
        let wav = encode_wav_16khz_mono_i16(pcm)?;
        let provider = self.asr(&c.voice)?;
        let policy = VoicePolicy::new(self.ledger(&c), PermissionGateway::new(&*self.db));
        let mut router = AsrRouter::new(
            AsrRoute {
                provider: &provider,
                usd_per_minute: c.voice.usd_per_minute,
                tokens_per_second: 1,
            },
            &policy,
        );
        Ok(router.transcribe(wav, cancel).await?.text)
    }
    pub fn tts_stop(&self) {
        self.speech.lock().unwrap().cancel();
        self.native.stop();
    }
    pub async fn tts_speak(&self, text: String) -> Result<()> {
        let token = {
            let mut speech = self.speech.lock().unwrap();
            speech.cancel();
            *speech = CancellationToken::new();
            speech.clone()
        };
        let _lock = tokio::select! {
            _=token.cancelled()=>return Err(VoiceError::Cancelled.into()),
            guard=self.budget.lock()=>guard,
        };
        self.running()?;
        let c = self.current();
        let v = &c.voice;
        if !v.tts_enabled {
            return Err(VoiceError::Disabled.into());
        }
        if text.len() > 32768 {
            return Err(VoiceError::OutputLimit.into());
        }
        let policy = VoicePolicy::new(self.ledger(&c), PermissionGateway::new(&*self.db));
        let mut controller = TtsController::new(self.native.clone(), &policy);
        controller.mode = c.policy.mode;
        controller.custom = c.policy.director().custom;
        controller.focus_or_fullscreen_dnd = self.focus.load(Ordering::Acquire);
        controller
            .speak(
                TtsRequest {
                    text,
                    pet_id: pet_core::PetId::new(self.db.active_pet()?.pet_id)?,
                    profile: VoiceProfile::new(&v.voice, v.rate, v.pitch, v.volume),
                },
                token,
            )
            .await?;
        Ok(())
    }
}
