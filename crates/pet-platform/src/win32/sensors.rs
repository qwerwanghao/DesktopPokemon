use super::*;
use std::sync::{
    atomic::{AtomicU64, AtomicU8, Ordering::Relaxed},
    Arc,
};
use windows::Win32::{
    Graphics::Gdi::*,
    Media::Audio::{Endpoints::IAudioMeterInformation, *},
    System::{
        Power::*, RemoteDesktop::*, SystemInformation::GetTickCount64,
        SystemServices::GUID_SESSION_DISPLAY_STATUS,
    },
    UI::{HiDpi::*, Shell::*},
};

#[derive(Default)]
struct PowerState {
    display: AtomicU8, // 0 unknown, 1 off, 2 on/dim
    sleep: AtomicU8,   // 0 unknown, 1 awake, 2 suspended
    recovery_until: AtomicU64,
}

pub(super) struct Observer {
    state: Arc<PowerState>,
    hwnd: usize,
}

impl Drop for Observer {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn observe(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // The message thread owns an Arc until after the window has been destroyed.
    let state = &*(data as *const PowerState);
    let recover = || {
        state
            .recovery_until
            .store(GetTickCount64() + 10_000, Relaxed)
    };
    match msg {
        WM_DESTROY => PostQuitMessage(0),
        WM_WTSSESSION_CHANGE if w.0 as u32 == WTS_SESSION_UNLOCK => recover(),
        WM_POWERBROADCAST => match w.0 as u32 {
            PBT_APMSUSPEND => state.sleep.store(2, Relaxed),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => {
                state.sleep.store(1, Relaxed);
                recover();
            }
            PBT_POWERSETTINGCHANGE if l.0 != 0 => {
                let setting = l.0 as *const POWERBROADCAST_SETTING;
                if (*setting).PowerSetting == GUID_SESSION_DISPLAY_STATUS
                    && (*setting).DataLength == 4
                {
                    let value = (&raw const (*setting).Data).cast::<u32>().read_unaligned();
                    state.display.store(
                        match value {
                            0 => 1,
                            1 | 2 => 2,
                            _ => 0,
                        },
                        Relaxed,
                    );
                }
            }
            _ => {}
        },
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

impl Default for Observer {
    fn default() -> Self {
        let state = Arc::new(PowerState::default());
        let shared = state.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("power-events".into())
            .spawn(move || unsafe {
                let Ok(hwnd) = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                ) else {
                    return;
                };
                if !SetWindowSubclass(hwnd, Some(observe), 1, Arc::as_ptr(&shared) as usize)
                    .as_bool()
                {
                    let _ = DestroyWindow(hwnd);
                    return;
                }
                let power = RegisterPowerSettingNotification(
                    HANDLE(hwnd.0),
                    &GUID_SESSION_DISPLAY_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                );
                let session = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
                shared.sleep.store(1, Relaxed);
                if tx.send(hwnd.0 as usize).is_ok() {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        DispatchMessageW(&msg);
                    }
                }
                if let Ok(handle) = power {
                    let _ = UnregisterPowerSettingNotification(handle);
                }
                if session.is_ok() {
                    let _ = WTSUnRegisterSessionNotification(hwnd);
                }
                let _ = DestroyWindow(hwnd);
                shared.sleep.store(0, Relaxed);
                shared.display.store(0, Relaxed);
            });
        Self {
            state,
            hwnd: rx.recv().unwrap_or_default(),
        }
    }
}

fn locked() -> Option<bool> {
    unsafe {
        let mut p = PWSTR::null();
        let mut bytes = 0;
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut p,
            &mut bytes,
        )
        .ok()?;
        let info = p.0.cast::<WTSINFOEXW>();
        let result = if bytes as usize >= size_of::<WTSINFOEXW>() && (*info).Level == 1 {
            match (*info).Data.WTSInfoExLevel1.SessionFlags {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        } else {
            None
        };
        WTSFreeMemory(info.cast());
        result
    }
}

pub(super) fn device() -> windows::core::Result<IMMDevice> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia)
    }
}

fn active_audio() -> windows::core::Result<bool> {
    unsafe {
        let manager: IAudioSessionManager2 = device()?.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for i in 0..sessions.GetCount()? {
            let session = sessions.GetSession(i)?;
            if session.GetState()? == AudioSessionStateActive {
                let meter: IAudioMeterInformation = session.cast()?;
                if meter.GetPeakValue()? > 0.0001 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

impl Observer {
    pub(super) fn sample(&self) -> PresenceSignals {
        let mut input = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        let idle_ms = unsafe {
            GetLastInputInfo(&mut input)
                .as_bool()
                .then(|| (GetTickCount64() as u32).wrapping_sub(input.dwTime) as u64)
        };
        let recovering = unsafe { GetTickCount64() } < self.state.recovery_until.load(Relaxed);
        let dnd = unsafe { SHQueryUserNotificationState() }.ok().map(|s| {
            matches!(
                s,
                QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_QUIET_TIME
            )
        });
        PresenceSignals {
            idle_ms: if recovering { None } else { idle_ms },
            session_locked: locked(),
            display_off: match self.state.display.load(Relaxed) {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
            suspended: match self.state.sleep.load(Relaxed) {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
            audio_active: active_audio().ok(),
            fullscreen_or_presentation: dnd,
            sampled_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
        }
    }
}

pub(super) fn monitors() -> Result<Vec<MonitorRect>, PlatformError> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let output = &mut *(data.0 as *mut Vec<MonitorRect>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let (mut dx, mut dy) = (0, 0);
        if !GetMonitorInfoW(h, &mut info.monitorInfo).as_bool()
            || GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err()
            || dx == 0
        {
            return false.into();
        }
        let m = info.monitorInfo.rcMonitor;
        let w = info.monitorInfo.rcWork;
        output.push(MonitorRect {
            id: String::from_utf16_lossy(&info.szDevice)
                .trim_end_matches('\0')
                .to_string(),
            x: m.left,
            y: m.top,
            width: m.right.abs_diff(m.left),
            height: m.bottom.abs_diff(m.top),
            work_area_x: w.left,
            work_area_y: w.top,
            work_area_width: w.right.abs_diff(w.left),
            work_area_height: w.bottom.abs_diff(w.top),
            dpi_scale: dx as f64 / 96.,
            is_primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
        true.into()
    }
    let mut out = Vec::new();
    if !unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM((&raw mut out) as isize)) }
        .as_bool()
        || out.is_empty()
    {
        return Err(PlatformError::SensorUnavailable(
            "monitor geometry or DPI".into(),
        ));
    }
    Ok(out)
}
