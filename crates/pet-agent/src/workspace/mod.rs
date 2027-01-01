//! [V1-Must] Per-user services. The desktop host supplies paths, window
//! authority and lifecycle events. No raw file paths are accepted over IPC.
mod config;
mod data;
mod stage;
mod updates;
pub use config::*;
pub use data::*;
pub use stage::*;
use updates::UpdateCache;
pub use updates::UpdateReminder;

use crate::{now, uid, DirectorPolicy, HostServices};
use pet_core::{InterventionMode, RiskLevel, VerificationClass};
use pet_memory::MemoryDb;
use pet_platform::{SecretBackend, SECRET_PREFIX};
use pet_security::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, RwLock,
    },
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct Workspace {
    root: PathBuf,
    db: Arc<MemoryDb>,
    platform: Arc<dyn pet_platform::PlatformAdapter>,
    secret_backend: Arc<dyn SecretBackend>,
    config: RwLock<Config>,
    warning: AtomicBool,
    warning_detail: RwLock<Option<String>>,
    config_too_new: AtomicBool,
    update_cache: Mutex<UpdateCache>,
    pending_update: Mutex<Option<crate::release::PendingUpdateStatus>>,
    // Serialize config & maintenance writes. Never take this mutex on emergency.
    admin: AsyncMutex<()>,
    active: Mutex<CancellationToken>,
    focus: AtomicBool,
    stopped: AtomicBool,
    hotkeys: Mutex<[bool; 2]>,
}

impl Workspace {
    pub fn new(
        root: PathBuf,
        base: &HostServices,
        secret_backend: Arc<dyn SecretBackend>,
    ) -> Result<Self> {
        let db = base.db.clone();
        crate::ensure_default_workspace_seed(&db, now())?;
        let ws = Self {
            update_cache: Mutex::new(UpdateCache::load(&root)),
            root,
            db,
            platform: base.platform.clone(),
            secret_backend,
            config: Default::default(),
            warning: false.into(),
            warning_detail: Default::default(),
            config_too_new: false.into(),
            pending_update: Default::default(),
            admin: Default::default(),
            active: Default::default(),
            focus: false.into(),
            stopped: false.into(),
            hotkeys: Default::default(),
        };
        ws.load()?;
        Ok(ws)
    }

    pub fn emergency(&self) {
        self.active.lock().unwrap().cancel();
        *self.active.lock().unwrap() = CancellationToken::new();
    }

    pub fn set_hotkeys(&self, emergency: bool, spotlight: bool) {
        *self.hotkeys.lock().unwrap() = [emergency, spotlight];
    }

    pub fn spotlight_hotkey(&self) -> String {
        self.config.read().unwrap().shortcuts.spotlight.clone()
    }

    pub fn auto_hide_on_fullscreen(&self) -> bool {
        self.config.read().unwrap().stage.auto_hide_on_fullscreen
    }

    pub fn hermes_settings(&self) -> HermesSettings {
        self.config.read().unwrap().hermes.clone()
    }

    pub fn save_hermes_settings(&self, hermes: HermesSettings) -> Result<HermesSettings> {
        self.gateway("workspace.admin", &Value::Null)?;
        self.change(|c| c.hermes = hermes)?;
        Ok(self.hermes_settings())
    }

    pub fn load_pause_until(&self, now_ms: i64) -> Option<i64> {
        let path = self.root.join("config/reminder-pause.json");
        let bytes = fs::read(path).ok()?;
        let value = serde_json::from_slice::<Value>(&bytes).ok()?;
        value
            .get("paused_until_ms")
            .and_then(Value::as_i64)
            .filter(|&until| until > now_ms)
    }

