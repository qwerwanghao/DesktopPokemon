//! [V1-Must] Native window authority and binary IPC boundary.
use super::*;
use pet_agent::workspace::{Admin, Approval, Maintenance, Reply, Workspace};
use serde_json::Value;

pub(super) const SPOTLIGHT: &str = "spotlight";
fn chat(window: &WebviewWindow) -> Result<()> {
    if window.label() != SPOTLIGHT {
        require(window, "main")?;
    }
    Ok(())
}
#[tauri::command]
pub(super) async fn workspace_admin(window: WebviewWindow, command: Admin) -> Result<Value> {
    require(&window, "main")?;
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
pub(super) async fn submit_prompt(
    window: WebviewWindow,
    input: String,
    key: String,
) -> Result<Reply> {
    chat(&window)?;
    window
        .state::<Workspace>()
        .submit_prompt(input, key)
        .await
        .map_err(failure)
}
#[tauri::command]
pub(super) async fn resolve_approval(
    window: WebviewWindow,
    run_id: String,
    action: Approval,
) -> Result<Reply> {
    chat(&window)?;
    window
        .state::<Workspace>()
        .resolve_approval(run_id, action)
        .await
        .map_err(failure)
}
#[tauri::command]
pub(super) fn cancel_run(window: WebviewWindow) -> Result<()> {
    chat(&window)?;
    window.state::<Workspace>().cancel_run();
    Ok(())
}
#[tauri::command]
pub(super) fn voice_status(window: WebviewWindow) -> Result<Value> {
    chat(&window)?;
    window.state::<Workspace>().voice_status().map_err(failure)
}
#[tauri::command]
pub(super) async fn transcribe_ptt_pcm(
    window: WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> Result<String> {
    chat(&window)?;
    let tauri::ipc::InvokeBody::Raw(pcm) = request.body() else {
        return Err(failure("需要二进制 PCM"));
    };
    window
        .state::<Workspace>()
        .transcribe_ptt_pcm(pcm)
        .await
        .map_err(failure)
}
#[tauri::command]
pub(super) async fn tts_speak(window: WebviewWindow, text: String) -> Result<()> {
    chat(&window)?;
    window
        .state::<Workspace>()
        .tts_speak(text)
        .await
        .map_err(failure)
}
#[tauri::command]
pub(super) fn tts_stop(window: WebviewWindow) -> Result<()> {
    if window.label() != STAGE {
        chat(&window)?;
    }
    window.state::<Workspace>().tts_stop();
    Ok(())
}
#[tauri::command]
pub(super) async fn open_spotlight(window: WebviewWindow) -> Result<()> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    show_spotlight(window.app_handle(), false).map_err(failure)
}
#[tauri::command]
pub(super) fn spotlight_height(window: WebviewWindow, height: u32) -> Result<()> {
    require(&window, SPOTLIGHT)?;
    window
        .set_size(tauri::LogicalSize::new(600, height.clamp(72, 540)))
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
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .inner_size(600., 72.)
        .resizable(false)
        .center()
        .focused(true)
        .build()?;
    }
    Ok(())
}
