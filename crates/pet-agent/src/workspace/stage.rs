//! [V1-Must] Desktop preferences and the last user-selected location.
use super::*;
use pet_platform::{StageAnchor, MAX_STAGE_SCALE, MIN_STAGE_SCALE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StageSettings {
    pub auto_hide_on_fullscreen: bool,
    pub scale_percent: u16,
    pub opacity_percent: u8,
    pub snap_to_edges: bool,
    pub lock_position: bool,
    pub click_through: bool,
}

impl Default for StageSettings {
    fn default() -> Self {
        Self {
            auto_hide_on_fullscreen: true,
            scale_percent: 100,
            opacity_percent: 100,
            snap_to_edges: true,
            lock_position: false,
            click_through: false,
        }
    }
}

// The tray, dashboard and stage can all edit different fields concurrently.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagePatch {
    pub auto_hide_on_fullscreen: Option<bool>,
    pub scale_percent: Option<u16>,
    pub opacity_percent: Option<u8>,
    pub snap_to_edges: Option<bool>,
    pub lock_position: Option<bool>,
    pub click_through: Option<bool>,
}

impl StageSettings {
    pub(super) fn validate(&self) -> Result<()> {
        if !(MIN_STAGE_SCALE..=MAX_STAGE_SCALE).contains(&self.scale_percent)
            || !(25..=100).contains(&self.opacity_percent)
        {
            return Err("桌宠大小应为 75%–150%，不透明度应为 25%–100%".into());
        }
        Ok(())
    }

    fn apply(&mut self, patch: StagePatch) {
        self.auto_hide_on_fullscreen = patch
            .auto_hide_on_fullscreen
            .unwrap_or(self.auto_hide_on_fullscreen);
        self.scale_percent = patch.scale_percent.unwrap_or(self.scale_percent);
        self.opacity_percent = patch.opacity_percent.unwrap_or(self.opacity_percent);
        self.snap_to_edges = patch.snap_to_edges.unwrap_or(self.snap_to_edges);
        self.lock_position = patch.lock_position.unwrap_or(self.lock_position);
        self.click_through = patch.click_through.unwrap_or(self.click_through);
    }
}

impl Workspace {
    pub fn stage_settings(&self) -> StageSettings {
        self.config.read().unwrap().stage
    }

    pub fn stage_anchor(&self) -> Option<StageAnchor> {
        self.config.read().unwrap().stage_anchor.clone()
    }

    pub fn save_stage(&self, patch: StagePatch) -> Result<StageSettings> {
        self.gateway("workspace.admin", None, &Value::Null)?;
        self.change(|c| c.stage.apply(patch))?;
        Ok(self.stage_settings())
    }

    // Called by the host after a completed drag or an explicit reposition.
    // Never let a background write replace a damaged or newer config file.
    pub fn remember_stage(&self, anchor: Option<StageAnchor>) -> Result<()> {
        self.gateway("workspace.admin", None, &Value::Null)?;
        if self.warning.load(Ordering::Acquire) {
            return Err("配置异常，暂时无法保存桌宠位置".into());
        }
        if self.stage_anchor() != anchor {
            self.change(|c| c.stage_anchor = anchor)?;
        }
        Ok(())
    }
}
