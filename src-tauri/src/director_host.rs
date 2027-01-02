//! [V1-Must] One background owner for the runtime, director and window commands.
use super::*;
use pet_agent::workspace::{Maintenance, StagePatch, Workspace};
use pet_agent::{
    DirectorAction, DirectorContext, DirectorTick, HostServices, PausePreset, PetDirector,
    RecoveryReport, ReminderEdit,
};
use pet_behavior::BehaviorEvent;
use pet_core::InterventionMode;
use pet_memory::MemoryDb;
use pet_platform::{GlobalHotkeyHandle, HotkeySpec, DEFAULT_SPOTLIGHT_HOTKEY};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub(super) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Interaction {
    PetHead,
    DragStart,
    SwitchPet(String),
}

pub(super) enum Control {
    Snapshot,
    Mode(InterventionMode),
    OptIn(bool),
    Confirm(String),
    Skip(String),
    SkipBatch(String),
    Snooze {
        run_id: String,
        minutes: u32,
        all: bool,
    },
    StartRest(String),
    Pause(PausePreset),
    ResumePause,
    TogglePause,
    Behavior(Interaction),
    List,
    Save(ReminderEdit),
    CreateRuleReturningId(ReminderEdit),
    BridgeState(oneshot::Sender<pet_agent::hermes_bridge::DirectorBridgeState>),
    Delete(String),
    Window(Action, String, bool),
    Timeout(u64),
    OverlayReady(String),
    Maintenance(Maintenance),
    SetSpotlightHotkey(String),
    Stage(StagePatch),
    ToggleClickThrough,
    PrepareUpdate {
        from_version: String,
        to_version: String,
    },
    Shutdown,
}
type Reply = oneshot::Sender<Result<Value>>;
struct Host {
    controls: mpsc::Sender<(Control, Reply)>,
    emergency: mpsc::UnboundedSender<Reply>,
    active: Mutex<Option<CancellationToken>>,
}

pub(super) async fn request(app: &AppHandle, control: Control) -> Result<Value> {
    let (tx, rx) = oneshot::channel();
    app.state::<Host>()
        .controls
        .send((control, tx))
        .await
        .map_err(|_| failure("director stopped"))?;
    rx.await.map_err(failure)?
}

// Signal cancellation and tear down the UI independently of DB or sensor latency.
pub(super) fn emergency(app: &AppHandle) -> oneshot::Receiver<Result<Value>> {
    let host = app.state::<Host>();
    if let Ok(active) = host.active.lock() {
        if let Some(token) = active.as_ref() {
            token.cancel();
        }
    }
    let (tx, rx) = oneshot::channel();
    let _ = host.emergency.send(tx);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = clear_intervention(&handle) {
            eprintln!("{e}");
        }
    });
    let _ = app.emit_to(SPOTLIGHT, "spotlight-emergency", ());
    if let Some(hermes) = app.try_state::<HermesHost>() {
        hermes.set_spotlight_blur_suppressed(false);
    }
    app.state::<Workspace>().emergency();
    let hermes_app = app.clone();
    tauri::async_runtime::spawn(async move {
        hermes_app
            .state::<HermesHost>()
            .emergency_stop(&hermes_app)
            .await;
    });
    rx
}

