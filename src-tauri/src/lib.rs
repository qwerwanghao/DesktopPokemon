use pet_core::{AppConfig, AppInfo};

use pet_platform::{
    create_platform_adapter, target_monitor, DpapiSmokeResult, MonitorRect, PlatformAdapter,
    PlatformError, PresenceSignals,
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
        allow_paid_fallback: config.allow_paid_fallback,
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
    error: Option<String>,
}

struct Spike {
    platform: Box<dyn PlatformAdapter>,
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
fn spike_telemetry(
    window: WebviewWindow,
    state: State<'_, Spike>,
    sample: Telemetry,
) -> Result<()> {
    require(&window, STAGE)?;
    *state.telemetry.lock().map_err(failure)? = Some(sample);
    Ok(())
}

#[tauri::command]
fn set_pet_ignore_cursor_events(window: WebviewWindow, ignore: bool) -> Result<()> {
    require(&window, STAGE)?;
    window.set_ignore_cursor_events(ignore).map_err(failure)
}

// DOM pointermove stops once click-through is enabled. Return only normalized
// coordinates relative to our canvas. Never persist cursor samples.
#[tauri::command]
fn pet_pointer(window: WebviewWindow) -> Result<Option<[f64; 2]>> {
    require(&window, STAGE)?;
    let p = window.cursor_position().map_err(failure)?;
    let origin = window.inner_position().map_err(failure)?;
    let size = window.inner_size().map_err(failure)?;
    let x = (p.x - f64::from(origin.x)) / f64::from(size.width);
    let y = (p.y - f64::from(origin.y)) / f64::from(size.height);
    Ok(((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some([x, y]))
}

#[tauri::command]
async fn drag_pet(window: WebviewWindow) -> Result<()> {
    require(&window, STAGE)?;
    window.start_dragging().map_err(failure)
}

fn place(window: &WebviewWindow, m: &MonitorRect, snap: bool) -> Result<()> {
    let position = window.outer_position().map_err(failure)?;
    let size = window.inner_size().map_err(failure)?;
    let (x, y, w, h) = if window.label() == STAGE {
        let b = m.stage_bounds((!snap).then_some((position.x, position.y)));
        (b.x, b.y, b.size, b.size)
    } else {
        (m.x, m.y, m.width, m.height)
    };
    if (position.x, position.y) != (x, y) {
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(failure)?;
    }
    if snap || (size.width, size.height) != (w, h) {
        window.set_size(PhysicalSize::new(w, h)).map_err(failure)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    OpenStage,
    SnapStage,
    CloseStage,
    HideStage,
    ShowStage,
    Vfx,
    RestMask,
    CloseOverlay,
}

#[tauri::command]
async fn spike_window(
    window: WebviewWindow,
    state: State<'_, Spike>,
    action: Action,
    monitor: String,
) -> Result<()> {
    use Action::*;
    if matches!(action, CloseOverlay) && window.label() == OVERLAY {
        return window.destroy().map_err(failure);
    }
    require(&window, "main")?;
    let label = if matches!(
        action,
        OpenStage | SnapStage | CloseStage | HideStage | ShowStage
    ) {
        STAGE
    } else {
        OVERLAY
    };
    let existing = window.get_webview_window(label);
    if matches!(action, HideStage | ShowStage) {
        let stage = existing.ok_or_else(|| failure("stage closed"))?;
        if matches!(action, HideStage) {
            if let Some(overlay) = window.get_webview_window(OVERLAY) {
                overlay.destroy().map_err(failure)?;
            }
            stage.hide().map_err(failure)?;
            return stage
                .eval("window.dispatchEvent(new Event('stage-hidden'))")
                .map_err(failure);
        }
        stage.show().map_err(failure)?;
        return stage
            .eval("window.dispatchEvent(new Event('stage-shown'))")
            .map_err(failure);
    }
    if matches!(action, CloseStage | CloseOverlay) {
        return existing
            .ok_or_else(|| failure("window closed"))?
            .destroy()
            .map_err(failure);
    }
    let monitors = state.platform.list_monitors().await?;
    let m = target_monitor(&monitors, &monitor)?;
    if matches!(action, SnapStage) {
        return place(&existing.ok_or_else(|| failure("stage closed"))?, m, true);
    }
    if existing.is_some() {
        return Err(failure("window already open"));
    }
    let route = match action {
        OpenStage => {
            *state.telemetry.lock().map_err(failure)? = None;
            "index.html?window=pet-stage"
        }
        Vfx => "index.html?window=vfx-overlay&mode=vfx",
        RestMask => "index.html?window=vfx-overlay&mode=rest_mask",
        _ => return Err(PlatformError::Unsupported("invalid window action")),
    };
    let mask = matches!(action, RestMask);
    let child =
        WebviewWindowBuilder::new(window.app_handle(), label, WebviewUrl::App(route.into()))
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
            .inner_size(320., 320.)
            .build()
            .map_err(failure)?;
    let show = || -> Result<()> {
        child.set_ignore_cursor_events(!mask).map_err(failure)?;
        #[cfg(windows)]
        if matches!(action, Vfx) {
            return pet_platform::show_overlay_without_activation(
                child.hwnd().map_err(failure)?.0 as isize,
                m,
            );
        }
        place(&child, m, true)?;
        child.show().map_err(failure)?;
        if mask {
            child.set_focus().map_err(failure)?;
        }
        Ok(())
    };
    show().inspect_err(|_| {
        let _ = child.destroy();
    })?;
    if label == OVERLAY {
        // A failed webview load must never leave a permanent input mask.
        // Keep only the generation and the app handle after this command.
        let generation = state
            .overlay_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let app = window.app_handle().clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(if mask { 25 } else { 10 })).await;
            if app
                .state::<Spike>()
                .overlay_generation
                .load(std::sync::atomic::Ordering::SeqCst)
                == generation
            {
                if let Some(overlay) = app.get_webview_window(OVERLAY) {
                    let _ = overlay.destroy();
                }
            }
        });
    }
    Ok(())
}

// Reconcile changed work areas even when the console is minimized.
async fn watch_displays(app: tauri::AppHandle) {
    let mut previous = Vec::new();
    let mut last_stage = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if app.get_webview_window(STAGE).is_none() && app.get_webview_window(OVERLAY).is_none() {
            continue;
        }
        let state = app.state::<Spike>();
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
            let (Ok(p), Ok(s)) = (win.outer_position(), win.outer_size()) else {
                continue;
            };
            // Avoid fighting an in-progress native drag. Once stationary,
            // clamp against the new work area even if topology did not change.
            if label == STAGE {
                let moved = last_stage.replace((p, s)) != Some((p, s));
                if moved && !changed {
                    continue;
                }
            } else if !changed {
                continue;
            }
            let (x, y) = (p.x + s.width as i32 / 2, p.y + s.height as i32 / 2);
            let current = monitors.iter().find(|m| {
                x >= m.x && y >= m.y && x < m.x + m.width as i32 && y < m.y + m.height as i32
            });
            if let Ok(m) = target_monitor(&monitors, current.map_or("", |m| &m.id)) {
                let _ = place(&win, m, current.is_none());
            }
        }
        previous = monitors;
    }
}

pub fn run() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("tokio");
    tauri::async_runtime::set(runtime.handle().clone());
    tauri::Builder::default()
        .manage(Spike {
            platform: create_platform_adapter(),
            telemetry: Mutex::default(),
            overlay_generation: Default::default(),
            #[cfg(windows)]
            probe: Mutex::default(),
        })
        .setup(|app| {
            tauri::async_runtime::spawn(watch_displays(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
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
            drag_pet
        ])
        .run(tauri::generate_context!())
        .expect("failed to run DesktopPokemonPet");
}
