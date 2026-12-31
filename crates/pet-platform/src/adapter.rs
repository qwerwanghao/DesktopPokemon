use crate::{SandboxedProcessOutput, SandboxedProcessSpec};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PresenceSignals {
    pub idle_ms: Option<u64>,
    pub session_locked: Option<bool>,
    pub display_off: Option<bool>,
    pub suspended: Option<bool>,
    pub audio_active: Option<bool>,
    pub fullscreen_or_presentation: Option<bool>,
    pub sampled_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MonitorRect {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_area_x: i32,
    pub work_area_y: i32,
    pub work_area_width: u32,
    pub work_area_height: u32, // 扣除任务栏后的高度
    pub dpi_scale: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VolumeSnapshot {
    pub master_scalar: f32, // 0.0..=1.0
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowSnapshot {
    pub handle_token: u64,
}

#[derive(Debug, thiserror::Error, Serialize, PartialEq)]
#[serde(tag = "code", content = "detail")]
pub enum PlatformError {
    #[error("insufficient privilege (UIPI): cannot control elevated window")]
    PrivilegeInsufficientUipi,
    #[error("unsupported on current platform: {0}")]
    Unsupported(&'static str),
    #[error("sensor unavailable: {0}")]
    SensorUnavailable(String),
    #[error("os api failed: {0}")]
    OsFailure(String),
}

#[async_trait]
pub trait PlatformAdapter: Send + Sync {
    fn platform_kind(&self) -> &'static str;
    async fn dpapi_smoke_probe(&self) -> Result<DpapiSmokeResult, PlatformError>;
    async fn check_foreground_privilege(&self) -> Result<(), PlatformError>;
    async fn sample_presence(&self) -> Result<PresenceSignals, PlatformError>;
    async fn list_monitors(&self) -> Result<Vec<MonitorRect>, PlatformError>;

    // 系统干预（均须先经 PermissionGateway 鉴权并先保存快照）
    async fn get_master_volume(&self) -> Result<VolumeSnapshot, PlatformError>;
    async fn set_master_volume(&self, level: f32, muted: bool) -> Result<(), PlatformError>;
    async fn media_play_pause(&self) -> Result<(), PlatformError>;
    /// 非管理员进程遇管理员前景窗口必须返回 Err(PlatformError::PrivilegeInsufficientUipi)
    async fn minimize_foreground_window(&self) -> Result<WindowSnapshot, PlatformError>;
    /// After dispatch, cancellation must preserve the target for rollback.
    /// A cancelled call's snapshot is not evidence that minimize completed.
    async fn minimize_for_reminder(
        &self,
        _cancel: &CancellationToken,
    ) -> Result<WindowSnapshot, PlatformError> {
        self.minimize_foreground_window().await
    }
    async fn restore_window(&self, snap: &WindowSnapshot) -> Result<(), PlatformError>;
    /// Only after independent lock opt-in and permission evaluation. Never expose via spike IPC.
    async fn lock_workstation(&self) -> Result<(), PlatformError>;
    async fn send_toast(&self, title: &str, body: &str) -> Result<(), PlatformError>;

    // 开机自启（仅写入 HKCU\...\Run，禁止提权）
    async fn set_autostart(&self, enabled: bool) -> Result<(), PlatformError>;
    async fn get_autostart(&self) -> Result<bool, PlatformError>;

    // 受控子进程（Windows 挂载 Job Object; Linux 使用 process_group）
    /// The caller owns per-frame timeouts and must drop the session on cancellation.
    fn spawn_sandboxed_stdio(
        &self,
        spec: SandboxedProcessSpec,
    ) -> Result<crate::SandboxedStdio, PlatformError> {
        crate::SandboxedStdio::spawn(spec)
    }
    async fn run_sandboxed_command(
        &self,
        spec: SandboxedProcessSpec,
        cancel: CancellationToken,
    ) -> Result<SandboxedProcessOutput, PlatformError>;
}

#[derive(Debug, Serialize, PartialEq)]
pub struct DpapiSmokeResult {
    pub target: &'static str,
    pub matched: bool,
    pub deleted: bool,
}

impl From<std::io::Error> for PlatformError {
    fn from(e: std::io::Error) -> Self {
        Self::OsFailure(e.to_string())
    }
}

/// Physical desktop coordinates, including negative origins and top/left taskbars.
#[derive(Debug, PartialEq)]
pub struct StageBounds {
    pub x: i32,
    pub y: i32,
    pub size: u32,
}

pub fn target_monitor<'a>(
    monitors: &'a [MonitorRect],
    id: &str,
) -> Result<&'a MonitorRect, PlatformError> {
    monitors
        .iter()
        .find(|m| m.id == id)
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first())
        .ok_or_else(|| PlatformError::SensorUnavailable("no monitors".into()))
}

impl MonitorRect {
    pub fn stage_bounds(&self, position: Option<(i32, i32)>) -> StageBounds {
        let size = (320.0 * self.dpi_scale).round() as u32;
        let right = self.work_area_x + self.work_area_width.saturating_sub(size) as i32;
        let bottom = self.work_area_y + self.work_area_height.saturating_sub(size) as i32;
        let (x, y) = position.unwrap_or((right, bottom));
        StageBounds {
            x: x.clamp(self.work_area_x, right),
            y: y.clamp(self.work_area_y, bottom),
            size,
        }
    }
}

pub(crate) fn validate_volume(level: f32) -> Result<(), PlatformError> {
    if (0.0..=1.0).contains(&level) {
        Ok(())
    } else {
        Err(PlatformError::OsFailure("invalid volume".into()))
    }
}
