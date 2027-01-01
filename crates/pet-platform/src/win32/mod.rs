use crate::*;
use async_trait::async_trait;
use std::{
    io::ErrorKind,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr,
};
use tokio_util::sync::CancellationToken;
use windows::{
    core::{w, Interface, BOOL, HSTRING, PWSTR},
    Data::Xml::Dom::XmlDocument,
    Win32::{
        Foundation::*,
        Media::Audio::Endpoints::IAudioEndpointVolume,
        Security::*,
        System::{Com::*, Shutdown::LockWorkStation, Threading::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    UI::Notifications::{ToastNotification, ToastNotificationManager},
};
use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    RegKey,
};
mod credentials;
pub(crate) mod job;
mod sensors;
pub use job::JobProbe;

#[derive(Default)]
pub struct Win32PlatformAdapter {
    observer: sensors::Observer,
    lock_gate: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Win32PlatformAdapter {
    /// The policy owner must re-check independent opt-in and the active
    /// authorization on each call. The M1 host never installs a lock gate.
    pub fn with_lock_gate(gate: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            lock_gate: Some(Box::new(gate)),
            ..Default::default()
        }
    }
}

impl From<windows::core::Error> for PlatformError {
    fn from(e: windows::core::Error) -> Self {
        Self::OsFailure(e.to_string())
    }
}

struct Apartment(bool);
impl Apartment {
    fn enter() -> Result<Self, PlatformError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            // Reuse the caller's STA without taking ownership of its COM reference.
            return Ok(Self(false));
        }
        hr.ok()?;
        Ok(Self(true))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn emergency_restore_volume_sync(level: f32, muted: bool) -> Result<(), PlatformError> {
    validate_volume(level)?;
    let _com = Apartment::enter()?;
    let e = endpoint()?;
    unsafe {
        let old = e.GetMasterVolumeLevelScalar()?;
        e.SetMasterVolumeLevelScalar(level, ptr::null())?;
        if let Err(err) = e.SetMute(muted, ptr::null()) {
            let _ = e.SetMasterVolumeLevelScalar(old, ptr::null());
            return Err(err.into());
        }
    }
    Ok(())
}

pub fn webview2_runtime_version() -> Option<String> {
    const KEYS: &[(winreg::HKEY, &str)] = &[
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
    ];
    for &(hive, path) in KEYS {
        if let Ok(key) = RegKey::predef(hive).open_subkey(path) {
            if let Ok(pv) = key.get_value::<String, _>("pv") {
                let pv = pv.trim();
                if !pv.is_empty() && pv != "0.0.0.0" {
                    return Some(pv.to_owned());
                }
            }
        }
    }
    None
}

pub fn host_os_version() -> String {
    if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
    {
        let display = key
            .get_value::<String, _>("DisplayVersion")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let build = key
            .get_value::<String, _>("CurrentBuild")
            .ok()
            .filter(|v| !v.trim().is_empty());
        match (display, build) {
            (Some(d), Some(b)) => return format!("windows-{}-build-{}", d.trim(), b.trim()),
            (None, Some(b)) => return format!("windows-build-{}", b.trim()),
            (Some(d), None) => return format!("windows-{}", d.trim()),
            (None, None) => {}
        }
    }
    std::env::consts::OS.to_owned()
}

fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe { sensors::device()?.Activate(CLSCTX_ALL, None) }
}

fn integrity(process: HANDLE) -> windows::core::Result<u32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let _token = OwnedHandle::from_raw_handle(token.0);
        let mut len = 0;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut len);
        if len < size_of::<TOKEN_MANDATORY_LABEL>() as u32 {
            return Err(windows::core::Error::from_thread());
        }
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        )?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        if n == 0 {
            return Err(windows::core::Error::from_hresult(E_INVALIDARG));
        }
        Ok(*GetSidSubAuthority(sid, u32::from(n) - 1))
    }
}

fn privilege_error(e: windows::core::Error) -> PlatformError {
    if e.code() == E_ACCESSDENIED {
        PlatformError::PrivilegeInsufficientUipi
    } else {
        e.into()
    }
}

