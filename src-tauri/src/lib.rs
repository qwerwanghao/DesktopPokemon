mod stage_host;
use stage_host::*;
mod workspace_host;
use workspace_host::*;
mod director_host;
mod hermes_host;
mod tray;
mod updater_host;
use director_host::*;
use hermes_host::*;
use pet_core::{AppConfig, AppInfo};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Emitter};
use updater_host::*;

use pet_platform::{
    target_monitor, DpapiSmokeResult, MonitorRect, PlatformAdapter, PlatformError, PresenceSignals,
};
use serde::{Deserialize, Serialize};
use std::{sync::Mutex, time::Duration};
use tauri::{
    Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

#[tauri::command]
fn app_info(app: tauri::AppHandle) -> AppInfo {
    let package = app.package_info();
    let config = AppConfig::default();
    AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
        config_version: config.config_version,
        allow_paid_fallback: false,
        crates: pet_agent::DOMAIN_DEPENDENCIES
            .iter()
            .copied()
            .chain([pet_agent::CRATE_NAME])
            .map(String::from)
            .collect(),
    }
}

const STAGE: &str = "pet-stage";
const OVERLAY: &str = "vfx-overlay";
type Result<T> = std::result::Result<T, PlatformError>;

#[derive(Clone, Serialize, Deserialize)]
struct Telemetry {
    fps: f64,
    draw_calls: u32,
    hit_test_state: String,
    ignore_cursor_events: bool,
    webgl_context_losses: u32,
    error: Option<StageIssue>,
}

struct Spike {
    platform: Arc<dyn PlatformAdapter>,
    stage_hidden: AtomicBool,
    stage_move: tokio::sync::Mutex<()>,
    telemetry: Mutex<Option<Telemetry>>,
    overlay_generation: std::sync::atomic::AtomicU64,
    #[cfg(windows)]
    probe: Mutex<Option<pet_platform::JobProbe>>,
}

fn failure(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::OsFailure(e.to_string())
}

fn require(window: &WebviewWindow, label: &str) -> Result<()> {
    if window.label() != label {
        return Err(PlatformError::Unsupported("wrong calling window"));
    }
    Ok(())
}

fn pack_caller(window: &WebviewWindow) -> Result<(Arc<pet_memory::MemoryDb>, String)> {
    if window.label() != STAGE {
        require(window, "main")?;
    }
    Ok((
        window.state::<Arc<pet_memory::MemoryDb>>().inner().clone(),
        window.package_info().version.to_string(),
    ))
}
#[tauri::command]
async fn pet_packs_list(window: WebviewWindow) -> Result<pet_agent::packs::Inventory> {
    let (db, app) = pack_caller(&window)?;
    tokio::task::spawn_blocking(move || pet_agent::packs::list(&db, &app))
        .await
        .map_err(failure)?
        .map_err(failure)
}
#[tauri::command]
async fn pet_pack_load_glb(window: WebviewWindow, pack_id: String) -> Result<tauri::ipc::Response> {
    let (db, app) = pack_caller(&window)?;
    tokio::task::spawn_blocking(move || {
        let (manifest, bytes) = pet_agent::packs::load(&db, &app, &pack_id).map_err(failure)?;
        // Raw IPC avoids converting up to 25 MiB into a JSON array of numbers.
        let json = serde_json::to_vec(&manifest).map_err(failure)?;
        let mut payload = Vec::with_capacity(4 + json.len() + bytes.len());
        payload.extend((json.len() as u32).to_le_bytes());
        payload.extend(json);
        payload.extend(bytes);
        Ok(tauri::ipc::Response::new(payload))
    })
    .await
    .map_err(failure)?
}

