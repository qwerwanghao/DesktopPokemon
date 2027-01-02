//! [V1-Must] Native window authority and Spotlight/Hermes settings IPC boundary.
use super::*;
use pet_agent::workspace::{Admin, HermesSettings, Maintenance, Workspace};
use serde_json::Value;

pub(super) const SPOTLIGHT: &str = "spotlight";

#[tauri::command]
pub(super) async fn workspace_admin(window: WebviewWindow, command: Admin) -> Result<Value> {
    require(&window, "main")?;
    if let Admin::SaveStage { stage } = command {
        return request(window.app_handle(), Control::Stage(stage)).await;
    }
    let is_hermes_save = matches!(command, Admin::SaveHermes { .. });
    let prev_enabled = window.state::<Workspace>().hermes_settings().enabled;
    let result = window
        .state::<Workspace>()
        .admin(command)
        .await
        .map_err(failure)?;
    if is_hermes_save {
        let latest = window.state::<Workspace>().hermes_settings();
        window
            .state::<HermesHost>()
            .sync_settings(window.app_handle(), prev_enabled, &latest)
            .await;
        if let Some(spotlight) = window.app_handle().get_webview_window(SPOTLIGHT) {
            let _ = spotlight.emit("hermes-settings-changed", &latest);
        }
    }
    Ok(result)
}

#[tauri::command]
pub(super) async fn workspace_maintenance(
    window: WebviewWindow,
    command: Maintenance,
) -> Result<Value> {
    require(&window, "main")?;
    window
        .state::<Workspace>()
        .validate_maintenance(&command)
        .map_err(failure)?;
    request(window.app_handle(), Control::Maintenance(command)).await
}

#[tauri::command]
pub(super) fn hermes_settings_get(window: WebviewWindow) -> Result<HermesSettings> {
    if !matches!(window.label(), "main" | SPOTLIGHT) {
        return Err(PlatformError::Unsupported("wrong calling window"));
    }
    Ok(window.state::<Workspace>().hermes_settings())
}

