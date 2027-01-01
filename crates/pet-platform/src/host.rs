//! [V1-Must] Per-user storage, local calendar and global hotkeys.
use crate::PlatformError;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub const DEFAULT_SPOTLIGHT_HOTKEY: &str = "Alt+Space";
const APP_DIR: &str = "DesktopPokemon";
const LEGACY_APP_DIR: &str = concat!("DesktopPokemon", "Pet");

fn base_data_root(local: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    local
        .or_else(|| home.map(|h| h.join(".local/share")))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| ".".into()))
}

fn data_dir(local: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    base_data_root(local, home).join(APP_DIR)
}

fn legacy_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        base_data_root(env::var_os("LOCALAPPDATA").map(Into::into), None).join(LEGACY_APP_DIR)
    }
    #[cfg(not(windows))]
    {
        let var = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        base_data_root(var("XDG_DATA_HOME"), var("HOME")).join(LEGACY_APP_DIR)
    }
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

fn copy_dir_recursive_no_overwrite(src: &Path, dst: &Path) -> Result<bool, PlatformError> {
    if !src.is_dir() {
        return Ok(false);
    }
    fs::create_dir_all(dst)?;
    let mut copied_any = false;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copied_any |= copy_dir_recursive_no_overwrite(&from, &to)?;
        } else if file_type.is_file() && !to.exists() {
            fs::copy(&from, &to)?;
            copied_any = true;
        }
    }
    Ok(copied_any)
}

fn migrate_legacy_dir(legacy: &Path, target: &Path) -> Result<bool, PlatformError> {
    if target.join("data/memory.db").exists() || !legacy.join("data/memory.db").exists() {
        return Ok(false);
    }
    fs::create_dir_all(target)?;
    const SUBDIRS: &[&str] = &[
        "data", "config", "souls", "skills", "packs", "backups", "logs",
    ];
    let mut copied = false;
    for sub in SUBDIRS {
        copied |= copy_dir_recursive_no_overwrite(&legacy.join(sub), &target.join(sub))?;
    }
    Ok(copied)
}

/// One-time non-destructive copy of user data from the pre-rename directory.
pub fn migrate_legacy_app_data() -> Result<bool, PlatformError> {
    migrate_legacy_dir(&legacy_data_dir(), &app_data_dir())
}

/// Local timezone offset from UTC in milliseconds (positive east of UTC).
pub fn local_utc_offset_ms(now_ms: i64) -> i64 {
    #[cfg(unix)]
    unsafe {
        let seconds = now_ms.div_euclid(1000);
        let mut local = std::mem::zeroed::<libc::tm>();
        if !libc::localtime_r(&(seconds as libc::time_t), &mut local).is_null() {
            (local.tm_gmtoff as i64) * 1000
        } else {
            0
        }
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let _ = now_ms;
        let mut zone = TIME_ZONE_INFORMATION::default();
        let bias = match GetTimeZoneInformation(&mut zone) {
            1 => zone.Bias + zone.StandardBias,
            2 => zone.Bias + zone.DaylightBias,
            0 => zone.Bias,
            _ => 0,
        };
        -i64::from(bias) * 60_000
    }
}

/// Local hour, minute, consecutive calendar day (Unix epoch), and UTC offset in ms.
pub fn local_calendar_with_offset(now_ms: i64) -> (u8, u8, u64, i64) {
    let offset_ms = local_utc_offset_ms(now_ms);
    let seconds = now_ms.div_euclid(1000) + offset_ms.div_euclid(1000);
    (
        (seconds.div_euclid(3600).rem_euclid(24)) as u8,
        seconds.div_euclid(60).rem_euclid(60) as u8,
        seconds.max(0) as u64 / 86400,
        offset_ms,
    )
}

/// Local hour, minute and consecutive calendar day (Unix epoch).
pub fn local_calendar(now_ms: i64) -> (u8, u8, u64) {
    let (hour, minute, day, _) = local_calendar_with_offset(now_ms);
    (hour, minute, day)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key: String,
}

