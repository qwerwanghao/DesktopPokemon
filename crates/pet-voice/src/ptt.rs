//! [V1-Must] Event-driven push-to-talk. The host supplies monotonic timestamps.
use crate::VoiceError;
use std::{fmt, sync::Arc};
use zeroize::Zeroizing;

pub const MAX_RECORDING_MS: u64 = 30_000;
pub const MAX_PCM_BYTES: usize = 16_000 * 2 * 30;

/// The device stream must stop synchronously when this handle is dropped.
pub trait AudioCaptureHandle: Send {}

pub trait AudioCaptureSource: Send {
    /// Deliver mono 16 kHz signed little-endian i16 chunks to the host. The
    /// device must also stop by this deadline even if the host stalls.
    fn open(&mut self, deadline_ms: u64) -> Result<Box<dyn AudioCaptureHandle>, VoiceError>;
}

/// A validated WAV. Router retries share one allocation until the last drop.
pub struct AudioBuffer {
    wav: Arc<Zeroizing<Vec<u8>>>,
    duration_ms: u64,
}
impl AudioBuffer {
    pub fn as_bytes(&self) -> &[u8] {
        &self.wav
    }
    pub fn byte_count(&self) -> usize {
        self.wav.len()
    }
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }
    pub(crate) fn for_attempt(&self) -> Self {
        Self {
            wav: self.wav.clone(),
            duration_ms: self.duration_ms,
        }
    }
}
impl fmt::Debug for AudioBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioBuffer")
            .field("byte_count", &self.byte_count())
            .field("duration_ms", &self.duration_ms)
            .finish_non_exhaustive()
    }
}

pub fn encode_wav_16khz_mono_i16(pcm: &[u8]) -> Result<AudioBuffer, VoiceError> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > MAX_PCM_BYTES {
        return Err(VoiceError::AudioInvalid);
    }
    let size = pcm.len() as u32;
    let mut wav = Zeroizing::new(Vec::with_capacity(44 + pcm.len()));
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav.extend_from_slice(pcm);
    Ok(AudioBuffer {
        wav: Arc::new(wav),
        duration_ms: u64::from(size).div_ceil(32),
    })
}

#[derive(Debug)]
pub enum PttEvent {
    Idle,
    Recording,
    CutoffReached(AudioBuffer),
}

struct Recording {
    handle: Box<dyn AudioCaptureHandle>,
    pcm: Zeroizing<Vec<u8>>,
    deadline_ms: u64,
}

/// Schedule poll_timeout at the deadline returned by press, including during
/// silence. No task, timer or device is started by construction.
pub struct PttController {
    source: Box<dyn AudioCaptureSource>,
    recording: Option<Recording>,
}
impl PttController {
    pub fn new(source: impl AudioCaptureSource + 'static) -> Self {
        Self {
            source: Box::new(source),
            recording: None,
        }
    }
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn press(&mut self, now_ms: u64) -> Result<u64, VoiceError> {
        if self.is_recording() {
            return Err(VoiceError::Busy);
        }
        let deadline_ms = now_ms
            .checked_add(MAX_RECORDING_MS)
            .ok_or(VoiceError::AudioInvalid)?;
        // Preallocate to prevent realloc leaving unwiped PCM behind.
        let pcm = Zeroizing::new(Vec::with_capacity(MAX_PCM_BYTES));
        self.recording = Some(Recording {
            handle: self.source.open(deadline_ms)?,
            pcm,
            deadline_ms,
        });
        Ok(deadline_ms)
    }

    pub fn push_chunk(&mut self, pcm_chunk: &[u8], now_ms: u64) -> Result<PttEvent, VoiceError> {
        let recording = self.recording.as_mut().ok_or(VoiceError::AudioInvalid)?;
        if !pcm_chunk.len().is_multiple_of(2) {
            self.cancel();
            return Err(VoiceError::AudioInvalid);
        }
        let take = pcm_chunk.len().min(MAX_PCM_BYTES - recording.pcm.len());
        recording.pcm.extend_from_slice(&pcm_chunk[..take]);
        self.poll_timeout(now_ms)
    }

    pub fn poll_timeout(&mut self, now_ms: u64) -> Result<PttEvent, VoiceError> {
        match &self.recording {
            None => Ok(PttEvent::Idle),
            Some(r) if now_ms >= r.deadline_ms || r.pcm.len() >= MAX_PCM_BYTES => {
                self.release(now_ms).map(PttEvent::CutoffReached)
            }
            Some(_) => Ok(PttEvent::Recording),
        }
    }

    pub fn release(&mut self, _now_ms: u64) -> Result<AudioBuffer, VoiceError> {
        let recording = self.recording.take().ok_or(VoiceError::AudioInvalid)?;
        drop(recording.handle);
        encode_wav_16khz_mono_i16(&recording.pcm)
    }
    pub fn cancel(&mut self) {
        self.recording = None;
    }
}
impl Drop for PttController {
    fn drop(&mut self) {
        self.cancel();
    }
}