#[tauri::command]
fn platform_kind(state: State<'_, Spike>) -> &'static str {
    state.platform.platform_kind()
}

#[tauri::command]
async fn spike_sample_presence(
    window: WebviewWindow,
    state: State<'_, Spike>,
) -> Result<PresenceSignals> {
    require(&window, "main")?;
    state.platform.sample_presence().await
}

#[tauri::command]
async fn spike_list_monitors(
    window: WebviewWindow,
    state: State<'_, Spike>,
) -> Result<Vec<MonitorRect>> {
    require(&window, "main")?;
    state.platform.list_monitors().await
}

#[tauri::command]
async fn spike_test_dpapi(
    window: WebviewWindow,
    state: State<'_, Spike>,
) -> Result<DpapiSmokeResult> {
    require(&window, "main")?;
    state.platform.dpapi_smoke_probe().await
}

// Use the exact preflight of minimize_foreground_window, never mutate an
// unrelated foreground window if the operator misses the switch deadline.
#[tauri::command]
async fn spike_test_uipi(window: WebviewWindow, state: State<'_, Spike>) -> Result<&'static str> {
    require(&window, "main")?;
    if state.platform.platform_kind() != "win32" {
        return Err(PlatformError::Unsupported("UIPI"));
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    state.platform.check_foreground_privilege().await?;
    Ok("ForegroundNotProtected")
}

#[tauri::command]
async fn spike_spawn_job_probe(window: WebviewWindow, state: State<'_, Spike>) -> Result<u32> {
    require(&window, "main")?;
    #[cfg(windows)]
    {
        let mut slot = state.probe.lock().map_err(failure)?;
        if slot.is_some() {
            return Err(failure("probe already active"));
        }
        let probe = pet_platform::JobProbe::launch()?;
        let pid = probe.pid();
        *slot = Some(probe);
        Ok(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err(PlatformError::Unsupported("Job Object"))
    }
}

#[tauri::command]
async fn spike_kill_job_probe(window: WebviewWindow, state: State<'_, Spike>) -> Result<u32> {
    require(&window, "main")?;
    #[cfg(windows)]
    {
        let probe = state
            .probe
            .lock()
            .map_err(failure)?
            .take()
            .ok_or_else(|| failure("no probe"))?;
        let pid = probe.pid();
        probe.stop()?;
        Ok(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err(PlatformError::Unsupported("Job Object"))
    }
}

#[derive(Serialize)]
struct Status {
    stage: bool,
    hidden: bool,
    overlay: bool,
    telemetry: Option<Telemetry>,
}

#[tauri::command]
fn spike_status(window: WebviewWindow, state: State<'_, Spike>) -> Result<Status> {
    require(&window, "main")?;
    let stage_window = window.get_webview_window(STAGE);
    let stage = stage_window.is_some();
    let hidden = match stage_window {
        Some(stage) => !stage.is_visible().map_err(failure)?,
        None => false,
    };
    let overlay = window.get_webview_window(OVERLAY).is_some();
    let telemetry = if stage {
        state.telemetry.lock().map_err(failure)?.clone()
    } else {
        None
    };
    Ok(Status {
        stage,
        hidden,
        overlay,
        telemetry,
    })
}

#[tauri::command]
async fn spike_telemetry(
    window: WebviewWindow,
    state: State<'_, Spike>,
    mut sample: Telemetry,
) -> Result<()> {
    require(&window, STAGE)?;
    let mut slot = state.telemetry.lock().map_err(failure)?;
    if state.stage_hidden.load(Ordering::SeqCst) {
        sample.fps = 0.;
    }
    let warning = sample
        .error
        .filter(|e| slot.as_ref().and_then(|s| s.error) != Some(*e));
    *slot = Some(sample);
    drop(slot);
    if let Some(category) = warning {
        let _ = pet_agent::release::append_redacted_log(
            &pet_platform::app_data_dir(),
            now(),
            "WARN",
            &format!("stage: {category:?}"),
        );
    }
    Ok(())
}

#[tauri::command]
fn set_pet_ignore_cursor_events(window: WebviewWindow, ignore: bool) -> Result<bool> {
    require(&window, STAGE)?;
    let actual = ignore
        || window
            .state::<pet_agent::workspace::Workspace>()
            .stage_settings()
            .click_through;
    window.set_ignore_cursor_events(actual).map_err(failure)?;
    Ok(actual)
}

fn cursor_sample(
    position: tauri::Result<PhysicalPosition<f64>>,
) -> Result<Option<PhysicalPosition<f64>>> {
    match position {
        Ok(p) => Ok(Some(p)),
        // A desktop switch can temporarily make GetCursorPos unavailable.
        // No hit lets the stage pass clicks through until the next valid poll.
        Err(tauri::Error::Runtime(tauri_runtime::Error::FailedToGetCursorPosition)) => Ok(None),
        Err(e) => Err(failure(e)),
    }
}

// DOM pointermove stops once click-through is enabled. Return only normalized
// coordinates relative to our canvas. Never persist cursor samples.
#[tauri::command]
fn pet_pointer(window: WebviewWindow) -> Result<Option<[f64; 2]>> {
    require(&window, STAGE)?;
    if window.state::<Spike>().stage_hidden.load(Ordering::SeqCst)
        || window
            .state::<pet_agent::workspace::Workspace>()
            .stage_settings()
            .click_through
    {
        return Ok(None);
    }
    let Some(p) = cursor_sample(window.cursor_position())? else {
        return Ok(None);
    };
    let origin = window.inner_position().map_err(failure)?;
    let size = window.inner_size().map_err(failure)?;
    let x = (p.x - f64::from(origin.x)) / f64::from(size.width);
    let y = (p.y - f64::from(origin.y)) / f64::from(size.height);
    Ok(((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some([x, y]))
}

fn set_bounds(window: &WebviewWindow, x: i32, y: i32, w: u32, h: u32) -> Result<()> {
    let position = window.outer_position().map_err(failure)?;
    let size = window.inner_size().map_err(failure)?;
    if (position.x, position.y) != (x, y) {
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(failure)?;
    }
    if (size.width, size.height) != (w, h) {
        window.set_size(PhysicalSize::new(w, h)).map_err(failure)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    OpenStage,
    SnapStage,
    RecoverStage,
    CloseStage,
    HideStage,
    ShowStage,
    Vfx,
    RestMask,
    CloseOverlay,
}

#[tauri::command]
async fn spike_window(window: WebviewWindow, action: Action, monitor: String) -> Result<()> {
    let from_overlay = window.label() == OVERLAY;
    if !from_overlay || !matches!(action, Action::CloseOverlay) {
        require(&window, "main")?;
    }
    request(
        window.app_handle(),
        Control::Window(action, monitor, from_overlay),
    )
    .await?;
    Ok(())
}

fn clear_intervention(app: &AppHandle) -> Result<()> {
    let close = if let Some(w) = app.get_webview_window(OVERLAY) {
        w.destroy().map_err(failure)
    } else {
        Ok(())
    };
    app.emit_to(STAGE, "emergency-clear", ()).map_err(failure)?;
    let _ = app.emit_to("main", "emergency-clear", ());
    close
}

async fn stage_visibility(app: &AppHandle, hidden: bool) -> Result<()> {
    let state = app.state::<Spike>();
    let stage = app.get_webview_window(STAGE);
    if hidden {
        state.stage_hidden.store(true, Ordering::SeqCst);
        if let Some(sample) = state.telemetry.lock().map_err(failure)?.as_mut() {
            sample.fps = 0.;
        }
        let clear = clear_intervention(app);
        if let Some(stage) = stage {
            stage.hide().map_err(failure)?;
            app.emit_to(STAGE, "stage-hidden", ()).map_err(failure)?;
        }
        clear?;
    } else if let Some(stage) = stage {
        restore_stage(&stage).await?;
        stage.show().map_err(failure)?;
        state.stage_hidden.store(false, Ordering::SeqCst);
        app.emit_to(STAGE, "stage-shown", ()).map_err(failure)?;
    }
    Ok(())
}

async fn open_window(
    app: &AppHandle,
    action: Action,
    monitor: &str,
    rest: Option<(&str, u64)>,
    skill: Option<&str>,
) -> Result<()> {
    use Action::*;
    let state = app.state::<Spike>();
    let label = if matches!(
        action,
        OpenStage | SnapStage | RecoverStage | CloseStage | HideStage | ShowStage
    ) {
        STAGE
    } else {
        OVERLAY
    };
    if matches!(action, SnapStage) {
        return snap_stage(app, monitor).await;
    }
    if app.get_webview_window(label).is_some() {
        return Err(failure("窗口已打开"));
    }
    if label == STAGE && !monitor.is_empty() {
        // Only the explicit monitor selector in diagnostics overrides the saved location.
        snap_stage(app, monitor).await?;
    }
    let monitors = state.platform.list_monitors().await?;
    let m = target_monitor(&monitors, monitor)?;
    let mut route = match action {
        OpenStage => {
            *state.telemetry.lock().map_err(failure)? = None;
            "index.html?window=pet-stage"
        }
        Vfx => "index.html?window=vfx-overlay&mode=vfx",
        RestMask => "index.html?window=vfx-overlay&mode=rest_mask",
        _ => return Err(PlatformError::Unsupported("invalid window action")),
    }
    .to_owned();
    if let Some(id) = skill {
        route.push_str("&skill=");
        route.push_str(id);
    }
    if let Some((run_id, duration)) = rest {
        route.push_str(&format!("&duration_ms={duration}&run_id={run_id}"));
    }
    let mask = matches!(action, RestMask);
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(route.into()))
        .title(label)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .visible(false)
        .focused(false)
        .focusable(!matches!(action, Vfx))
        .skip_taskbar(true)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .inner_size(320., 320.);
    // Click-through windows receive no DOM pointer events. Pass a single local
    // aim point without adding coordinates to the URL or opening a new IPC.
    if matches!(action, Vfx) {
        if let Ok(p) = app.cursor_position() {
            let x = (p.x - f64::from(m.x)) / f64::from(m.width);
            let y = (p.y - f64::from(m.y)) / f64::from(m.height);
            if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
                builder = builder.initialization_script(format!("window.petAim=[{x:.3},{y:.3}]"));
            }
        }
    }
    let child = builder.build().map_err(failure)?;
    let show = || -> Result<()> {
        #[cfg(not(target_os = "linux"))]
        child.set_ignore_cursor_events(!mask).map_err(failure)?;
        #[cfg(windows)]
        if label == STAGE {
            pet_platform::configure_stage_window(child.hwnd().map_err(failure)?.0 as isize)?;
        }
        #[cfg(windows)]
        if matches!(action, Vfx) {
            return pet_platform::show_overlay_without_activation(
                child.hwnd().map_err(failure)?.0 as isize,
                m,
            );
        }
        if label == STAGE {
            fit_stage(&child, &monitors)?;
        } else {
            set_bounds(&child, m.x, m.y, m.width, m.height)?;
        }
        child.show().map_err(failure)?;
        // GTK realizes the native GDK window on show. Tao requires it to
        // exist before it can apply the click-through input shape.
        #[cfg(target_os = "linux")]
        child.set_ignore_cursor_events(!mask).map_err(failure)?;
        if mask {
            child.set_focus().map_err(failure)?;
        }
        Ok(())
    };
    show().inspect_err(|_| {
        let _ = child.destroy();
    })?;
    if label == STAGE {
        state.stage_hidden.store(false, Ordering::SeqCst);
    } else {
        // Bound a blank input mask separately from the displayed countdown.
        arm_watchdog(
            app,
            if rest.is_some() {
                5000
            } else if mask {
                25_000
            } else {
                10_000
            },
        );
    }
    Ok(())
}

fn arm_watchdog(app: &AppHandle, timeout_ms: u64) {
    let generation = app
        .state::<Spike>()
        .overlay_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
        let _ = request(&app, Control::Timeout(generation)).await;
    });
}

// Reconcile changed work areas even when the console is minimized.
async fn watch_displays(app: tauri::AppHandle) {
    let mut previous = Vec::new();

    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = app.state::<Spike>();
        if state.stage_hidden.load(Ordering::SeqCst) && app.get_webview_window(OVERLAY).is_none() {
            continue;
        }
        let Ok(monitors) = state.platform.list_monitors().await else {
            continue;
        };
        let changed = monitors != previous;
        for label in [STAGE, OVERLAY] {
            let Some(win) = app.get_webview_window(label) else {
                continue;
            };
            if matches!(win.is_visible(), Ok(false)) {
                continue;
            }
            if label == STAGE {
                // Preserve the original anchor while a secondary display is disconnected.
                if let Ok(_guard) = state.stage_move.try_lock() {
                    let _ = fit_stage(&win, &monitors);
                }
                continue;
            }
            if !changed {
                continue;
            }
            let (Ok(p), Ok(s)) = (win.outer_position(), win.outer_size()) else {
                continue;
            };
            let (x, y) = (p.x + s.width as i32 / 2, p.y + s.height as i32 / 2);
            let current = monitors.iter().find(|m| {
                x >= m.x && y >= m.y && x < m.x + m.width as i32 && y < m.y + m.height as i32
            });
            if let Ok(m) = target_monitor(&monitors, current.map_or("", |m| &m.id)) {
                let _ = set_bounds(&win, m.x, m.y, m.width, m.height);
            }
        }
        previous = monitors;
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let root = pet_platform::app_data_dir();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let summary = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("panic");
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            let bt = std::backtrace::Backtrace::capture().to_string();
            let _ = pet_agent::release::record_crash_log(
                &root,
                now_ms,
                summary,
                location.as_deref(),
                Some(&bt),
            );
            pet_agent::release::emergency_volume_restore_from_db(&root.join("data/memory.db"));
        }));
        previous(info);
    }));
}

