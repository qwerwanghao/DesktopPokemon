//! Scriptable sensors and reversible device state. Credentials and Job Objects
//! have no mock success path. Unix commands really run in a fresh process group.
use crate::*;
use async_trait::async_trait;
use std::{collections::VecDeque, sync::Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct MockPlatformAdapter(Mutex<State>);

struct State {
    signals: PresenceSignals,
    script: VecDeque<PresenceSignals>,
    monitors: Vec<MonitorRect>,
    volume: VolumeSnapshot,
    minimized: bool,
    uipi: bool,
    autostart: bool,
    toasts: Vec<(String, String)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            signals: PresenceSignals {
                idle_ms: Some(0),
                session_locked: Some(false),
                display_off: Some(false),
                suspended: Some(false),
                audio_active: Some(false),
                fullscreen_or_presentation: Some(false),
                sampled_at_ms: 0,
            },
            script: VecDeque::new(),
            monitors: vec![MonitorRect {
                id: "mock-primary".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                work_area_x: 0,
                work_area_y: 0,
                work_area_width: 1920,
                work_area_height: 1040,
                dpi_scale: 1.,
                is_primary: true,
            }],
            volume: VolumeSnapshot {
                master_scalar: 0.5,
                muted: false,
            },
            minimized: false,
            uipi: false,
            autostart: false,
            toasts: vec![],
        }
    }
}

impl MockPlatformAdapter {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().expect("mock state poisoned")
    }
    pub fn script_presence(&self, samples: impl IntoIterator<Item = PresenceSignals>) {
        self.state().script = samples.into_iter().collect();
    }
    pub fn advance_ms(&self, ms: u64) {
        let s = &mut self.state().signals;
        s.sampled_at_ms = s.sampled_at_ms.saturating_add_unsigned(ms);
        s.idle_ms = s.idle_ms.map(|idle| idle.saturating_add(ms));
    }
    pub fn set_monitors(&self, monitors: Vec<MonitorRect>) {
        self.state().monitors = monitors;
    }
    pub fn inject_uipi_error(&self, enabled: bool) {
        self.state().uipi = enabled;
    }
    pub fn is_minimized(&self) -> bool {
        self.state().minimized
    }
    pub fn take_toasts(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.state().toasts)
    }
}

#[async_trait]
impl PlatformAdapter for MockPlatformAdapter {
    fn platform_kind(&self) -> &'static str {
        "linux_mock"
    }
    async fn sample_presence(&self) -> Result<PresenceSignals, PlatformError> {
        let mut s = self.state();
        if let Some(next) = s.script.pop_front() {
            s.signals = next;
        }
        Ok(s.signals.clone())
    }
    async fn list_monitors(&self) -> Result<Vec<MonitorRect>, PlatformError> {
        Ok(self.state().monitors.clone())
    }
    async fn get_master_volume(&self) -> Result<VolumeSnapshot, PlatformError> {
        Ok(self.state().volume.clone())
    }
    async fn set_master_volume(&self, level: f32, muted: bool) -> Result<(), PlatformError> {
        validate_volume(level)?;
        self.state().volume = VolumeSnapshot {
            master_scalar: level,
            muted,
        };
        Ok(())
    }
    async fn media_play_pause(&self) -> Result<(), PlatformError> {
        let s = &mut self.state().signals;
        s.audio_active = s.audio_active.map(|a| !a);
        Ok(())
    }
    async fn check_foreground_privilege(&self) -> Result<(), PlatformError> {
        if self.state().uipi {
            Err(PlatformError::PrivilegeInsufficientUipi)
        } else {
            Ok(())
        }
    }
    async fn minimize_foreground_window(&self) -> Result<WindowSnapshot, PlatformError> {
        self.check_foreground_privilege().await?;
        self.state().minimized = true;
        Ok(WindowSnapshot { handle_token: 1 })
    }
    async fn restore_window(&self, snap: &WindowSnapshot) -> Result<(), PlatformError> {
        self.check_foreground_privilege().await?;
        if snap.handle_token != 1 {
            return Err(PlatformError::OsFailure("unknown window".into()));
        }
        self.state().minimized = false;
        Ok(())
    }
    async fn lock_workstation(&self) -> Result<(), PlatformError> {
        self.state().signals.session_locked = Some(true);
        Ok(())
    }
    async fn send_toast(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        self.state().toasts.push((title.into(), body.into()));
        Ok(())
    }
    async fn set_autostart(&self, enabled: bool) -> Result<(), PlatformError> {
        self.state().autostart = enabled;
        Ok(())
    }
    async fn get_autostart(&self) -> Result<bool, PlatformError> {
        Ok(self.state().autostart)
    }
    async fn dpapi_smoke_probe(&self) -> Result<DpapiSmokeResult, PlatformError> {
        Err(PlatformError::Unsupported("Credential Manager"))
    }
    async fn run_sandboxed_command(
        &self,
        spec: SandboxedProcessSpec,
        cancel: CancellationToken,
    ) -> Result<SandboxedProcessOutput, PlatformError> {
        sandbox::run(spec, cancel).await
    }
}