    pub fn save_pause_until(&self, until: Option<i64>) -> Result<()> {
        let path = self.root.join("config/reminder-pause.json");
        match until {
            Some(ts) => atomic_replace(
                &path,
                &serde_json::to_vec(&json!({ "paused_until_ms": ts }))?,
                false,
            ),
            None => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            },
        }
    }

    pub fn set_spotlight_hotkey(&self, hotkey: &str) -> Result<String> {
        self.gateway("workspace.admin", &Value::Null)?;
        let canonical = pet_platform::HotkeySpec::parse(hotkey)?.canonical();
        self.change(|c| c.shortcuts.spotlight = canonical.clone())?;
        Ok(canonical)
    }

    pub fn set_pending_update(&self, status: Option<crate::release::PendingUpdateStatus>) {
        *self.pending_update.lock().unwrap() = status;
    }

    pub fn pending_update(&self) -> Option<crate::release::PendingUpdateStatus> {
        self.pending_update.lock().unwrap().clone()
    }

    pub fn prepare_update(
        &self,
        from_version: &str,
        to_version: &str,
    ) -> Result<crate::release::PendingUpdateMarker> {
        let marker = crate::release::prepare_update_snapshot(
            &self.root,
            &self.db,
            from_version,
            to_version,
            now(),
        )?;
        self.set_pending_update(Some(crate::release::PendingUpdateStatus::from(&marker)));
        Ok(marker)
    }

    pub fn export_diagnostic_zip(
        &self,
        perf_snapshot: Option<Value>,
        webview2_version: Option<&str>,
    ) -> Result<(String, Vec<u8>)> {
        self.gateway("workspace.admin", &Value::Null)?;
        let c = self.current();
        let at = now();
        let crash_events = self.db.recent_audit_events("crash", 200)?.len();
        let summary = json!({
            "app_version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "os_version": pet_platform::host_os_version(),
            "webview2_version": webview2_version,
            "config_version": c.config_version,
            "config_warning": self.warning.load(Ordering::Acquire),
            "config_summary": {
                "hermes_enabled": c.hermes.enabled,
                "mcp_bridge_enabled": c.hermes.mcp_bridge_enabled,
                "lock_screen_opt_in": crate::lock_screen_opt_in(&self.db, at),
                "auto_check_updates": c.updates.auto_check,
                "auto_hide_on_fullscreen": c.stage.auto_hide_on_fullscreen,
                "retention_days": c.retention,
            },
            "recovery_summary": {
                "recent_crash_audit_count": crash_events,
            },
            "latest_perf_snapshot": perf_snapshot,
            "pending_update": self.pending_update(),
        });
        Ok(crate::release::build_diagnostic_zip(
            &self.root, &summary, at,
        )?)
    }

    pub fn set_focus(&self, dnd: bool) {
        self.focus.store(dnd, Ordering::Release)
    }

    pub fn policy(&self) -> DirectorPolicy {
        self.config.read().unwrap().policy.director()
    }

    pub fn set_mode(&self, mode: InterventionMode) -> Result<()> {
        self.change(|c| c.policy.mode = mode)
    }

    fn running(&self) -> Result<()> {
        if self.stopped.load(Ordering::Acquire) {
            Err("服务已停止，请重启".into())
        } else {
            Ok(())
        }
    }

    fn gateway(&self, tool: &str, args: &Value) -> Result<()> {
        self.running()?;
        let d = PermissionGateway::new(&*self.db).evaluate(&PermissionRequest {
            source: PermissionSource::Agent,
            principal: "agent",
            skill_trust: Default::default(),
            mcp_server_reviewed: false,
            mcp_read_only: None,
            tool_id: tool,
            target_scope: "workspace",
            args,
            risk: RiskLevel::L0,
            rung: Rung::R0,
            mode: self.policy().mode,
            custom: Default::default(),
            focus_or_fullscreen_dnd: false,
            now_ms: now(),
        });
        if d != PermissionDecision::Allowed {
            return Err("权限不足或服务尚未审核".into());
        }
        Ok(())
    }

    fn purge_legacy_secrets(&self) -> Result<usize> {
        let mut count = 0;
        for name in self.secret_backend.list_secret_targets(SECRET_PREFIX)? {
            if !name.starts_with(SECRET_PREFIX) {
                return Err("凭据命名空间异常".into());
            }
            count += usize::from(self.secret_backend.delete_secret(&name)?);
        }
        if !self
            .secret_backend
            .list_secret_targets(SECRET_PREFIX)?
            .is_empty()
        {
            return Err("凭据清理未完成".into());
        }
        Ok(count)
    }
}

impl Workspace {
    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn desktop(_: &HostServices) -> Result<Self> {
        Err("当前平台未配置凭据存储".into())
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn desktop(base: &HostServices) -> Result<Self> {
        #[cfg(windows)]
        let backend = pet_platform::Win32PlatformAdapter::default();
        #[cfg(target_os = "linux")]
        let backend = pet_platform::InMemorySecretBackend::default();
        Self::new(pet_platform::app_data_dir(), base, Arc::new(backend))
    }

    pub async fn tick(
        &self,
        director: &mut crate::PetDirector<'_>,
        at: i64,
        context: crate::DirectorContext,
        event: Option<pet_behavior::BehaviorEvent>,
    ) -> Result<crate::DirectorTick> {
        director.set_policy(self.policy());
        let pet = self.db.active_pet()?;
        let tick = if pet.pet_id != director.pet_id() {
            director.switch_pet(&pet.pet_id, at, context).await?
        } else {
            director.tick(at, context, event).await?
        };
        self.set_focus(tick.presence.focus_or_fullscreen_dnd);
        Ok(tick)
    }

    pub fn validate_maintenance(&self, cmd: &Maintenance) -> Result<()> {
        self.gateway("workspace.maintenance", &Value::Null)?;
        match cmd {
            Maintenance::FactoryWipe {
                confirmation,
                delete_pets,
                delete_skills,
            } => {
                FactoryWipePlan::confirmed(confirmation, *delete_pets, *delete_skills)?;
            }
            Maintenance::Restore { name } => {
                if !self.backups()?.contains(name) {
                    return Err("备份不存在".into());
                }
            }
            Maintenance::RollbackUpdate => {
                if crate::release::read_pending_marker(&self.root)?.is_none() {
                    return Err("没有可回滚的待确认更新".into());
                }
            }
        }
        Ok(())
    }
}
