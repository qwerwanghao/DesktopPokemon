//! [V1-Must] Stage placement in physical pixels. Only persist a monitor ID and
//! a fraction of the available travel, never cursor coordinates.
use crate::{target_monitor, MonitorRect, PlatformError, StageBounds};
use serde::{Deserialize, Serialize};

const UNITS: u32 = 1_000_000;
pub const MIN_STAGE_SCALE: u16 = 75;
pub const MAX_STAGE_SCALE: u16 = 150;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageAnchor {
    pub monitor_id: String,
    pub x: u32,
    pub y: u32,
}

impl StageAnchor {
    pub fn valid(&self) -> bool {
        !self.monitor_id.is_empty()
            && self.monitor_id.len() <= 128
            && !self.monitor_id.chars().any(char::is_control)
            && self.x <= UNITS
            && self.y <= UNITS
    }
}

impl MonitorRect {
    fn travel(&self, scale: u16) -> (u32, u32, u32) {
        let logical = 320. * f64::from(scale.clamp(MIN_STAGE_SCALE, MAX_STAGE_SCALE)) / 100.;
        let size = ((logical * self.dpi_scale).round() as u32)
            .min(self.work_area_width)
            .min(self.work_area_height)
            .max(1);
        (
            size,
            self.work_area_width.saturating_sub(size),
            self.work_area_height.saturating_sub(size),
        )
    }

    pub fn restore_stage(&self, scale: u16, saved: Option<&StageAnchor>) -> StageBounds {
        let (size, dx, dy) = self.travel(scale);
        let anchor = saved.filter(|a| a.valid() && a.monitor_id == self.id);
        let axis = |origin: i32, travel: u32, part: u32| {
            let offset = (f64::from(travel) * f64::from(part) / f64::from(UNITS)).round();
            origin.saturating_add(offset as i32)
        };
        StageBounds {
            x: axis(self.work_area_x, dx, anchor.map_or(UNITS, |a| a.x)),
            y: axis(self.work_area_y, dy, anchor.map_or(UNITS, |a| a.y)),
            size,
        }
    }

    pub fn stage_anchor(&self, scale: u16, x: i32, y: i32, snap: bool) -> StageAnchor {
        let (_, dx, dy) = self.travel(scale);
        let margin = if snap {
            (12. * self.dpi_scale).round() as u32
        } else {
            0
        };
        let axis = |pos: i32, origin: i32, travel: u32| {
            let offset = pos.saturating_sub(origin).max(0) as u32;
            let offset = offset.min(travel);
            if offset <= margin && offset <= travel / 2 {
                0
            } else if travel - offset <= margin {
                UNITS
            } else {
                (f64::from(offset) * f64::from(UNITS) / f64::from(travel)).round() as u32
            }
        };
        StageAnchor {
            monitor_id: self.id.clone(),
            x: axis(x, self.work_area_x, dx),
            y: axis(y, self.work_area_y, dy),
        }
    }
}

pub fn stage_monitor<'a>(
    monitors: &'a [MonitorRect],
    bounds: &StageBounds,
) -> Result<&'a MonitorRect, PlatformError> {
    let x = i64::from(bounds.x) + i64::from(bounds.size) / 2;
    let y = i64::from(bounds.y) + i64::from(bounds.size) / 2;
    let hit = monitors.iter().find(|m| {
        (0..i64::from(m.width)).contains(&(x - i64::from(m.x)))
            && (0..i64::from(m.height)).contains(&(y - i64::from(m.y)))
    });
    target_monitor(monitors, hit.map_or("", |m| &m.id))
}