#[tauri::command]
pub(super) async fn hermes_settings_save(
    window: WebviewWindow,
    settings: HermesSettings,
) -> Result<HermesSettings> {
    require(&window, "main")?;
    let prev_enabled = window.state::<Workspace>().hermes_settings().enabled;
    let saved = window
        .state::<Workspace>()
        .save_hermes_settings(settings)
        .map_err(failure)?;
    window
        .state::<HermesHost>()
        .sync_settings(window.app_handle(), prev_enabled, &saved)
        .await;
    if let Some(spotlight) = window.app_handle().get_webview_window(SPOTLIGHT) {
        let _ = spotlight.emit("hermes-settings-changed", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub(super) fn open_dashboard_tab(window: WebviewWindow, tab: String) -> Result<()> {
    if !matches!(window.label(), "main" | SPOTLIGHT | STAGE) {
        return Err(PlatformError::Unsupported("wrong calling window"));
    }
    if !matches!(
        tab.as_str(),
        "companion" | "reminders" | "hermes" | "settings"
    ) {
        return Err(PlatformError::Unsupported("unknown dashboard tab"));
    }
    let app = window.app_handle();
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        main.show().map_err(failure)?;
        main.set_focus().map_err(failure)?;
    }
    app.emit_to("main", "navigate-tab", tab).map_err(failure)?;
    Ok(())
}

#[tauri::command]
pub(super) async fn open_spotlight(
    window: WebviewWindow,
    session_id: Option<String>,
    request_id: Option<String>,
) -> Result<()> {
    if !matches!(window.label(), "main" | STAGE) {
        return Err(PlatformError::Unsupported("wrong calling window"));
    }
    show_spotlight_with_focus(window.app_handle(), false, session_id, request_id).map_err(failure)
}

const SPOTLIGHT_MIN_WIDTH: u32 = 560;
const SPOTLIGHT_DEFAULT_WIDTH: u32 = 640;
const SPOTLIGHT_MAX_WIDTH: u32 = 920;
const SPOTLIGHT_MIN_HEIGHT: u32 = 72;
const SPOTLIGHT_MAX_HEIGHT: u32 = 760;
const SPOTLIGHT_WORK_AREA_HEIGHT_RATIO: f64 = 0.72;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpotlightWorkArea {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpotlightComputedBounds {
    logical_width: u32,
    logical_height: u32,
    physical_pos: Option<(i32, i32)>,
}

fn spotlight_zoom(os_scale: f64, dpr: Option<f64>) -> f64 {
    match dpr {
        Some(d) if d.is_finite() && d > 0.0 && os_scale.is_finite() && os_scale > 0.0 => {
            (d / os_scale).clamp(1.0, 3.0)
        }
        _ => 1.0,
    }
}

fn spotlight_logical_height(css_height: u32, os_scale: f64, dpr: Option<f64>) -> u32 {
    let clamped = css_height.clamp(SPOTLIGHT_MIN_HEIGHT, SPOTLIGHT_MAX_HEIGHT);
    let zoom = spotlight_zoom(os_scale, dpr);
    ((f64::from(clamped) * zoom).ceil() as u32).clamp(SPOTLIGHT_MIN_HEIGHT, SPOTLIGHT_MAX_HEIGHT)
}

fn spotlight_logical_width(css_width: u32, os_scale: f64, dpr: Option<f64>) -> u32 {
    let clamped = css_width.clamp(SPOTLIGHT_MIN_WIDTH, SPOTLIGHT_MAX_WIDTH);
    let zoom = spotlight_zoom(os_scale, dpr);
    ((f64::from(clamped) * zoom).ceil() as u32).clamp(SPOTLIGHT_MIN_WIDTH, SPOTLIGHT_MAX_WIDTH)
}

fn compute_spotlight_bounds(
    css_width: Option<u32>,
    css_height: u32,
    os_scale: f64,
    dpr: Option<f64>,
    work_area: Option<SpotlightWorkArea>,
    current_pos: Option<(i32, i32)>,
    current_phys_size: Option<(u32, u32)>,
) -> SpotlightComputedBounds {
    let safe_scale = if os_scale.is_finite() && os_scale > 0.0 {
        os_scale
    } else {
        1.0
    };
    let current_logical_w = current_phys_size
        .map(|(pw, _)| {
            ((f64::from(pw) / safe_scale).round() as u32)
                .clamp(SPOTLIGHT_MIN_WIDTH, SPOTLIGHT_MAX_WIDTH)
        })
        .unwrap_or(SPOTLIGHT_DEFAULT_WIDTH);

    let mut logical_width = match css_width {
        Some(w) => spotlight_logical_width(w, safe_scale, dpr),
        None => current_logical_w,
    };
    let mut logical_height = spotlight_logical_height(css_height, safe_scale, dpr);

    if let Some(wa) = work_area {
        let wa_logical_w = (f64::from(wa.width) / safe_scale).floor() as u32;
        let wa_logical_h = (f64::from(wa.height) / safe_scale).floor() as u32;
        if wa_logical_w > 0 {
            let max_w = wa_logical_w
                .saturating_sub(24)
                .clamp(SPOTLIGHT_MIN_WIDTH, SPOTLIGHT_MAX_WIDTH);
            logical_width = logical_width
                .min(max_w)
                .min(wa_logical_w.max(SPOTLIGHT_MIN_WIDTH));
        }
        if wa_logical_h > 0 {
            let max_h = ((f64::from(wa_logical_h) * SPOTLIGHT_WORK_AREA_HEIGHT_RATIO).floor()
                as u32)
                .clamp(SPOTLIGHT_MIN_HEIGHT, SPOTLIGHT_MAX_HEIGHT);
            logical_height = logical_height.min(max_h);
        }
    }

    let new_phys_w = (f64::from(logical_width) * safe_scale).round() as u32;
    let new_phys_h = (f64::from(logical_height) * safe_scale).round() as u32;

    let width_changed = current_phys_size
        .map(|(old_w, _)| old_w.abs_diff(new_phys_w) > 1)
        .unwrap_or(css_width.is_some());

    let physical_pos = match (work_area, current_pos, current_phys_size) {
        (Some(wa), Some((old_x, old_y)), Some((old_w, _))) => {
            let desired_x = if width_changed {
                old_x + (old_w as i32 - new_phys_w as i32) / 2
            } else {
                old_x
            };
            let max_x = (wa.x + wa.width as i32 - new_phys_w as i32).max(wa.x);
            let max_y = (wa.y + wa.height as i32 - new_phys_h as i32).max(wa.y);
            let clamped_x = desired_x.clamp(wa.x, max_x);
            let clamped_y = old_y.clamp(wa.y, max_y);
            (clamped_x != old_x || clamped_y != old_y).then_some((clamped_x, clamped_y))
        }
        (Some(wa), None, _) if width_changed => {
            let centered_x = wa.x + (wa.width as i32 - new_phys_w as i32).max(0) / 2;
            let centered_y = wa.y + (wa.height as i32 - new_phys_h as i32).max(0) / 4;
            Some((centered_x, centered_y))
        }
        (None, Some((old_x, old_y)), Some((old_w, _))) if width_changed => {
            let desired_x = old_x + (old_w as i32 - new_phys_w as i32) / 2;
            (desired_x != old_x).then_some((desired_x, old_y))
        }
        _ => None,
    };

    SpotlightComputedBounds {
        logical_width,
        logical_height,
        physical_pos,
    }
}

#[tauri::command]
pub(super) fn spotlight_height(
    window: WebviewWindow,
    height: u32,
    dpr: Option<f64>,
    width: Option<u32>,
) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    let scale = window.scale_factor().unwrap_or(1.0);
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let work_area = monitor.map(|m| {
        let wa = m.work_area();
        SpotlightWorkArea {
            x: wa.position.x,
            y: wa.position.y,
            width: wa.size.width,
            height: wa.size.height,
        }
    });
    let current_pos = window.outer_position().ok().map(|p| (p.x, p.y));
    let current_size = window.inner_size().ok().map(|s| (s.width, s.height));
    let bounds = compute_spotlight_bounds(
        width,
        height,
        scale,
        dpr,
        work_area,
        current_pos,
        current_size,
    );
    window
        .set_size(tauri::LogicalSize::new(
            bounds.logical_width,
            bounds.logical_height,
        ))
        .map_err(failure)?;
    if let Some((x, y)) = bounds.physical_pos {
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(failure)?;
    }
    Ok(())
}

fn spotlight_needs_recenter(
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
    work_areas: &[SpotlightWorkArea],
) -> bool {
    let (Some((x, y)), Some((w, h))) = (pos, size) else {
        return true;
    };
    if w == 0 || h == 0 || work_areas.is_empty() {
        return true;
    }
    let min_overlap_x = w.min(60) as i64;
    let min_overlap_y = h.min(40) as i64;
    let left = i64::from(x);
    let top = i64::from(y);
    let right = left + i64::from(w);
    let bottom = top + i64::from(h);
    !work_areas.iter().any(|wa| {
        let wa_left = i64::from(wa.x);
        let wa_top = i64::from(wa.y);
        let wa_right = wa_left + i64::from(wa.width);
        let wa_bottom = wa_top + i64::from(wa.height);
        let overlap_x = right.min(wa_right) - left.max(wa_left);
        let overlap_y = bottom.min(wa_bottom) - top.max(wa_top);
        overlap_x >= min_overlap_x && overlap_y >= min_overlap_y
    })
}

#[tauri::command]
pub(super) fn drag_spotlight(window: WebviewWindow) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    window.start_dragging().map_err(failure)?;
    Ok(())
}

#[tauri::command]
pub(super) fn spotlight_set_pinned(window: WebviewWindow, pinned: bool) -> Result<bool> {
    require(&window, SPOTLIGHT)?;
    let app = window.app_handle();
    if let Some(host) = app.try_state::<HermesHost>() {
        Ok(host.set_spotlight_pinned(app, pinned))
    } else {
        Ok(pinned)
    }
}

#[tauri::command]
pub(super) fn spotlight_set_blur_suppressed(
    window: WebviewWindow,
    suppressed: bool,
) -> Result<bool> {
    require(&window, SPOTLIGHT)?;
    let app = window.app_handle();
    if let Some(host) = app.try_state::<HermesHost>() {
        Ok(host.set_spotlight_blur_suppressed(suppressed))
    } else {
        Ok(suppressed)
    }
}

#[tauri::command]
pub(super) fn hide_spotlight(window: WebviewWindow) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    if let Some(host) = window.app_handle().try_state::<HermesHost>() {
        host.set_spotlight_blur_suppressed(false);
    }
    window.hide().map_err(failure)?;
    if let Some(host) = window.app_handle().try_state::<HermesHost>() {
        host.on_window_focus_changed(window.app_handle(), SPOTLIGHT, false);
    }
    Ok(())
}

