//! [V1-Must] Local update cadence and reminders. The cache is display-only:
//! the installer must fetch live metadata and verify the signed package again.
use super::*;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const CACHE: &str = "config/update-check.json";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateCache {
    current_version: String,
    #[serde(skip)]
    installed_notes: Option<String>,
    last_attempt_ms: Option<i64>,
    failed: bool,
    target_version: Option<String>,
    notes: Option<String>,
    skipped: bool,
    later_until_ms: Option<i64>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateReminder {
    Later,
    Skip,
    Resume,
}

impl UpdateCache {
    pub(super) fn load(root: &Path) -> Self {
        // Missing, malformed or stale metadata cannot be used to authorize installs.
        let path = root.join(CACHE);
        let cached = fs::metadata(&path)
            .ok()
            .filter(|meta| meta.len() <= 64 * 1024)
            .and_then(|_| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        match cached {
            Some(state) if state.current_version == CURRENT => state,
            Some(state) if state.target_version.as_deref() == Some(CURRENT) && !state.failed => {
                Self {
                    installed_notes: state.notes,
                    ..Default::default()
                }
            }
            _ => Self::default(),
        }
    }

    fn due(&self, at: i64) -> bool {
        self.last_attempt_ms
            .is_none_or(|last| at < last || at.saturating_sub(last) >= DAY_MS)
    }

    fn visible(&self, at: i64) -> bool {
        self.target_version.is_some()
            && !self.skipped
            && self.later_until_ms.is_none_or(|t| t <= at)
    }

    fn result(&mut self, target: Option<&str>, notes: Option<&str>) {
        if self.target_version.as_deref() != target {
            self.skipped = false;
            self.later_until_ms = None;
        }
        self.target_version = target.map(str::to_owned);
        self.notes = target.and(notes).map(|n| n.chars().take(4096).collect());
        self.failed = false;
    }
}

impl Workspace {
    fn store_update_cache(&self, state: &mut UpdateCache, next: UpdateCache) -> Result<()> {
        self.running()?;
        atomic_replace(&self.root.join(CACHE), &serde_json::to_vec(&next)?, false)?;
        *state = next;
        Ok(())
    }

    /// Reserve the interval before network I/O. Even an interrupted or offline
    /// check must not start an automatic retry loop across process restarts.
    pub fn begin_update_check(&self, automatic: bool, at: i64) -> Result<bool> {
        if automatic
            && (!self.config.read().unwrap().updates.auto_check
                || self.warning.load(Ordering::Acquire)
                || self.focus.load(Ordering::Acquire)
                || self.pending_update().is_some()
                || !self.update_cache.lock().unwrap().due(at))
        {
            return Ok(false);
        }
        self.gateway("workspace.admin", None, &Value::Null)?;
        let mut state = self.update_cache.lock().unwrap();
        if automatic && !state.due(at) {
            return Ok(false);
        }
        let next = UpdateCache {
            current_version: CURRENT.into(),
            last_attempt_ms: Some(at),
            failed: true,
            ..state.clone()
        };
        self.store_update_cache(&mut state, next)?;
        Ok(true)
    }

    pub fn finish_update_check(&self, target: Option<&str>, notes: Option<&str>) -> Result<()> {
        self.gateway("workspace.admin", None, &Value::Null)?;
        let mut state = self.update_cache.lock().unwrap();
        let mut next = state.clone();
        next.result(target, notes);
        self.store_update_cache(&mut state, next)
    }

    // On Windows a successful handoff exits the process. If launching failed
    // before the first start, leave the snapshot intact and allow a retry.
    pub fn installer_failed(&self, version: &str) -> Result<()> {
        self.gateway("workspace.admin", None, &Value::Null)?;
        let mut pending = self.pending_update.lock().unwrap();
        let expected = pending
            .as_ref()
            .filter(|status| status.to_version == version)
            .ok_or("更新状态已变化，请重新启动应用检查恢复选项")?;
        crate::release::cancel_unstarted_update(&self.root, expected)?;
        *pending = None;
        Ok(())
    }

    pub fn authorize_install(&self, version: &str) -> Result<()> {
        self.gateway("workspace.admin", None, &Value::Null)?;
        if self.pending_update().is_some() {
            return Err("请先处理上一次更新的恢复提示".into());
        }
        let state = self.update_cache.lock().unwrap();
        if state.failed || state.target_version.as_deref() != Some(version) {
            return Err("更新信息已变化，请重新检查并确认版本".into());
        }
        Ok(())
    }

    pub(super) fn update_status(&self, at: i64) -> Value {
        let state = self.update_cache.lock().unwrap();
        json!({
            "last_attempt_ms":state.last_attempt_ms,
            "failed":state.failed,
            "target_version":state.target_version,
            "notes":state.notes,
            "installed_notes":state.installed_notes,
            "skipped":state.skipped,
            "later_until_ms":state.later_until_ms,
            "notify":state.visible(at) && !state.failed,
        })
    }

    pub(super) fn update_reminder(
        &self,
        version: &str,
        action: UpdateReminder,
        at: i64,
    ) -> Result<()> {
        let mut state = self.update_cache.lock().unwrap();
        if state.target_version.as_deref() != Some(version) {
            return Err("更新版本已变化，请重新检查".into());
        }
        let next = UpdateCache {
            skipped: matches!(action, UpdateReminder::Skip),
            later_until_ms: matches!(action, UpdateReminder::Later)
                .then(|| at.saturating_add(DAY_MS)),
            ..state.clone()
        };
        self.store_update_cache(&mut state, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_attempt_and_reminders_use_rolling_intervals() {
        let mut state = UpdateCache {
            last_attempt_ms: Some(100),
            ..Default::default()
        };
        assert!(!state.due(99 + DAY_MS));
        assert!(state.due(100 + DAY_MS));
        assert!(state.due(1));
        state.result(Some("1.2.3"), None);
        state.later_until_ms = Some(101 + DAY_MS);
        assert!(!state.visible(100 + DAY_MS));
        assert!(state.visible(101 + DAY_MS));
        state.skipped = true;
        state.result(Some("1.2.3"), None);
        assert!(!state.visible(i64::MAX));
        state.result(Some("1.2.4"), None);
        assert!(state.visible(100));
        state.result(None, None);
        assert!(!state.visible(100));
    }
}
