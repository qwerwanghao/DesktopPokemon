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
    window
        .state::<Workspace>()
        .admin(command)
        .await
        .map_err(failure)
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
    if window.label() != SPOTLIGHT {
        require(&window, "main")?;
    }
    Ok(window.state::<Workspace>().hermes_settings())
}

#[tauri::command]
pub(super) fn hermes_settings_save(
    window: WebviewWindow,
    settings: HermesSettings,
) -> Result<HermesSettings> {
    require(&window, "main")?;
    window
        .state::<Workspace>()
        .save_hermes_settings(settings)
        .map_err(failure)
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
pub(super) async fn open_spotlight(window: WebviewWindow) -> Result<()> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    show_spotlight(window.app_handle(), false).map_err(failure)
}

fn spotlight_logical_height(css_height: u32, os_scale: f64, dpr: Option<f64>) -> u32 {
    let clamped = css_height.clamp(72, 540);
    let zoom = match dpr {
        Some(d) if d.is_finite() && d > 0.0 && os_scale.is_finite() && os_scale > 0.0 => {
            (d / os_scale).clamp(1.0, 3.0)
        }
        _ => 1.0,
    };
    ((f64::from(clamped) * zoom).ceil() as u32).clamp(72, 720)
}

#[tauri::command]
pub(super) fn spotlight_height(window: WebviewWindow, height: u32, dpr: Option<f64>) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    let scale = window.scale_factor().unwrap_or(1.0);
    let logical_height = spotlight_logical_height(height, scale, dpr);
    window
        .set_size(tauri::LogicalSize::new(600, logical_height))
        .map_err(failure)
}

#[tauri::command]
pub(super) fn hide_spotlight(window: WebviewWindow) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    window.hide().map_err(failure)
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
    if let Some(w) = app.get_webview_window(SPOTLIGHT) {
        if toggle && w.is_visible()? {
            return w.hide();
        }
        w.center()?;
        w.show()?;
        w.set_focus()?;
        w.emit("spotlight-shown", ())?;
    } else {
        WebviewWindowBuilder::new(
            app,
            SPOTLIGHT,
            WebviewUrl::App("index.html?window=spotlight".into()),
        )
        .title("快捷对话")
        .decorations(false)
        .shadow(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .inner_size(600., 160.)
        .resizable(false)
        .center()
        .focused(true)
        .build()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::spotlight_logical_height;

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
        assert_eq!(spotlight_logical_height(999, 1.0, Some(3.0)), 720);
    }
}