fn normalize_main_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    let named = match upper.as_str() {
        "SPACE" | "SPACEBAR" => Some("Space"),
        "TAB" => Some("Tab"),
        "ENTER" | "RETURN" => Some("Enter"),
        "BACKSPACE" => Some("Backspace"),
        "INSERT" | "INS" => Some("Insert"),
        "DELETE" | "DEL" => Some("Delete"),
        "HOME" => Some("Home"),
        "END" => Some("End"),
        "PAGEUP" | "PGUP" => Some("PageUp"),
        "PAGEDOWN" | "PGDN" => Some("PageDown"),
        "UP" | "ARROWUP" => Some("Up"),
        "DOWN" | "ARROWDOWN" => Some("Down"),
        "LEFT" | "ARROWLEFT" => Some("Left"),
        "RIGHT" | "ARROWRIGHT" => Some("Right"),
        "BACKQUOTE" | "`" => Some("Backquote"),
        "MINUS" | "-" => Some("Minus"),
        "EQUAL" | "=" => Some("Equal"),
        "BRACKETLEFT" | "[" => Some("BracketLeft"),
        "BRACKETRIGHT" | "]" => Some("BracketRight"),
        "SEMICOLON" | ";" => Some("Semicolon"),
        "QUOTE" | "'" => Some("Quote"),
        "COMMA" | "," => Some("Comma"),
        "PERIOD" | "." => Some("Period"),
        "SLASH" | "/" => Some("Slash"),
        "BACKSLASH" | "\\" => Some("Backslash"),
        _ => None,
    };
    if let Some(key) = named {
        return Some(key.to_owned());
    }
    if upper.len() == 1 {
        let ch = upper.as_bytes()[0];
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            return Some(upper);
        }
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u8>() {
            if (1..=12).contains(&num) && rest == num.to_string() {
                return Some(format!("F{num}"));
            }
        }
    }
    None
}

impl HotkeySpec {
    pub fn parse(input: &str) -> Result<Self, PlatformError> {
        let invalid = |msg| PlatformError::OsFailure(msg);
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(invalid("快捷键不能为空".into()));
        }
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut super_key = false;
        let mut key: Option<String> = None;

        for token in trimmed.split('+') {
            let part = token.trim();
            if part.is_empty() {
                return Err(invalid("快捷键格式无效".into()));
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => {
                    if ctrl {
                        return Err(invalid("快捷键包含重复修饰键".into()));
                    }
                    ctrl = true;
                }
                "alt" => {
                    if alt {
                        return Err(invalid("快捷键包含重复修饰键".into()));
                    }
                    alt = true;
                }
                "shift" => {
                    if shift {
                        return Err(invalid("快捷键包含重复修饰键".into()));
                    }
                    shift = true;
                }
                "win" | "meta" | "super" => {
                    if super_key {
                        return Err(invalid("快捷键包含重复修饰键".into()));
                    }
                    super_key = true;
                }
                "esc" | "escape" => {
                    return Err(invalid("Escape 已保留，不能作为快捷对话快捷键".into()));
                }
                _ => {
                    if key.is_some() {
                        return Err(invalid("快捷键只能包含一个主键".into()));
                    }
                    let normalized = normalize_main_key(part)
                        .ok_or_else(|| invalid(format!("不支持的按键：{part}")))?;
                    key = Some(normalized);
                }
            }
        }

