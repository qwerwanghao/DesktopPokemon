//! [V1-Must] COM objects never cross threads. Stop waits for the owning
//! apartment to purge the queue and release the voice.
use crate::PlatformError;
use std::sync::{Arc, Condvar, Mutex};
use tokio_util::sync::CancellationToken;
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{Media::Speech::*, System::Com::*},
};

#[derive(Clone, Default)]
pub struct NativeSpeech(Arc<Playback>);
#[derive(Default)]
struct Playback {
    token: Mutex<Option<CancellationToken>>,
    finished: Condvar,
}
impl NativeSpeech {
    pub fn stop(&self) {
        let mut slot = self.0.token.lock().unwrap();
        if let Some(token) = slot.as_ref() {
            token.cancel();
            while slot.is_some() {
                slot = self.0.finished.wait(slot).unwrap();
            }
        }
    }
    pub async fn speak(
        &self,
        text: String,
        voice: String,
        rate: f32,
        pitch: f32,
        volume: f32,
        cancel: CancellationToken,
    ) -> Result<(), PlatformError> {
        let active = self.0.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            {
                let mut slot = active.token.lock().unwrap();
                if slot.is_some() || cancel.is_cancelled() {
                    return Err(PlatformError::OsFailure("voice busy or cancelled".into()));
                }
                *slot = Some(cancel.clone());
            }
            let result = unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED)
                    .ok()
                    .and_then(|_| {
                        let result = play(&text, &voice, rate, pitch, volume, &cancel);
                        CoUninitialize();
                        result
                    })
            };
            *active.token.lock().unwrap() = None;
            active.finished.notify_all();
            result.map_err(|_| PlatformError::OsFailure("SAPI unavailable".into()))
        })
        .await
        .map_err(|_| PlatformError::OsFailure("SAPI worker failed".into()))?;
        outcome
    }
}
fn play(
    text: &str,
    name: &str,
    rate: f32,
    pitch: f32,
    volume: f32,
    cancel: &CancellationToken,
) -> windows::core::Result<()> {
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut xml = format!(
        "<pitch absmiddle=\"{}\">{}</pitch>",
        pitch.round() as i32,
        escape(text)
    );
    if !name.is_empty() && name != "default" {
        xml = format!("<voice required=\"Name={}\">{xml}</voice>", escape(name));
    }
    unsafe {
        let sapi: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)?;
        sapi.SetVolume((volume * 100.).round() as u16)?;
        sapi.SetRate((rate.log2() * 10.).round() as i32)?;
        if cancel.is_cancelled() {
            return Ok(());
        }
        sapi.Speak(
            &HSTRING::from(xml),
            (SPF_ASYNC.0 | SPF_IS_XML.0 | SPF_PARSE_SAPI.0) as u32,
            None,
        )?;
        loop {
            if cancel.is_cancelled() {
                return sapi.Speak(PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
            }
            let mut status = SPVOICESTATUS::default();
            sapi.GetStatus(&mut status, std::ptr::null_mut())?;
            if status.dwRunningState == SPRS_DONE.0 as u32 {
                return status.hrLastResult.ok();
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }
}