pub(super) fn toggle_spotlight(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = show_spotlight(&app, true) {
            eprintln!("spotlight: {e}");
        }
    });
}

fn show_spotlight(app: &AppHandle, toggle: bool) -> tauri::Result<()> {
    show_spotlight_with_focus(app, toggle, None, None)
}

fn show_spotlight_with_focus(
    app: &AppHandle,
    toggle: bool,
    session_id: Option<String>,
    request_id: Option<String>,
) -> tauri::Result<()> {
    if let Some(host) = app.try_state::<HermesHost>() {
        host.set_spotlight_blur_suppressed(false);
    }
    if let Some(w) = app.get_webview_window(SPOTLIGHT) {
        if toggle && w.is_visible()? {
            w.hide()?;
            if let Some(host) = app.try_state::<HermesHost>() {
                host.on_window_focus_changed(app, SPOTLIGHT, false);
            }
            return Ok(());
        }
        let pos = w.outer_position().ok().map(|p| (p.x, p.y));
        let size = w.outer_size().ok().map(|s| (s.width, s.height));
        let mut work_areas: Vec<SpotlightWorkArea> = w
            .available_monitors()
            .unwrap_or_default()
            .into_iter()
            .map(|m| {
                let wa = m.work_area();
                SpotlightWorkArea {
                    x: wa.position.x,
                    y: wa.position.y,
                    width: wa.size.width,
                    height: wa.size.height,
                }
            })
            .collect();
        if work_areas.is_empty() {
            if let Some(m) = w
                .current_monitor()
                .ok()
                .flatten()
                .or_else(|| w.primary_monitor().ok().flatten())
            {
                let wa = m.work_area();
                work_areas.push(SpotlightWorkArea {
                    x: wa.position.x,
                    y: wa.position.y,
                    width: wa.size.width,
                    height: wa.size.height,
                });
            }
        }
        if spotlight_needs_recenter(pos, size, &work_areas) {
            w.center()?;
        }
        w.show()?;
        w.set_focus()?;
        w.emit("spotlight-shown", ())?;
        if session_id.is_some() || request_id.is_some() {
            w.emit(
                "hermes-focus-session",
                FocusSessionPayload {
                    session_id,
                    request_id,
                },
            )?;
        }
    } else {
        let mut route = String::from("index.html?window=spotlight");
        if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
            route.push_str("&session=");
            route.push_str(&encode_query_component(sid));
        }
        if let Some(rid) = request_id.as_deref().filter(|s| !s.is_empty()) {
            route.push_str("&request=");
            route.push_str(&encode_query_component(rid));
        }
        WebviewWindowBuilder::new(app, SPOTLIGHT, WebviewUrl::App(route.into()))
            .title("快捷对话")
            .decorations(false)
            .shadow(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .inner_size(f64::from(SPOTLIGHT_DEFAULT_WIDTH), 160.)
            .resizable(false)
            .center()
            .focused(true)
            .build()?;
    }
    if let Some(host) = app.try_state::<HermesHost>() {
        host.on_window_focus_changed(app, SPOTLIGHT, true);
    } else {
        let _ = app.emit_to(STAGE, "hermes-bubble", &StageHermesBubble::Clear);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        compute_spotlight_bounds, spotlight_logical_height, spotlight_logical_width,
        spotlight_needs_recenter, SpotlightWorkArea,
    };

    #[test]
    fn spotlight_height_scales_for_webview2_text_zoom() {
        assert_eq!(spotlight_logical_height(122, 1.5, Some(1.875)), 153);
        assert_eq!(spotlight_logical_height(122, 1.5, Some(1.5)), 122);
        assert_eq!(spotlight_logical_height(122, 1.0, Some(1.5)), 183);
    }

    #[test]
    fn spotlight_height_handles_invalid_dpr_and_bounds() {
        assert_eq!(spotlight_logical_height(122, 1.5, None), 122);
        assert_eq!(spotlight_logical_height(122, 1.5, Some(f64::NAN)), 122);
        assert_eq!(spotlight_logical_height(122, 1.5, Some(0.0)), 122);
        assert_eq!(spotlight_logical_height(10, 1.0, Some(1.0)), 72);
        assert_eq!(spotlight_logical_height(999, 1.0, Some(3.0)), 760);
    }

    #[test]
    fn spotlight_width_clamps_and_recenters_horizontally() {
        assert_eq!(spotlight_logical_width(300, 1.0, Some(1.0)), 560);
        assert_eq!(spotlight_logical_width(640, 1.0, Some(1.0)), 640);
        assert_eq!(spotlight_logical_width(860, 1.0, Some(1.0)), 860);
        assert_eq!(spotlight_logical_width(1400, 1.0, Some(1.0)), 920);

        let wa = SpotlightWorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        // Expanding from 640px centered at x=640 -> 860px should recenter to x=530!
        let expanded = compute_spotlight_bounds(
            Some(860),
            420,
            1.0,
            Some(1.0),
            Some(wa),
            Some((640, 180)),
            Some((640, 200)),
        );
        assert_eq!(expanded.logical_width, 860);
        assert_eq!(expanded.logical_height, 420);
        assert_eq!(expanded.physical_pos, Some((530, 180)));

        // Height-only update preserves expanded 860px width without snapping back to 640px.
        let height_only = compute_spotlight_bounds(
            None,
            500,
            1.0,
            Some(1.0),
            Some(wa),
            Some((530, 180)),
            Some((860, 420)),
        );
        assert_eq!(height_only.logical_width, 860);
        assert_eq!(height_only.logical_height, 500);
        assert_eq!(height_only.physical_pos, None);
    }

    #[test]
    fn spotlight_height_caps_at_72_percent_of_monitor_work_area() {
        let small_wa = SpotlightWorkArea {
            x: 0,
            y: 0,
            width: 1280,
            height: 700,
        };
        // 72% of 700 = 504 (< 760 cap)
        let bounds = compute_spotlight_bounds(
            Some(640),
            760,
            1.0,
            Some(1.0),
            Some(small_wa),
            Some((320, 100)),
            Some((640, 200)),
        );
        assert_eq!(bounds.logical_height, 504);

        // High-DPI monitor (150% scale, physical 1620px -> logical 1080px, 72% = 777 -> capped at 760)
        let hidpi_wa = SpotlightWorkArea {
            x: 0,
            y: 0,
            width: 2880,
            height: 1620,
        };
        let hidpi = compute_spotlight_bounds(
            Some(860),
            760,
            1.5,
            Some(1.5),
            Some(hidpi_wa),
            Some((600, 150)),
            Some((960, 300)),
        );
        assert_eq!(hidpi.logical_width, 860);
        assert_eq!(hidpi.logical_height, 760);
    }

    #[test]
    fn spotlight_preserves_dragged_position_on_visible_monitor_and_recenters_if_offscreen() {
        let primary = SpotlightWorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let secondary = SpotlightWorkArea {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1040,
        };
        // Visible on primary monitor: keep dragged position.
        assert!(!spotlight_needs_recenter(
            Some((120, 80)),
            Some((640, 220)),
            &[primary]
        ));
        // Visible on secondary monitor: keep dragged position.
        assert!(!spotlight_needs_recenter(
            Some((2100, 140)),
            Some((640, 220)),
            &[primary, secondary]
        ));
        // Secondary monitor disconnected -> stranded off-screen: recenter.
        assert!(spotlight_needs_recenter(
            Some((2100, 140)),
            Some((640, 220)),
            &[primary]
        ));
        // Missing position/size or empty monitors: recenter.
        assert!(spotlight_needs_recenter(None, Some((640, 220)), &[primary]));
        assert!(spotlight_needs_recenter(Some((120, 80)), None, &[primary]));
        assert!(spotlight_needs_recenter(
            Some((120, 80)),
            Some((640, 220)),
            &[]
        ));
    }
}