pub(super) fn start(app: &AppHandle) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let _ = pet_platform::migrate_legacy_app_data();
    let _ = pet_platform::migrate_legacy_windows_state();
    let root = pet_platform::app_data_dir();
    let pending_update = pet_agent::release::record_startup_attempt(&root)
        .ok()
        .flatten();
    let _ = pet_agent::release::append_redacted_log(&root, now(), "INFO", "application starting");
    let dir = root.join("data");
    std::fs::create_dir_all(&dir)?;
    let db = Arc::new(MemoryDb::open(dir.join("memory.db"))?);
    app.manage(db.clone());
    #[cfg(windows)]
    let platform: Arc<dyn PlatformAdapter> = {
        let grants = db.clone();
        Arc::new(pet_platform::Win32PlatformAdapter::with_lock_gate(
            move || pet_agent::lock_screen_opt_in(&grants, now()),
        ))
    };
    #[cfg(not(windows))]
    let platform: Arc<dyn PlatformAdapter> = pet_platform::create_platform_adapter().into();
    let services = HostServices::new(db.clone(), platform.clone());
    let workspace = Workspace::desktop(&services).map_err(failure)?;
    workspace.set_pending_update(pending_update);
    app.manage(workspace);
    let recovery = tauri::async_runtime::block_on(pet_agent::reconcile_on_startup(&services))?;
    app.manage(Spike {
        platform,
        telemetry: Mutex::default(),
        stage_hidden: AtomicBool::new(true),
        stage_move: Default::default(),
        overlay_generation: Default::default(),
        #[cfg(windows)]
        probe: Mutex::default(),
    });
    let (controls, mut messages) = mpsc::channel(64);
    let (urgent, mut emergencies) = mpsc::unbounded_channel();
    app.manage(Host {
        controls,
        emergency: urgent,
        active: Mutex::default(),
    });
    let handle = app.clone();
    let key = GlobalHotkeyHandle::register(move || drop(emergency(&handle)));
    let initial_spotlight = app.state::<Workspace>().spotlight_hotkey();
    let spotlight_spec = HotkeySpec::parse(&initial_spotlight)
        .or_else(|_| HotkeySpec::parse(DEFAULT_SPOTLIGHT_HOTKEY))
        .expect("valid default spotlight hotkey");
    let handle = app.clone();
    let spotlight =
        GlobalHotkeyHandle::spotlight_with(&spotlight_spec, move || toggle_spotlight(&handle));
    let emergency_hotkey_ok = key.is_ok();
    app.state::<Workspace>()
        .set_hotkeys(emergency_hotkey_ok, spotlight.is_ok());
    let app = app.clone();
    let (ready, started) = std::sync::mpsc::sync_channel(1);
    tauri::async_runtime::spawn(async move {
        let mut director = match PetDirector::for_workspace(&services, now()) {
            Ok(d) => d,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        director.set_paused_until(app.state::<Workspace>().load_pause_until(now()));
        let mut actor = Actor {
            app,
            db,
            director,
            recovery,
            hotkey_error: key.as_ref().err().map(ToString::to_string),
            emergency_hotkey_ok,
            spotlight_hotkey: spotlight.ok(),
            manual_hidden: false,
            auto_hidden_for_dnd: false,
            overlay_run: None,
            main_paused: false,
            tick: None,
            last_error: None,
        };
        let _ = ready.send(Ok(()));
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                Some(reply)=emergencies.recv()=>{
                    let result=actor.recover().await;
                    actor.publish(&result);
                    let _=reply.send(result);
                }
                Some((control,reply))=messages.recv()=>{
                    if let Control::Maintenance(command)=control{
                        let result=actor.maintenance(command).await;
                        let exit=result.is_ok();
                        let _=reply.send(result);
                        if exit {
                            drop(key);
                            actor.spotlight_hotkey.take();
                            // Let the Dashboard receive the maintenance reply before teardown.
                            tokio::time::sleep(Duration::from_millis(150)).await;
                            actor.app.exit(0);
                            break;
                        }
                        continue;
                    }
                    if matches!(control,Control::Shutdown) {
                        let result=actor.shutdown().await;
                        if let Err(e)=&result {eprintln!("shutdown: {e}");}
                        let _=reply.send(result);
                        drop(key);
                        actor.spotlight_hotkey.take();
                        actor.app.exit(0);
                        break;
                    }
                    let refresh=!matches!(control,Control::Snapshot|Control::List|Control::BridgeState(_)|Control::Timeout(_)|Control::OverlayReady(_));
                    let result=actor.control(control).await;
                    if refresh || result.is_err() { actor.publish(&result); }
                    let _=reply.send(result);
                }
                _=clock.tick()=>{
                    let result=actor.step(None).await;
                    actor.publish(&result);
                }
            }
        }
    });
    started.recv()??;
    Ok(())
}

struct Actor<'a> {
    app: AppHandle,
    db: Arc<MemoryDb>,
    director: PetDirector<'a>,
    recovery: RecoveryReport,
    hotkey_error: Option<String>,
    emergency_hotkey_ok: bool,
    spotlight_hotkey: Option<GlobalHotkeyHandle>,
    manual_hidden: bool,
    auto_hidden_for_dnd: bool,
    overlay_run: Option<(String, Option<u64>)>,
    main_paused: bool,
    tick: Option<DirectorTick>,
    last_error: Option<(String, std::time::Instant)>,
}