pub fn run() {
    install_panic_hook();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("tokio");
    tauri::async_runtime::set(runtime.handle().clone());
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.manage(HermesHost::new());
            director_host::start(app.handle())?;
            let hotkey = app
                .state::<pet_agent::workspace::Workspace>()
                .spotlight_hotkey();
            tray::install(app, &hotkey)?;
            HermesHost::maybe_start_on_boot(app.handle());
            start_updates(app.handle());
            tauri::async_runtime::spawn(watch_displays(app.handle().clone()));
            Ok(())
        })
        .on_window_event(tray::window_event)
        .invoke_handler(tauri::generate_handler![
            app_info,
            workspace_admin,
            workspace_maintenance,
            hermes_settings_get,
            hermes_settings_save,
            hermes_probe,
            hermes_status,
            hermes_connect,
            hermes_disconnect,
            hermes_profiles_list,
            hermes_profile_create,
            hermes_profile_configure,
            hermes_persona_get,
            hermes_soul_save,
            hermes_memory_reset,
            hermes_sessions_list,
            hermes_session_create,
            hermes_session_resume,
            hermes_bot_chat_open,
            hermes_session_history,
            hermes_session_rename,
            hermes_session_delete,
            hermes_prompt_submit,
            hermes_complete_slash,
            hermes_slash_exec,
            hermes_attach_bytes,
            hermes_session_interrupt,
            hermes_approval_respond,
            hermes_voice_warm,
            hermes_voice_transcribe,
            hermes_voice_speak,
            hermes_voice_disclosure,
            hermes_voice_set_language,
            hermes_voice_set_stt_config,
            hermes_local_tts_status,
            hermes_local_tts_start,
            hermes_local_tts_stop,
            hermes_local_tts_set_autostart,
            hermes_mark_read,
            open_dashboard_tab,
            export_diagnostic_zip,
            confirm_startup_healthy,
            check_for_update,
            install_update,
            set_spotlight_hotkey,
            open_spotlight,
            hide_spotlight,
            spotlight_height,
            spotlight_set_pinned,
            spotlight_set_blur_suppressed,
            drag_spotlight,
            pet_packs_list,
            pet_pack_load_glb,
            platform_kind,
            spike_sample_presence,
            spike_list_monitors,
            spike_test_dpapi,
            spike_test_uipi,
            spike_spawn_job_probe,
            spike_kill_job_probe,
            spike_status,
            spike_telemetry,
            spike_window,
            set_pet_ignore_cursor_events,
            pet_pointer,
            drag_pet,
            zoom_pet,
            stage_preferences,
            director_snapshot,
            director_set_mode,
            director_set_lock_opt_in,
            director_confirm_reminder,
            director_skip_reminder,
            director_skip_batch,
            director_snooze_reminder,
            director_start_rest,
            director_pause_reminders,
            director_resume_reminders,
            director_emergency_recover,
            director_behavior_event,
            director_list_rules,
            director_save_rule,
            director_delete_rule,
            director_overlay_ready,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run DesktopPokemon");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_sample_returns_none_while_unavailable_and_recovers() {
        let point = PhysicalPosition::new(-200.0, 80.0);
        assert_eq!(cursor_sample(Ok(point)), Ok(Some(point)));
        for _ in 0..2 {
            let unavailable = tauri_runtime::Error::FailedToGetCursorPosition;
            assert_eq!(cursor_sample(Err(unavailable.into())), Ok(None));
        }
        assert_eq!(cursor_sample(Ok(point)), Ok(Some(point)));
    }

    #[test]
    fn cursor_sample_preserves_runtime_transport_errors() {
        let disconnected = tauri_runtime::Error::FailedToReceiveMessage;
        assert!(matches!(
            cursor_sample(Err(disconnected.into())),
            Err(PlatformError::OsFailure(_))
        ));
    }
}
