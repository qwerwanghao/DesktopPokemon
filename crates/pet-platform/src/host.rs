//! [V1-Must] Per-user storage, local calendar and emergency key.
use crate::PlatformError;
use std::{env, path::PathBuf};

fn data_dir(local: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    local
        .or_else(|| home.map(|h| h.join(".local/share")))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| ".".into()))
        .join("DesktopPokemonPet")
}

pub fn app_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        data_dir(env::var_os("LOCALAPPDATA").map(Into::into), None)
    }
    #[cfg(not(windows))]
    {
        let var = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        data_dir(var("XDG_DATA_HOME"), var("HOME"))
    }
}

/// Local hour, minute and consecutive calendar day (Unix epoch).
pub fn local_calendar(now_ms: i64) -> (u8, u8, u64) {
    let mut seconds = now_ms.div_euclid(1000);
    #[cfg(unix)]
    unsafe {
        let mut local = std::mem::zeroed::<libc::tm>();
        if !libc::localtime_r(&(seconds as libc::time_t), &mut local).is_null() {
            seconds += local.tm_gmtoff as i64;
        }
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut zone = TIME_ZONE_INFORMATION::default();
        let bias = match GetTimeZoneInformation(&mut zone) {
            1 => zone.Bias + zone.StandardBias,
            2 => zone.Bias + zone.DaylightBias,
            0 => zone.Bias,
            _ => 0,
        };
        seconds -= i64::from(bias) * 60;
    }
    (
        (seconds.div_euclid(3600).rem_euclid(24)) as u8,
        seconds.div_euclid(60).rem_euclid(60) as u8,
        seconds.max(0) as u64 / 86400,
    )
}

#[derive(Debug)]
pub struct GlobalHotkeyHandle {
    #[cfg(windows)]
    thread_id: u32,
    #[cfg(windows)]
    worker: Option<std::thread::JoinHandle<()>>,
}

impl GlobalHotkeyHandle {
    pub fn register(callback: impl Fn() + Send + 'static) -> Result<Self, PlatformError> {
        Self::bind(false, callback)
    }
    pub fn spotlight(callback: impl Fn() + Send + 'static) -> Result<Self, PlatformError> {
        Self::bind(true, callback)
    }
    #[cfg(not(windows))]
    fn bind(_: bool, _: impl Fn() + Send + 'static) -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported("global hotkey"))
    }

    #[cfg(windows)]
    fn bind(spotlight: bool, callback: impl Fn() + Send + 'static) -> Result<Self, PlatformError> {
        use windows::Win32::{
            System::Threading::GetCurrentThreadId,
            UI::{
                Input::KeyboardAndMouse::{
                    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
                    MOD_SHIFT, VK_ESCAPE, VK_SPACE,
                },
                WindowsAndMessaging::{GetMessageW, PeekMessageW, MSG, PM_NOREMOVE, WM_HOTKEY},
            },
        };
        const ID: i32 = 1;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name(
                if spotlight {
                    "spotlight-key"
                } else {
                    "emergency-key"
                }
                .into(),
            )
            .spawn(move || unsafe {
                // Create the queue before publishing the thread id, even on immediate Drop.
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                if let Err(err) = RegisterHotKey(
                    None,
                    ID,
                    if spotlight {
                        MOD_ALT | MOD_NOREPEAT
                    } else {
                        MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT
                    },
                    u32::from(if spotlight { VK_SPACE } else { VK_ESCAPE }.0),
                ) {
                    let _ = tx.send(Err(PlatformError::OsFailure(err.to_string())));
                    return;
                }
                if tx.send(Ok(GetCurrentThreadId())).is_ok() {
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_HOTKEY && msg.wParam.0 == ID as usize {
                            callback();
                        }
                    }
                }
                let _ = UnregisterHotKey(None, ID);
            })
            .map_err(|e| PlatformError::OsFailure(e.to_string()))?;
        match rx
            .recv()
            .unwrap_or_else(|e| Err(PlatformError::OsFailure(e.to_string())))
        {
            Ok(thread_id) => Ok(Self {
                thread_id,
                worker: Some(worker),
            }),
            Err(e) => {
                let _ = worker.join();
                Err(e)
            }
        }
    }
}

#[cfg(windows)]
impl Drop for GlobalHotkeyHandle {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        if let Some(worker) = self.worker.take() {
            unsafe {
                let _ = PostThreadMessageW(
                    self.thread_id,
                    WM_QUIT,
                    Default::default(),
                    Default::default(),
                );
            }
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_directory_precedence() {
        assert_eq!(
            data_dir(Some("local".into()), Some("home".into())),
            PathBuf::from("local/DesktopPokemonPet")
        );
        assert_eq!(
            data_dir(None, Some("home".into())),
            PathBuf::from("home/.local/share/DesktopPokemonPet")
        );
        assert_eq!(
            data_dir(None, None),
            env::current_dir().unwrap().join("DesktopPokemonPet")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn no_emulated_global_hotkey() {
        assert_eq!(
            GlobalHotkeyHandle::spotlight(|| panic!()).unwrap_err(),
            PlatformError::Unsupported("global hotkey")
        );
        assert_eq!(
            GlobalHotkeyHandle::register(|| panic!()).unwrap_err(),
            PlatformError::Unsupported("global hotkey")
        );
    }
}