        if !(ctrl || alt || shift || super_key) {
            return Err(invalid(
                "快捷键必须至少包含一个修饰键（Ctrl/Alt/Shift/Win）".into(),
            ));
        }
        let key = key.ok_or_else(|| invalid("快捷键缺少主键".into()))?;
        if ctrl && alt && key == "Delete" {
            return Err(invalid("Ctrl+Alt+Delete 为系统保留快捷键".into()));
        }
        if super_key && key == "L" && !ctrl && !alt && !shift {
            return Err(invalid("Win+L 为系统锁屏保留快捷键".into()));
        }
        Ok(Self {
            ctrl,
            alt,
            shift,
            super_key,
            key,
        })
    }

    pub fn canonical(&self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.super_key {
            parts.push("Win");
        }
        parts.push(&self.key);
        parts.join("+")
    }

    #[cfg(windows)]
    fn win32_modifiers_and_vk(&self) -> Result<(u32, u32), PlatformError> {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let mut mods = MOD_NOREPEAT.0;
        if self.ctrl {
            mods |= MOD_CONTROL.0;
        }
        if self.alt {
            mods |= MOD_ALT.0;
        }
        if self.shift {
            mods |= MOD_SHIFT.0;
        }
        if self.super_key {
            mods |= MOD_WIN.0;
        }
        let vk: u32 = match self.key.as_str() {
            "Space" => u32::from(VK_SPACE.0),
            "Tab" => u32::from(VK_TAB.0),
            "Enter" => u32::from(VK_RETURN.0),
            "Backspace" => u32::from(VK_BACK.0),
            "Insert" => u32::from(VK_INSERT.0),
            "Delete" => u32::from(VK_DELETE.0),
            "Home" => u32::from(VK_HOME.0),
            "End" => u32::from(VK_END.0),
            "PageUp" => u32::from(VK_PRIOR.0),
            "PageDown" => u32::from(VK_NEXT.0),
            "Up" => u32::from(VK_UP.0),
            "Down" => u32::from(VK_DOWN.0),
            "Left" => u32::from(VK_LEFT.0),
            "Right" => u32::from(VK_RIGHT.0),
            "Backquote" => u32::from(VK_OEM_3.0),
            "Minus" => u32::from(VK_OEM_MINUS.0),
            "Equal" => u32::from(VK_OEM_PLUS.0),
            "BracketLeft" => u32::from(VK_OEM_4.0),
            "BracketRight" => u32::from(VK_OEM_6.0),
            "Semicolon" => u32::from(VK_OEM_1.0),
            "Quote" => u32::from(VK_OEM_7.0),
            "Comma" => u32::from(VK_OEM_COMMA.0),
            "Period" => u32::from(VK_OEM_PERIOD.0),
            "Slash" => u32::from(VK_OEM_2.0),
            "Backslash" => u32::from(VK_OEM_5.0),
            k if k.len() == 1
                && (k.as_bytes()[0].is_ascii_uppercase() || k.as_bytes()[0].is_ascii_digit()) =>
            {
                u32::from(k.as_bytes()[0])
            }
            k if k.starts_with('F') => {
                let n: u32 = k[1..]
                    .parse()
                    .map_err(|_| PlatformError::OsFailure(format!("invalid function key: {k}")))?;
                u32::from(VK_F1.0) + (n - 1)
            }
            other => {
                return Err(PlatformError::OsFailure(format!(
                    "unsupported virtual key: {other}"
                )));
            }
        };
        Ok((mods, vk))
    }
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
        Self::bind("emergency-key", None, callback)
    }
    pub fn spotlight(callback: impl Fn() + Send + 'static) -> Result<Self, PlatformError> {
        let spec = HotkeySpec::parse(DEFAULT_SPOTLIGHT_HOTKEY)?;
        Self::spotlight_with(&spec, callback)
    }
    pub fn spotlight_with(
        spec: &HotkeySpec,
        callback: impl Fn() + Send + 'static,
    ) -> Result<Self, PlatformError> {
        Self::bind("spotlight-key", Some(spec.clone()), callback)
    }
    #[cfg(not(windows))]
    fn bind(
        _: &'static str,
        _: Option<HotkeySpec>,
        _: impl Fn() + Send + 'static,
    ) -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported("global hotkey"))
    }

    #[cfg(windows)]
    fn bind(
        name: &'static str,
        spotlight_spec: Option<HotkeySpec>,
        callback: impl Fn() + Send + 'static,
    ) -> Result<Self, PlatformError> {
        use windows::Win32::{
            System::Threading::GetCurrentThreadId,
            UI::{
                Input::KeyboardAndMouse::{
                    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
                    MOD_NOREPEAT, MOD_SHIFT, VK_ESCAPE,
                },
                WindowsAndMessaging::{GetMessageW, PeekMessageW, MSG, PM_NOREMOVE, WM_HOTKEY},
            },
        };
        let (mods, vk) = match spotlight_spec {
            Some(spec) => {
                let (m, v) = spec.win32_modifiers_and_vk()?;
                (HOT_KEY_MODIFIERS(m), v)
            }
            None => (
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(VK_ESCAPE.0),
            ),
        };
        const ID: i32 = 1;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || unsafe {
                // Create the queue before publishing the thread id, even on immediate Drop.
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                if let Err(err) = RegisterHotKey(None, ID, mods, vk) {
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
            PathBuf::from("local/DesktopPokemon")
        );
        assert_eq!(
            data_dir(None, Some("home".into())),
            PathBuf::from("home/.local/share/DesktopPokemon")
        );
        assert_eq!(
            data_dir(None, None),
            env::current_dir().unwrap().join("DesktopPokemon")
        );
    }

    #[test]
    fn migrates_legacy_user_data_once_without_copying_executables() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("legacy");
        let target = dir.path().join("target");
        fs::create_dir_all(legacy.join("data")).unwrap();
        fs::create_dir_all(legacy.join("backups")).unwrap();
        fs::create_dir_all(legacy.join("config")).unwrap();
        fs::write(legacy.join("data/memory.db"), b"sqlite-legacy").unwrap();
        fs::write(legacy.join("backups/pending-update.json"), b"{}").unwrap();
        fs::write(legacy.join("config/app.json"), b"{\"config_version\":2}").unwrap();
        fs::write(legacy.join("DesktopPokemonPet.exe"), b"bin").unwrap();

        assert!(migrate_legacy_dir(&legacy, &target).unwrap());
        assert_eq!(
            fs::read(target.join("data/memory.db")).unwrap(),
            b"sqlite-legacy"
        );
        assert!(target.join("backups/pending-update.json").is_file());
        assert!(target.join("config/app.json").is_file());
        assert!(!target.join("DesktopPokemonPet.exe").exists());

        // Subsequent runs must be a no-op and never overwrite target data.
        fs::write(target.join("data/memory.db"), b"sqlite-new").unwrap();
        assert!(!migrate_legacy_dir(&legacy, &target).unwrap());
        assert_eq!(
            fs::read(target.join("data/memory.db")).unwrap(),
            b"sqlite-new"
        );
    }

    #[test]
    fn parses_and_normalizes_custom_hotkeys() {
        assert_eq!(
            HotkeySpec::parse("alt+space").unwrap().canonical(),
            "Alt+Space"
        );
        assert_eq!(
            HotkeySpec::parse("shift + control + k")
                .unwrap()
                .canonical(),
            "Ctrl+Shift+K"
        );
        assert_eq!(HotkeySpec::parse("meta+f9").unwrap().canonical(), "Win+F9");
        assert_eq!(
            HotkeySpec::parse("Ctrl+Alt+`").unwrap().canonical(),
            "Ctrl+Alt+Backquote"
        );
        assert_eq!(HotkeySpec::parse("Ctrl+9").unwrap().canonical(), "Ctrl+9");
        for bad in [
            "",
            "Space",
            "Ctrl",
            "Ctrl+Ctrl+K",
            "Alt+Escape",
            "Ctrl+Alt+Shift+Esc",
            "Ctrl+Alt+Delete",
            "Win+L",
            "Ctrl+K+J",
            "Ctrl+F13",
            "Ctrl+F0",
            "Ctrl+UnknownKey",
            "Ctrl++K",
        ] {
            assert!(HotkeySpec::parse(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn local_calendar_matches_offset_variant_and_weekday() {
        let sample_ms = 1_798_785_614_000_i64; // 2027-01-01 (Friday)
        let (h, m, day, offset) = local_calendar_with_offset(sample_ms);
        assert_eq!(local_calendar(sample_ms), (h, m, day));
        assert_eq!(offset, local_utc_offset_ms(sample_ms));
        assert_eq!(offset % 1000, 0);
        assert!(h < 24 && m < 60);
        // 1970-01-01 was Thursday (ISO weekday 4).
        let iso_weekday = |d: u64| ((d + 3) % 7) + 1;
        assert_eq!(iso_weekday(0), 4);
        assert_eq!(iso_weekday(4), 1);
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