/// Show only an overlay belonging to this process. Explicitly preserve the
/// foreground application even when showing a previously hidden window.
pub fn show_overlay_without_activation(
    handle: isize,
    monitor: &MonitorRect,
) -> Result<(), PlatformError> {
    let hwnd = HWND(handle as _);
    let mut owner = 0;
    unsafe {
        if GetWindowThreadProcessId(hwnd, Some(&mut owner)) == 0 || owner != GetCurrentProcessId() {
            return Err(PlatformError::Unsupported("foreign or invalid overlay"));
        }
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            monitor.x,
            monitor.y,
            monitor.width as i32,
            monitor.height as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    Ok(())
}

fn check_window(hwnd: HWND) -> Result<(), PlatformError> {
    unsafe {
        let mut pid = 0;
        if hwnd.is_invalid() || GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0 || pid == 0 {
            return Err(PlatformError::SensorUnavailable("no target window".into()));
        }
        let process =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(privilege_error)?;
        let _owner = OwnedHandle::from_raw_handle(process.0);
        if integrity(process).map_err(privilege_error)? > integrity(GetCurrentProcess())? {
            return Err(PlatformError::PrivilegeInsufficientUipi);
        }
        Ok(())
    }
}

async fn change_window(token: u64, minimize: bool) -> Result<(), PlatformError> {
    {
        let hwnd = HWND(token as _);
        check_window(hwnd)?;
        let mode = if minimize { SW_MINIMIZE } else { SW_RESTORE };
        if !unsafe { ShowWindowAsync(hwnd, mode) }.as_bool() {
            return Err(privilege_error(windows::core::Error::from_thread()));
        }
    }
    for _ in 0..25 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let hwnd = HWND(token as _);
        if unsafe { IsWindow(Some(hwnd)).as_bool() && IsIconic(hwnd).as_bool() == minimize } {
            return Ok(());
        }
    }
    Err(PlatformError::OsFailure(
        "window change not observed".into(),
    ))
}

/// Configure the floating pet-stage window as a non-minimizable tool window
/// while preserving topmost, transparency, and click-through flags.
pub fn configure_stage_window(handle: isize) -> Result<(), PlatformError> {
    let hwnd = HWND(handle as _);
    let mut owner = 0;
    unsafe {
        if GetWindowThreadProcessId(hwnd, Some(&mut owner)) == 0 || owner != GetCurrentProcessId() {
            return Err(PlatformError::Unsupported("foreign or invalid stage"));
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_ex_style = (ex_style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        if new_ex_style != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex_style);
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let new_style = style & !((WS_MINIMIZEBOX | WS_MAXIMIZEBOX).0 as isize);
        if new_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
        }
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    }
    Ok(())
}

/// Check only the native move loop of our own stage, without sampling global input.
pub fn stage_is_moving(handle: isize) -> Result<bool, PlatformError> {
    let hwnd = HWND(handle as _);
    let mut owner = 0;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut owner));
        if thread == 0 || owner != GetCurrentProcessId() {
            return Err(PlatformError::Unsupported("foreign or invalid stage"));
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut info)?;
        Ok(info.hwndMoveSize == hwnd && info.flags.contains(GUI_INMOVESIZE))
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP: &str = "DesktopPokemon";
const LEGACY_APP: &str = concat!("DesktopPokemon", "Pet");
fn autostart_value() -> std::io::Result<String> {
    Ok(format!("\"{}\"", std::env::current_exe()?.display()))
}

pub fn migrate_legacy_windows_state() -> Result<(), PlatformError> {
    let _ = credentials::migrate_legacy_credentials();
    if let Ok(run_key) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, winreg::enums::KEY_READ | winreg::enums::KEY_SET_VALUE)
    {
        if run_key.get_value::<String, _>(LEGACY_APP).is_ok() {
            let current = autostart_value()?;
            if run_key.get_value::<String, _>(APP).is_err() {
                run_key.set_value(APP, &current)?;
            }
            let _ = run_key.delete_value(LEGACY_APP);
        }
    }
    Ok(())
}