impl Actor<'_> {
    fn context(&self, at: i64) -> DirectorContext {
        let (local_hour, local_minute, day_bucket, utc_offset_ms) =
            pet_platform::local_calendar_with_offset(at);
        DirectorContext {
            local_hour,
            local_minute,
            day_bucket,
            utc_offset_ms,
            hidden: self.manual_hidden,
            ..Default::default()
        }
    }

    fn snapshot(&mut self) -> Value {
        let at = now();
        let ctx = self.context(at);
        let reminders = self
            .director
            .reminder_summaries(at, ctx)
            .unwrap_or_default();
        let t = self.tick.as_ref();
        let b = self.director.behavior_state();
        json!({
            "pet_id":self.director.pet_id(), "mode":self.director.policy().mode,
            "lock_opt_in":pet_agent::lock_screen_opt_in(&self.db,at),
            "presence":t.map(|t|t.presence.state).unwrap_or(pet_core::PresenceState::Unknown),
            "confidence":t.map_or(0.,|t|t.presence.confidence),
            "sitting_ms":t.map_or(0,|t|t.sitting_ms),
            "manual_hidden":self.manual_hidden,"auto_hidden_for_dnd":self.auto_hidden_for_dnd,
            "paused_until_ms":self.director.paused_until(),
            "reminders":reminders,
            "active":self.director.active_summary(),
            "behavior":{"primary_emotion":b.primary_emotion,"energy":b.energy,"bond_score":b.bond_score},
            "hotkey":{"registered":self.hotkey_error.is_none(),"error":self.hotkey_error},
            "recovery":{"restored":self.recovery.restored.len(),"interrupted":self.recovery.interrupted.len(),
                "manual_review":self.recovery.manual_review.len(),"reverify":self.recovery.reverify.len()},
            "error":self.last_error.as_ref()
                .filter(|(_,at)| at.elapsed() < Duration::from_secs(10))
                .map(|(message,_)|message),
        })
    }

    fn main_visibility(&self) -> (bool, bool) {
        let Some(main) = self.app.get_webview_window("main") else {
            return (false, true);
        };
        let visible = main.is_visible().unwrap_or(false) && !main.is_minimized().unwrap_or(true);
        // An occluded WebView2 can still report visible under a fullscreen game.
        let paused = !visible || (self.auto_hidden_for_dnd && !main.is_focused().unwrap_or(false));
        (visible, paused)
    }

    fn publish(&mut self, result: &Result<Value>) {
        if let Err(e) = result {
            self.last_error = Some((e.to_string(), std::time::Instant::now()));
        }
        if let Ok(mut active) = self.app.state::<Host>().active.lock() {
            *active = self.director.active_token();
        }
        let (visible, paused) = self.main_visibility();
        if !paused || (visible && !self.main_paused) {
            let snapshot = self.snapshot();
            let _ = self.app.emit_to("main", "director-update", snapshot);
        }
        if self.main_paused != paused {
            self.main_paused = paused;
            let _ = self.app.emit_to(
                "main",
                if paused { "main-hidden" } else { "main-shown" },
                (),
            );
        }
    }

    async fn step(&mut self, event: Option<BehaviorEvent>) -> Result<Value> {
        let at = now();
        let ctx = self.context(at);
        let was_paused = self.director.paused_until().is_some();
        let tick = self
            .app
            .state::<Workspace>()
            .tick(&mut self.director, at, ctx, event)
            .await
            .map_err(failure)?;
        if was_paused && self.director.paused_until().is_none() {
            let _ = self.app.state::<Workspace>().save_pause_until(None);
            tray::update_pause_label(&self.app, false);
        }
        self.apply(tick).await
    }

    async fn apply(&mut self, mut tick: DirectorTick) -> Result<Value> {
        let auto_hide_enabled = self.app.state::<Workspace>().auto_hide_on_fullscreen();
        let unavailable = matches!(
            tick.presence.state,
            pet_core::PresenceState::Locked | pet_core::PresenceState::Suspended
        );
        let dnd = unavailable || (auto_hide_enabled && tick.presence.focus_or_fullscreen_dnd);
        if dnd != self.auto_hidden_for_dnd {
            if dnd || !self.manual_hidden {
                stage_visibility(&self.app, dnd).await?;
            }
            self.auto_hidden_for_dnd = dnd;
            if dnd {
                self.overlay_run = None;
            }
        }
        // Wait for the first presence sample so a fullscreen app never sees
        // the stage flash during startup.
        if !dnd && !self.manual_hidden && self.app.get_webview_window(STAGE).is_none() {
            if let Err(e) = open_window(&self.app, Action::OpenStage, "", None, None).await {
                // Avoid repeatedly creating a broken webview every second.
                self.manual_hidden = true;
                return Err(e);
            }
        }
        let actions = std::mem::take(&mut tick.actions);
        let mut directive = tick.directive.clone();
        if !dnd
            && !auto_hide_enabled
            && self.director.policy().mode != InterventionMode::Dnd
            && directive.target_fps_tier == pet_behavior::FpsTier::PausedZero
        {
            directive.target_fps_tier = pet_behavior::FpsTier::Idle;
        }
        self.tick = Some(tick);
        self.effects(&actions).await?;
        if !dnd && !self.manual_hidden {
            if directive.target_fps_tier == pet_behavior::FpsTier::PausedZero {
                if let Some(sample) = self
                    .app
                    .state::<Spike>()
                    .telemetry
                    .lock()
                    .map_err(failure)?
                    .as_mut()
                {
                    sample.fps = 0.;
                }
            }
            let update = json!({
                "pet_id": self.director.pet_id(),
                "mode": self.director.policy().mode,
                "skill": self.director.signature_skill(),
                "directive": directive,
                "active": self.director.active_summary(),
                "actions": actions
            });
            self.app
                .emit_to(STAGE, "director-update", update)
                .map_err(failure)?;
        }
        Ok(Value::Null)
    }

    async fn effects(&mut self, actions: &[DirectorAction]) -> Result<()> {
        for action in actions {
            match action {
                DirectorAction::RestOverlay { duration_ms } => {
                    let id = self
                        .director
                        .overlay_run_id()
                        .ok_or_else(|| failure("missing run"))?
                        .to_owned();
                    if let Err(e) = open_window(
                        &self.app,
                        Action::RestMask,
                        "",
                        Some((&id, *duration_ms)),
                        Some(self.director.signature_skill()),
                    )
                    .await
                    {
                        let result = self.director.overlay_failed(&id, now()).await;
                        clear_intervention(&self.app)?;
                        result.map_err(failure)?;
                        return Err(e);
                    }
                    self.overlay_run = Some((id, Some(*duration_ms)));
                }
                DirectorAction::ClickThroughVfx => {
                    open_window(
                        &self.app,
                        Action::Vfx,
                        "",
                        None,
                        Some(self.director.signature_skill()),
                    )
                    .await?
                }
                DirectorAction::ClearIntervention => {
                    self.overlay_run = None;
                    clear_intervention(&self.app)?;
                }
                DirectorAction::Failed(name) => {
                    self.last_error =
                        Some((format!("操作失败 · {name}"), std::time::Instant::now()))
                }
                DirectorAction::Denied(name) => {
                    self.last_error =
                        Some((format!("未获授权 · {name}"), std::time::Instant::now()))
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn recover(&mut self) -> Result<Value> {
        self.overlay_run = None;
        let token = self.director.active_token().unwrap_or_default();
        let report = self
            .director
            .emergency_recover(&token, now())
            .await
            .map_err(failure)?;
        self.effects(&report.actions).await?;
        if !report.failed_ids.is_empty() {
            return Err(failure("部分系统状态未能恢复，请检查"));
        }
        Ok(json!({"elapsed_ms":report.elapsed_ms,"restored":report.restored_ids.len()}))
    }

    async fn maintenance(&mut self, command: Maintenance) -> Result<Value> {
        self.app.state::<Workspace>().emergency();
        self.recover().await?;
        self.shutdown().await?;
        self.app
            .state::<Workspace>()
            .maintain(command)
            .await
            .map_err(failure)?;
        Ok(Value::Null)
    }
    fn set_spotlight_hotkey(&mut self, hotkey: &str) -> Result<Value> {
        let spec = HotkeySpec::parse(hotkey)?;
        let canonical = spec.canonical();
        let workspace = self.app.state::<Workspace>();
        let old_hotkey = workspace.spotlight_hotkey();
        #[cfg(windows)]
        {
            self.spotlight_hotkey.take();
            let handle = self.app.clone();
            match GlobalHotkeyHandle::spotlight_with(&spec, move || toggle_spotlight(&handle)) {
                Ok(new_handle) => {
                    self.spotlight_hotkey = Some(new_handle);
                    if let Err(err) = workspace.set_spotlight_hotkey(&canonical) {
                        self.spotlight_hotkey.take();
                        if let Ok(old_spec) = HotkeySpec::parse(&old_hotkey) {
                            let rollback_handle = self.app.clone();
                            self.spotlight_hotkey =
                                GlobalHotkeyHandle::spotlight_with(&old_spec, move || {
                                    toggle_spotlight(&rollback_handle)
                                })
                                .ok();
                        }
                        workspace
                            .set_hotkeys(self.emergency_hotkey_ok, self.spotlight_hotkey.is_some());
                        return Err(failure(err));
                    }
                    workspace.set_hotkeys(self.emergency_hotkey_ok, true);
                    tray::update_spotlight_label(&self.app, &canonical);
                    Ok(json!({ "spotlight": canonical, "registered": true }))
                }
                Err(err) => {
                    if let Ok(old_spec) = HotkeySpec::parse(&old_hotkey) {
                        let rollback_handle = self.app.clone();
                        self.spotlight_hotkey =
                            GlobalHotkeyHandle::spotlight_with(&old_spec, move || {
                                toggle_spotlight(&rollback_handle)
                            })
                            .ok();
                    }
                    workspace
                        .set_hotkeys(self.emergency_hotkey_ok, self.spotlight_hotkey.is_some());
                    Err(failure(format!(
                        "快捷键 {canonical} 注册失败（可能已被其他程序占用）：{err}"
                    )))
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (old_hotkey, self.emergency_hotkey_ok);
            workspace
                .set_spotlight_hotkey(&canonical)
                .map_err(failure)?;
            tray::update_spotlight_label(&self.app, &canonical);
            Ok(json!({ "spotlight": canonical, "registered": false }))
        }
    }

    async fn shutdown(&mut self) -> Result<Value> {
        self.app.state::<Workspace>().emergency();
        self.app.state::<HermesHost>().shutdown(&self.app).await;
        if self.app.state::<Spike>().stage_move.try_lock().is_err() {
            if let Err(e) = finish_drag(&self.app).await {
                eprintln!("stage position: {e}");
            }
        }
        let clear = clear_intervention(&self.app);
        let at = now();
        let tick = self
            .director
            .tick(at, self.context(at), Some(BehaviorEvent::Shutdown))
            .await
            .map_err(failure)?;
        self.effects(&tick.actions).await?;
        self.db.checkpoint_wal().map_err(failure)?;
        clear?;
        Ok(Value::Null)
    }

    async fn window(&mut self, action: Action, monitor: &str, from_overlay: bool) -> Result<Value> {
        use Action::*;
        match action {
            HideStage | CloseStage => {
                self.manual_hidden = true;
                stage_visibility(&self.app, true).await?;
                self.overlay_run = None;
                if matches!(action, CloseStage) {
                    self.app
                        .get_webview_window(STAGE)
                        .ok_or_else(|| failure("stage closed"))?
                        .destroy()
                        .map_err(failure)?;
                }
                return self.step(None).await;
            }
            ShowStage | OpenStage | RecoverStage => {
                if self.auto_hidden_for_dnd {
                    return Err(failure("全屏或专注期间暂停显示"));
                }
                if matches!(action, RecoverStage) {
                    let needs_reload = self
                        .app
                        .state::<Spike>()
                        .telemetry
                        .lock()
                        .map_err(failure)?
                        .as_ref()
                        .is_some_and(|s| {
                            matches!(s.error, Some(StageIssue::Graphics | StageIssue::Context))
                        });
                    if needs_reload {
                        if let Some(stage) = self.app.get_webview_window(STAGE) {
                            stage.set_ignore_cursor_events(true).map_err(failure)?;
                            stage.reload().map_err(failure)?;
                        }
                    }
                    snap_stage(&self.app, "").await?;
                    if self.app.state::<Workspace>().stage_settings().click_through {
                        set_stage(
                            &self.app,
                            StagePatch {
                                click_through: Some(false),
                                ..Default::default()
                            },
                        )
                        .await?;
                    }
                }
                if matches!(action, OpenStage) || self.app.get_webview_window(STAGE).is_none() {
                    open_window(&self.app, OpenStage, monitor, None, None).await?;
                } else {
                    stage_visibility(&self.app, false).await?;
                }
                self.manual_hidden = false;
                return self.step(None).await;
            }
            CloseOverlay => {
                if !from_overlay {
                    if let Some((id, _)) = self.overlay_run.take() {
                        let actions = self
                            .director
                            .skip_reminder(&id, now())
                            .await
                            .map_err(failure)?;
                        self.effects(&actions).await?;
                        return Ok(Value::Null);
                    }
                }
                if let Some((id, Some(_))) = self.overlay_run.take() {
                    let result = self.director.overlay_failed(&id, now()).await;
                    clear_intervention(&self.app)?;
                    result.map_err(failure)?;
                    return Err(failure("遮罩在展示前已关闭"));
                }
                if let Some(w) = self.app.get_webview_window(OVERLAY) {
                    w.destroy().map_err(failure)?;
                }
            }
            Vfx | RestMask if self.auto_hidden_for_dnd => {
                return Err(failure("全屏或专注期间暂停覆盖层"))
            }
            _ => {
                open_window(
                    &self.app,
                    action,
                    monitor,
                    None,
                    Some(self.director.signature_skill()),
                )
                .await?
            }
        }
        Ok(Value::Null)
    }

    async fn control(&mut self, control: Control) -> Result<Value> {
        use Control::*;
        let at = now();
        let actions = match control {
            Snapshot => {
                // A WebView may finish loading after the first visibility event.
                let mut snapshot = self.snapshot();
                let (_, paused) = self.main_visibility();
                self.main_paused = paused;
                snapshot["pause_refresh"] = json!(paused);
                return Ok(snapshot);
            }
            Mode(mode) => {
                self.app
                    .state::<Workspace>()
                    .set_mode(mode)
                    .map_err(failure)?;
                return self.step(None).await;
            }
            OptIn(enabled) => {
                pet_agent::set_lock_screen_opt_in(&self.db, enabled, at).map_err(failure)?;
                return Ok(Value::Null);
            }
            Confirm(id) => self.director.confirm_reminder(&id, at).await,
            Skip(id) => self.director.skip_reminder(&id, at).await,
            SkipBatch(id) => {
                let actions = self.director.skip_batch(&id, at).await.map_err(failure)?;
                self.effects(&actions).await?;
                return self.step(None).await;
            }
            Snooze {
                run_id,
                minutes,
                all,
            } => {
                let actions = self
                    .director
                    .snooze_reminder(&run_id, minutes, all, at)
                    .await
                    .map_err(failure)?;
                self.effects(&actions).await?;
                return self.step(None).await;
            }
            StartRest(id) => {
                let actions = self.director.start_rest(&id, at).await.map_err(failure)?;
                self.effects(&actions).await?;
                return self.step(None).await;
            }
            Pause(preset) => {
                let (until, actions) = self
                    .director
                    .pause_reminders(preset, at, self.context(at))
                    .await
                    .map_err(failure)?;
                self.app
                    .state::<Workspace>()
                    .save_pause_until(Some(until))
                    .map_err(failure)?;
                tray::update_pause_label(&self.app, true);
                self.effects(&actions).await?;
                let _ = self.step(None).await;
                return Ok(json!({ "paused_until_ms": until }));
            }
            ResumePause => {
                self.director.resume_reminders();
                self.app
                    .state::<Workspace>()
                    .save_pause_until(None)
                    .map_err(failure)?;
                tray::update_pause_label(&self.app, false);
                return self.step(None).await;
            }
            TogglePause => {
                if self.director.paused_until().is_some_and(|u| u > at) {
                    self.director.resume_reminders();
                    self.app
                        .state::<Workspace>()
                        .save_pause_until(None)
                        .map_err(failure)?;
                    tray::update_pause_label(&self.app, false);
                    return self.step(None).await;
                }
                let (until, actions) = self
                    .director
                    .pause_reminders(PausePreset::Minutes30, at, self.context(at))
                    .await
                    .map_err(failure)?;
                self.app
                    .state::<Workspace>()
                    .save_pause_until(Some(until))
                    .map_err(failure)?;
                tray::update_pause_label(&self.app, true);
                self.effects(&actions).await?;
                let _ = self.step(None).await;
                return Ok(json!({ "paused_until_ms": until }));
            }
            List => return self.db.list_rules(false).map(|r| json!(r)).map_err(failure),
            Save(edit) => {
                pet_agent::save_reminder_rule(&self.db, edit, at).map_err(failure)?;
                self.director.invalidate_reminder_stats();
                return self.step(None).await;
            }
            CreateRuleReturningId(edit) => {
                let id = pet_agent::hermes_bridge::create_rule_in_db(&self.db, edit, at)
                    .map_err(failure)?;
                self.director.invalidate_reminder_stats();
                let _ = self.step(None).await;
                return Ok(json!(id));
            }
            BridgeState(tx) => {
                let ctx = self.context(at);
                let reminders = self
                    .director
                    .reminder_summaries(at, ctx)
                    .unwrap_or_default();
                let mcp_bridge_enabled = self
                    .app
                    .state::<Workspace>()
                    .hermes_settings()
                    .mcp_bridge_enabled;
                let _ = tx.send(pet_agent::hermes_bridge::DirectorBridgeState {
                    active_pet: self.director.pet_id().to_owned(),
                    mode: self.director.policy().mode,
                    paused_until_ms: self.director.paused_until(),
                    reminders,
                    mcp_bridge_enabled,
                });
                return Ok(Value::Null);
            }
            Delete(id) => self.director.delete_reminder_rule(&id, at).await,
            Behavior(Interaction::PetHead) => return self.step(Some(BehaviorEvent::PetHead)).await,
            Behavior(Interaction::DragStart) => {
                return self.step(Some(BehaviorEvent::DragStart)).await
            }
            Behavior(Interaction::SwitchPet(id)) => {
                let tick = self
                    .director
                    .switch_pet(&id, at, self.context(at))
                    .await
                    .map_err(failure)?;
                let applied = self.apply(tick).await;
                if applied.is_ok() {
                    let handle = self.app.clone();
                    let next_pet = id.clone();
                    tauri::async_runtime::spawn(async move {
                        handle
                            .state::<HermesHost>()
                            .on_active_pet_changed(&handle, &next_pet)
                            .await;
                    });
                }
                return applied;
            }
            Window(action, monitor, from_overlay) => {
                return self.window(action, &monitor, from_overlay).await
            }
            Timeout(generation) => {
                if self
                    .app
                    .state::<Spike>()
                    .overlay_generation
                    .load(Ordering::SeqCst)
                    == generation
                {
                    if let Some((id, _)) = self.overlay_run.take() {
                        let result = self.director.overlay_failed(&id, at).await;
                        clear_intervention(&self.app)?;
                        result.map_err(failure)?;
                        return Err(failure("休息遮罩未正常响应，已解除"));
                    }
                    return self.window(Action::CloseOverlay, "", false).await;
                }
                return Ok(Value::Null);
            }
            OverlayReady(id) => {
                let Some((run, Some(duration))) = &self.overlay_run else {
                    return Err(failure("overlay not requested"));
                };
                if run != &id
                    || !self
                        .app
                        .get_webview_window(OVERLAY)
                        .is_some_and(|w| w.is_visible().unwrap_or(false))
                {
                    return Err(failure("overlay not displayed"));
                }
                self.director.overlay_started(&id, at).map_err(failure)?;
                arm_watchdog(&self.app, duration.saturating_add(5000));
                self.overlay_run = Some((id, None));
                return Ok(Value::Null);
            }
            Maintenance(command) => return self.maintenance(command).await,
            SetSpotlightHotkey(hotkey) => return self.set_spotlight_hotkey(&hotkey),
            Stage(patch) => return set_stage(&self.app, patch).await,
            ToggleClickThrough => {
                let toggle = !self.app.state::<Workspace>().stage_settings().click_through;
                return set_stage(
                    &self.app,
                    StagePatch {
                        click_through: Some(toggle),
                        ..Default::default()
                    },
                )
                .await;
            }
            PrepareUpdate {
                from_version,
                to_version,
            } => {
                self.app.state::<Workspace>().emergency();
                self.recover().await?;
                self.shutdown().await?;
                let marker = self
                    .app
                    .state::<Workspace>()
                    .prepare_update(&from_version, &to_version)
                    .map_err(failure)?;
                return Ok(json!(marker));
            }
            Shutdown => return self.shutdown().await,
        }
        .map_err(failure)?;
        self.effects(&actions).await?;
        Ok(Value::Null)
    }
}

#[tauri::command]
pub(super) async fn set_spotlight_hotkey(window: WebviewWindow, hotkey: String) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::SetSpotlightHotkey(hotkey)).await
}
#[tauri::command]
pub(super) async fn director_snapshot(window: WebviewWindow) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::Snapshot).await
}
#[tauri::command]
pub(super) async fn director_set_mode(
    window: WebviewWindow,
    mode: InterventionMode,
) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::Mode(mode)).await
}
#[tauri::command]
pub(super) async fn director_set_lock_opt_in(
    window: WebviewWindow,
    enabled: bool,
) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::OptIn(enabled)).await
}
#[tauri::command]
pub(super) async fn director_confirm_reminder(
    window: WebviewWindow,
    run_id: String,
) -> Result<Value> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    request(window.app_handle(), Control::Confirm(run_id)).await
}
#[tauri::command]
pub(super) async fn director_skip_reminder(window: WebviewWindow, run_id: String) -> Result<Value> {
    if !matches!(window.label(), STAGE | OVERLAY) {
        require(&window, "main")?;
    }
    request(window.app_handle(), Control::Skip(run_id)).await
}
#[tauri::command]
pub(super) async fn director_skip_batch(window: WebviewWindow, run_id: String) -> Result<Value> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    request(window.app_handle(), Control::SkipBatch(run_id)).await
}
#[tauri::command]
pub(super) async fn director_snooze_reminder(
    window: WebviewWindow,
    run_id: String,
    minutes: u32,
    all: Option<bool>,
) -> Result<Value> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    request(
        window.app_handle(),
        Control::Snooze {
            run_id,
            minutes,
            all: all.unwrap_or(false),
        },
    )
    .await
}
#[tauri::command]
pub(super) async fn director_start_rest(window: WebviewWindow, run_id: String) -> Result<Value> {
    if window.label() != STAGE {
        require(&window, "main")?;
    }
    request(window.app_handle(), Control::StartRest(run_id)).await
}
#[tauri::command]
pub(super) async fn director_pause_reminders(
    window: WebviewWindow,
    preset: PausePreset,
) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::Pause(preset)).await
}
#[tauri::command]
pub(super) async fn director_resume_reminders(window: WebviewWindow) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::ResumePause).await
}
#[tauri::command]
pub(super) async fn director_overlay_ready(window: WebviewWindow, run_id: String) -> Result<Value> {
    require(&window, OVERLAY)?;
    request(window.app_handle(), Control::OverlayReady(run_id)).await
}
#[tauri::command]
pub(super) async fn director_emergency_recover(window: WebviewWindow) -> Result<Value> {
    require(&window, "main")?;
    emergency(window.app_handle()).await.map_err(failure)?
}
#[tauri::command]
pub(super) async fn director_behavior_event(
    window: WebviewWindow,
    event: Interaction,
) -> Result<Value> {
    if window.label() != STAGE && matches!(event, Interaction::SwitchPet(_)) {
        require(&window, "main")?;
    } else {
        require(&window, STAGE)?;
    }
    request(window.app_handle(), Control::Behavior(event)).await
}
#[tauri::command]
pub(super) async fn director_list_rules(window: WebviewWindow) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::List).await
}
#[tauri::command]
pub(super) async fn director_save_rule(window: WebviewWindow, edit: ReminderEdit) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::Save(edit)).await
}
#[tauri::command]
pub(super) async fn director_delete_rule(window: WebviewWindow, id: String) -> Result<Value> {
    require(&window, "main")?;
    request(window.app_handle(), Control::Delete(id)).await
}
