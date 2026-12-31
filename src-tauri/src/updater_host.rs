//! [V1-Must] Thin host commands for redacted diagnostic ZIP export, startup health confirmation, and Ed25519 updater.
use super::*;
use pet_agent::workspace::Workspace;
use serde::Serialize;
use serde_json::{json, Value};
use tauri_plugin_updater::UpdaterExt;

#[derive(Serialize)]
pub(super) struct UpdateCheckResult {
    current_version: String,
    available: bool,
    target_version: Option<String>,
    notes: Option<String>,
    pub_date: Option<String>,
}

fn telemetry_summary(state: &Spike) -> Option<Value> {
    let slot = state.telemetry.lock().ok()?;
    let sample = slot.as_ref()?;
    Some(json!({
        "fps": sample.fps,
        "draw_calls": sample.draw_calls,
        "ignore_cursor_events": sample.ignore_cursor_events,
        "webgl_context_losses": sample.webgl_context_losses,
        "has_error": sample.error.is_some(),
    }))
}

#[tauri::command]
pub(super) async fn export_diagnostic_zip(
    window: WebviewWindow,
    state: State<'_, Spike>,
) -> Result<tauri::ipc::Response> {
    require(&window, "main")?;
    let perf = telemetry_summary(&state);
    let webview2 = pet_platform::webview2_runtime_version();
    let app = window.app_handle().clone();
    tokio::task::spawn_blocking(move || {
        let (filename, zip_bytes) = app
            .state::<Workspace>()
            .export_diagnostic_zip(perf, webview2.as_deref())
            .map_err(failure)?;
        let name_bytes = filename.as_bytes();
        let mut payload = Vec::with_capacity(4 + name_bytes.len() + zip_bytes.len());
        payload.extend((name_bytes.len() as u32).to_le_bytes());
        payload.extend(name_bytes);
        payload.extend(zip_bytes);
        Ok(tauri::ipc::Response::new(payload))
    })
    .await
    .map_err(failure)?
}

#[tauri::command]
pub(super) fn confirm_startup_healthy(window: WebviewWindow) -> Result<bool> {
    require(&window, "main")?;
    let cleared = pet_agent::release::confirm_startup_healthy(&pet_platform::app_data_dir(), false)
        .map_err(failure)?;
    if cleared {
        window.state::<Workspace>().set_pending_update(None);
    }
    Ok(cleared)
}

#[tauri::command]
pub(super) async fn check_for_update(window: WebviewWindow) -> Result<UpdateCheckResult> {
    require(&window, "main")?;
    let app = window.app_handle();
    let current_version = app.package_info().version.to_string();
    let updater = app.updater().map_err(failure)?;
    match updater.check().await.map_err(failure)? {
        Some(update) => Ok(UpdateCheckResult {
            current_version,
            available: true,
            target_version: Some(update.version),
            notes: update.body,
            pub_date: update.date.map(|d| d.to_string()),
        }),
        None => Ok(UpdateCheckResult {
            current_version,
            available: false,
            target_version: None,
            notes: None,
            pub_date: None,
        }),
    }
}

#[tauri::command]
pub(super) async fn install_update(window: WebviewWindow) -> Result<String> {
    require(&window, "main")?;
    let app = window.app_handle().clone();
    let current_version = app.package_info().version.to_string();
    let updater = app.updater().map_err(failure)?;
    let Some(update) = updater.check().await.map_err(failure)? else {
        return Err(failure("当前已是最新版本"));
    };
    let target_version = update.version.clone();
    // Download and verify Ed25519 signature BEFORE creating snapshot or touching local state.
    let bytes = update.download(|_, _| {}, || {}).await.map_err(failure)?;
    request(
        &app,
        Control::PrepareUpdate {
            from_version: current_version,
            to_version: target_version.clone(),
        },
    )
    .await?;
    update.install(&bytes).map_err(failure)?;
    Ok(target_version)
}