#[async_trait]
impl PlatformAdapter for Win32PlatformAdapter {
    fn platform_kind(&self) -> &'static str {
        "win32"
    }
    async fn sample_presence(&self) -> Result<PresenceSignals, PlatformError> {
        let _com = Apartment::enter()?;
        Ok(self.observer.sample())
    }
    async fn list_monitors(&self) -> Result<Vec<MonitorRect>, PlatformError> {
        sensors::monitors()
    }
    async fn get_master_volume(&self) -> Result<VolumeSnapshot, PlatformError> {
        let _com = Apartment::enter()?;
        let e = endpoint()?;
        unsafe {
            Ok(VolumeSnapshot {
                master_scalar: e.GetMasterVolumeLevelScalar()?,
                muted: e.GetMute()?.as_bool(),
            })
        }
    }
    async fn set_master_volume(&self, level: f32, muted: bool) -> Result<(), PlatformError> {
        validate_volume(level)?;
        let _com = Apartment::enter()?;
        let e = endpoint()?;
        unsafe {
            let old = e.GetMasterVolumeLevelScalar()?;
            e.SetMasterVolumeLevelScalar(level, ptr::null())?;
            if let Err(err) = e.SetMute(muted, ptr::null()) {
                e.SetMasterVolumeLevelScalar(old, ptr::null())?;
                return Err(err.into());
            }
        }
        Ok(())
    }
    async fn media_play_pause(&self) -> Result<(), PlatformError> {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MEDIA_PLAY_PAUSE,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        if unsafe {
            SendInput(
                &[key(Default::default()), key(KEYEVENTF_KEYUP)],
                size_of::<INPUT>() as i32,
            )
        } != 2
        {
            return Err(PlatformError::OsFailure("SendInput incomplete".into()));
        }
        Ok(())
    }
    async fn check_foreground_privilege(&self) -> Result<(), PlatformError> {
        check_window(unsafe { GetForegroundWindow() })
    }
    async fn minimize_foreground_window(&self) -> Result<WindowSnapshot, PlatformError> {
        let handle_token = unsafe { GetForegroundWindow() }.0 as u64;
        change_window(handle_token, true).await?;
        Ok(WindowSnapshot { handle_token })
    }
    async fn minimize_for_reminder(
        &self,
        cancel: &CancellationToken,
    ) -> Result<WindowSnapshot, PlatformError> {
        if cancel.is_cancelled() {
            return Err(PlatformError::OsFailure(
                "minimize cancelled before dispatch".into(),
            ));
        }
        let handle_token = unsafe { GetForegroundWindow() }.0 as u64;
        // change_window dispatches synchronously and can then wait 500 ms
        // for readback. Poll it first so UIPI wins over cancellation.
        tokio::select! {
            biased;
            result=change_window(handle_token,true)=>result?,
            _=cancel.cancelled()=>{}
        }
        Ok(WindowSnapshot { handle_token })
    }
    async fn restore_window(&self, snap: &WindowSnapshot) -> Result<(), PlatformError> {
        change_window(snap.handle_token, false).await
    }
    async fn lock_workstation(&self) -> Result<(), PlatformError> {
        if !self.lock_gate.as_ref().is_some_and(|gate| gate()) {
            return Err(PlatformError::Unsupported(
                "workstation lock not authorized",
            ));
        }
        unsafe {
            LockWorkStation()?;
        }
        Ok(())
    }
    async fn send_toast(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        let _com = Apartment::enter()?;
        let xml = XmlDocument::new()?;
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        xml.LoadXml(&HSTRING::from(format!(r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,escape(title),escape(body))))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
            "app.desktoppokemon.desktop",
        ))?
        .Show(&ToastNotification::CreateToastNotification(&xml)?)?;
        Ok(())
    }
    async fn set_autostart(&self, enabled: bool) -> Result<(), PlatformError> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
        if enabled {
            key.set_value(APP, &autostart_value()?)?;
        } else if let Err(e) = key.delete_value(APP) {
            if e.kind() != ErrorKind::NotFound {
                return Err(e.into());
            }
        }
        Ok(())
    }
    async fn get_autostart(&self) -> Result<bool, PlatformError> {
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|key| key.get_value::<String, _>(APP))
        {
            Ok(value) => Ok(value == autostart_value()?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    async fn dpapi_smoke_probe(&self) -> Result<DpapiSmokeResult, PlatformError> {
        credentials::smoke(self)
    }
    async fn run_sandboxed_command(
        &self,
        spec: SandboxedProcessSpec,
        cancel: CancellationToken,
    ) -> Result<SandboxedProcessOutput, PlatformError> {
        sandbox::run(spec, cancel).await
    }
}

#[cfg(test)]
mod stage_tests {
    use super::*;

    #[test]
    fn move_probe_only_accepts_our_window_and_keeps_it_hidden() {
        assert!(stage_is_moving(0).is_err());
        // Built-in STATIC class, no foreground activation or input injection.
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("stage test"),
                WS_POPUP,
                0,
                0,
                320,
                320,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let handle = window.0 as isize;
            let configured = configure_stage_window(handle);
            let moving = stage_is_moving(handle);
            let visible = IsWindowVisible(window).as_bool();
            DestroyWindow(window).unwrap();
            configured.unwrap();
            assert_eq!(moving, Ok(false));
            assert!(!visible);
        }
    }
}
