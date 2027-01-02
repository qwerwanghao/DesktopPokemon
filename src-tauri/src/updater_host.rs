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
    let current = window.package_info().version.to_string();
    if !window
        .state::<Workspace>()
        .pending_update()
        .is_some_and(|m| m.to_version == current && m.failed_starts == 1)
    {
        return Ok(false);
    }
    let cleared = pet_agent::release::confirm_startup_healthy(&pet_platform::app_data_dir(), false)
        .map_err(failure)?;
    if cleared {
        window.state::<Workspace>().set_pending_update(None);
    }
    Ok(cleared)
}

/// Checks and installs share a gate. The periodic task never queues behind
/// interactive work and cannot download or install a package.
#[derive(Default)]
struct UpdateGate(tokio::sync::Mutex<()>);

pub(super) fn start_updates(app: &AppHandle) {
    app.manage(UpdateGate::default());
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        loop {
            let gate = handle.state::<UpdateGate>();
            if let Ok(_guard) = gate.0.try_lock() {
                if let Err(error) = check(&handle, true).await {
                    let _ = pet_agent::release::append_redacted_log(
                        &pet_platform::app_data_dir(),
                        now(),
                        "WARN",
                        &format!("更新检查失败 · {error}"),
                    );
                }
            }
            // Only inspect local state until the next check is due.
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

fn update_failure(error: tauri_plugin_updater::Error) -> PlatformError {
    use tauri_plugin_updater::Error::*;
    match error {
        SignedVersionMismatch { .. }
        | MissingSignedVersion
        | Minisign(_)
        | Base64(_)
        | SignatureUtf8(_) => failure("更新签名或版本不匹配，已停止安装"),
        Network(_) | Reqwest(_) => failure("连接更新服务失败，请检查网络后重试"),
        Io(_) => failure("无法准备或启动安装程序，请检查磁盘空间和文件权限后重试"),
        InsecureTransportProtocol => failure("更新地址不安全，已停止更新"),
        TargetNotFound(_) | TargetsNotFound(_) | UnsupportedArch | UnsupportedOs => {
            failure("当前系统没有可用的安装包")
        }
        _ => failure("无法读取更新信息或安装包，请稍后重试"),
    }
}

async fn fetch_update(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(update_failure)?;
    let update = updater.check().await.map_err(update_failure)?;
    if let Some(info) = &update {
        pet_agent::release::validate_update_endpoints(&[info.download_url.as_str()])
            .map_err(|_| failure("更新地址不安全，已停止更新"))?;
    }
    Ok(update)
}

async fn check(app: &AppHandle, automatic: bool) -> Result<Option<UpdateCheckResult>> {
    let workspace = app.state::<Workspace>();
    if !workspace
        .begin_update_check(automatic, now())
        .map_err(failure)?
    {
        return Ok(None);
    }
    let _ = app.emit_to("main", "update-checking", true);
    let result = fetch_update(app).await.and_then(|update| {
        let info = UpdateCheckResult {
            current_version: app.package_info().version.to_string(),
            available: update.is_some(),
            target_version: update.as_ref().map(|u| u.version.clone()),
            notes: update
                .as_ref()
                .and_then(|u| u.body.as_ref())
                .map(|s| s.chars().take(4096).collect()),
            pub_date: update.and_then(|u| u.date).map(|d| d.to_string()),
        };
        workspace
            .finish_update_check(info.target_version.as_deref(), info.notes.as_deref())
            .map_err(failure)?;
        Ok(info)
    });
    let _ = app.emit_to("main", "update-checking", false);
    result.map(Some)
}

#[tauri::command]
pub(super) async fn check_for_update(window: WebviewWindow) -> Result<UpdateCheckResult> {
    require(&window, "main")?;
    let gate = window.state::<UpdateGate>();
    let _guard = gate
        .0
        .try_lock()
        .map_err(|_| failure("正在检查或安装更新，请稍候"))?;
    check(window.app_handle(), false)
        .await?
        .ok_or_else(|| failure("未能启动更新检查"))
}

#[tauri::command]
pub(super) async fn install_update(
    window: WebviewWindow,
    target_version: String,
) -> Result<String> {
    require(&window, "main")?;
    let gate = window.state::<UpdateGate>();
    let _guard = gate
        .0
        .try_lock()
        .map_err(|_| failure("正在检查或安装更新，请稍候"))?;
    window
        .state::<Workspace>()
        .authorize_install(&target_version)
        .map_err(failure)?;
    let app = window.app_handle().clone();
    let current_version = app.package_info().version.to_string();
    let Some(mut update) = fetch_update(&app).await? else {
        return Err(failure("当前已是最新版本"));
    };
    if update.version != target_version {
        return Err(failure("可用版本已变化，请重新检查更新后再确认安装"));
    }
    let progress = |step: &str, received: u64, total: Option<u64>| {
        let _ = app.emit_to(
            "main",
            "update-progress",
            json!({
                "step":step, "received":received, "total":total, "version":target_version
            }),
        );
    };
    let mut received = 0u64;
    let mut last = std::time::Instant::now();
    progress("download", 0, None);
    update.timeout = Some(Duration::from_secs(180));
    // Tauri calls the completion callback before verifying the signed version.
    let bytes = update
        .download(
            |chunk, total| {
                received = received.saturating_add(chunk as u64);
                if last.elapsed() >= Duration::from_millis(120) || total == Some(received) {
                    progress("download", received, total);
                    last = std::time::Instant::now();
                }
            },
            || progress("verify", 0, None),
        )
        .await
        .map_err(update_failure)?;
    progress("backup", 0, None);
    request(
        &app,
        Control::PrepareUpdate {
            from_version: current_version,
            to_version: target_version.clone(),
        },
    )
    .await?;
    progress("install", 0, None);
    if let Err(error) = update.install(&bytes) {
        window
            .state::<Workspace>()
            .installer_failed(&target_version)
            .map_err(failure)?;
        return Err(update_failure(error));
    }
    Ok(target_version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn updater_errors_are_actionable_and_do_not_echo_external_input() {
        let signature =
            update_failure(tauri_plugin_updater::Error::SignatureUtf8("private".into()));
        assert_eq!(signature, failure("更新签名或版本不匹配，已停止安装"));
        let network = update_failure(tauri_plugin_updater::Error::Network("private".into()));
        assert_eq!(network, failure("连接更新服务失败，请检查网络后重试"));
    }

    #[test]
    fn nsis_postinstall_migrates_legacy_shortcuts_without_wiping_legacy_data() {
        let hooks = include_str!("../installer/nsis-hooks.nsh");
        assert!(hooks.contains("!macro NSIS_HOOK_POSTINSTALL"));
        assert!(hooks.contains("DesktopPokemonPet.lnk"));
        assert!(hooks.contains("${PRODUCTNAME}.lnk"));
        assert!(hooks.contains("DesktopPokemonPet.exe"));
        assert!(hooks.contains("${WINDOWSUNINSTKEY}\\DesktopPokemonPet"));
        assert!(hooks.contains("SetLnkAppUserModelId"));
        assert!(!hooks.contains("RMDir /r \"$LOCALAPPDATA\\DesktopPokemonPet\""));
        assert!(!hooks.contains("RMDir /r \"$R0\""));
    }
}
