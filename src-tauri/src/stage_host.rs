//! [V1-Must] Stage-only IPC. The host owns windows, never accepts desktop coordinates.
use super::*;
use pet_agent::workspace::{StagePatch, StageSettings, Workspace};
use pet_platform::{stage_monitor, StageBounds};
use serde_json::{json, Value};

// Limit diagnostics to known categories. Raw errors and coordinates never enter the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StageIssue {
    Pointer,
    Cursor,
    Position,
    Preferences,
    Reminder,
    Interaction,
    Chat,
    Context,
    Graphics,
}

#[tauri::command]
pub(super) fn stage_preferences(window: WebviewWindow) -> Result<StageSettings> {
    require(&window, STAGE)?;
    Ok(window.state::<Workspace>().stage_settings())
}

#[tauri::command]
pub(super) async fn zoom_pet(window: WebviewWindow, scale_percent: u16) -> Result<Value> {
    require(&window, STAGE)?;
    request(
        window.app_handle(),
        Control::Stage(StagePatch {
            scale_percent: Some(scale_percent),
            ..Default::default()
        }),
    )
    .await
}

pub(super) async fn set_stage(app: &AppHandle, patch: StagePatch) -> Result<Value> {
    let ws = app.state::<Workspace>();
    let previous = ws.stage_settings();
    let next = ws.save_stage(patch).map_err(failure)?;
    // Signal both surfaces, including edits made from the tray or Ctrl+wheel.
    tray::update_click_through(app, next.click_through);
    let _ = app.emit_to("main", "stage-settings", next);
    if let Some(window) = app.get_webview_window(STAGE) {
        if next.click_through {
            window.set_ignore_cursor_events(true).map_err(failure)?;
        }
        app.emit_to(STAGE, "stage-settings", next)
            .map_err(failure)?;
        if previous.scale_percent != next.scale_percent {
            restore_stage(&window).await?;
        }
    }
    Ok(json!(next))
}

pub(super) fn fit_stage(window: &WebviewWindow, monitors: &[MonitorRect]) -> Result<()> {
    let ws = window.state::<Workspace>();
    let saved = ws.stage_anchor();
    let monitor = target_monitor(monitors, saved.as_ref().map_or("", |a| &a.monitor_id))?;
    let b = monitor.restore_stage(ws.stage_settings().scale_percent, saved.as_ref());
    set_bounds(window, b.x, b.y, b.size, b.size)
}

pub(super) async fn restore_stage(window: &WebviewWindow) -> Result<()> {
    let monitors = window.state::<Spike>().platform.list_monitors().await?;
    fit_stage(window, &monitors)
}

pub(super) async fn snap_stage(app: &AppHandle, monitor_id: &str) -> Result<()> {
    let ws = app.state::<Workspace>();
    let monitors = app.state::<Spike>().platform.list_monitors().await?;
    let monitor = target_monitor(&monitors, monitor_id)?;
    let settings = ws.stage_settings();
    let b = monitor.restore_stage(settings.scale_percent, None);
    let anchor = (!monitor_id.is_empty())
        .then(|| monitor.stage_anchor(settings.scale_percent, b.x, b.y, true));
    ws.remember_stage(anchor).map_err(failure)?;
    if let Some(window) = app.get_webview_window(STAGE) {
        fit_stage(&window, &monitors)?;
    }
    Ok(())
}

fn bounds(window: &WebviewWindow) -> Result<StageBounds> {
    let p = window.outer_position().map_err(failure)?;
    let size = window.outer_size().map_err(failure)?;
    Ok(StageBounds {
        x: p.x,
        y: p.y,
        size: size.width,
    })
}

pub(super) async fn finish_drag(app: &AppHandle) -> Result<()> {
    let Some(window) = app.get_webview_window(STAGE) else {
        return Ok(());
    };
    let ws = app.state::<Workspace>();
    let settings = ws.stage_settings();
    let monitors = app.state::<Spike>().platform.list_monitors().await?;
    if !settings.lock_position && !settings.click_through {
        let b = bounds(&window)?;
        let m = stage_monitor(&monitors, &b)?;
        let anchor = m.stage_anchor(settings.scale_percent, b.x, b.y, settings.snap_to_edges);
        ws.remember_stage(Some(anchor)).map_err(failure)?;
    }
    fit_stage(&window, &monitors)
}

// Some X11 window managers only send the final configure event on release.
// Two equal samples while the button is held are not a completed drag.
#[cfg(target_os = "linux")]
async fn drag_button_down(window: &WebviewWindow) -> Result<bool> {
    use gtk::{gdk::ModifierType, prelude::*};
    let (tx, rx) = tokio::sync::oneshot::channel();
    let stage = window.clone();
    window
        .run_on_main_thread(move || {
            let held = stage
                .gtk_window()
                .ok()
                .and_then(|w| w.window())
                .and_then(|w| {
                    let pointer = w.display().default_seat()?.pointer()?;
                    Some(
                        w.device_position(&pointer)
                            .3
                            .contains(ModifierType::BUTTON1_MASK),
                    )
                });
            let _ = tx.send(held);
        })
        .map_err(failure)?;
    rx.await
        .map_err(failure)?
        .ok_or_else(|| failure("无法读取拖动状态"))
}

// start_dragging posts a native message. Its return is not a drop event.
// Wait for the native loop to end before snapping or persisting a location.
#[tauri::command]
pub(super) async fn drag_pet(window: WebviewWindow) -> Result<()> {
    require(&window, STAGE)?;
    let settings = window.state::<Workspace>().stage_settings();
    if settings.lock_position || settings.click_through {
        return Err(PlatformError::Unsupported("已关闭桌宠拖动"));
    }
    let state = window.state::<Spike>();
    let _guard = tokio::time::timeout(Duration::from_millis(50), state.stage_move.lock())
        .await
        .map_err(|_| PlatformError::Unsupported("桌宠位置正在调整"))?;
    window.start_dragging().map_err(failure)?;
    let mut last = None;
    let started = std::time::Instant::now();
    loop {
        if started.elapsed() > Duration::from_secs(120) {
            return Err(failure("拖动超时，请重试"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        if state.stage_hidden.load(Ordering::SeqCst) {
            return Ok(());
        }
        #[cfg(windows)]
        if pet_platform::stage_is_moving(window.hwnd().map_err(failure)?.0 as isize)? {
            last = None;
            continue;
        }
        #[cfg(target_os = "linux")]
        if drag_button_down(&window).await? {
            last = None;
            continue;
        }
        let current = bounds(&window)?;
        if last.replace(current) == Some(current) {
            break;
        }
    }
    finish_drag(window.app_handle()).await
}
