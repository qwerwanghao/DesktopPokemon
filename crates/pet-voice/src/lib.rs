//! [V1-Must] Pure Rust, host-driven voice pipeline.

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_platform::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-voice");
    }
}

mod asr;
mod http;
mod policy;
mod ptt;
mod tts;

pub use asr::*;
pub use http::VoiceAuth;
pub use policy::{VoiceAttempt, VoicePolicy};
pub use ptt::*;
pub use tts::*;

pub struct VoicePipeline<'a> {
    pub ptt: PttController,
    pub asr: AsrRouter<'a>,
    pub tts: TtsController<'a>,
}
impl VoicePipeline<'_> {
    /// The device is released before the first network await.
    pub async fn release_and_transcribe(
        &mut self,
        now_ms: u64,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        let wav = self.ptt.release(now_ms)?;
        self.asr.transcribe(wav, cancel).await
    }
    pub fn stop(&mut self) {
        self.ptt.cancel();
        self.tts.stop();
    }
}
