//! [V1-Must] Native menu and main-window lifecycle.
use super::*;
use pet_agent::workspace::Workspace;
use pet_core::InterventionMode::*;
use tauri::{
    menu::{MenuBuilder, MenuItem},
    tray::TrayIconBuilder,
    WindowEvent,
};

struct TrayHandles {
    spotlight_item: MenuItem<tauri::Wry>,
    click_through: MenuItem<tauri::Wry>,
    pause_reminders: MenuItem<tauri::Wry>,
}

fn dispatch(app: &AppHandle, control: Control) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = request(&handle, control).await {
            eprintln!("tray: {e}");
        }
    });
}

fn show_main(app: &AppHandle) -> tauri::Result<()> {
    if let Some(main) = app.get_webview_window("main") {
        main.unminimize()?;
        main.show()?;
        main.set_focus()?;
        app.emit_to("main", "main-shown", ())?;
    }
    Ok(())
}

pub fn update_spotlight_label(app: &AppHandle, hotkey: &str) {
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles
            .spotlight_item
            .set_text(format!("打开快捷对话 ({hotkey})"));
    }
}

fn click_label(enabled: bool) -> &'static str {
    if enabled {
        "关闭完全穿透，恢复互动"
    } else {
        "开启完全点击穿透"
    }
}

pub fn update_click_through(app: &AppHandle, enabled: bool) {
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles.click_through.set_text(click_label(enabled));
    }
}

fn pause_label(paused: bool) -> &'static str {
    if paused {
        "恢复提醒"
    } else {
        "暂停提醒 30 分钟"
    }
}

pub fn update_pause_label(app: &AppHandle, paused: bool) {
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles.pause_reminders.set_text(pause_label(paused));
    }
}

pub fn install(
    app: &tauri::App,
    spotlight_hotkey: &str,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let spotlight_item = MenuItem::with_id(
        app,
        "spotlight",
        format!("打开快捷对话 ({spotlight_hotkey})"),
        true,
        None::<&str>,
    )?;
    let click_through = MenuItem::with_id(
        app,
        "click-through",
        click_label(app.state::<Workspace>().stage_settings().click_through),
        true,
        None::<&str>,
    )?;
    let pause_reminders = MenuItem::with_id(
        app,
        "pause-reminders",
        pause_label(app.state::<Workspace>().load_pause_until(now()).is_some()),
        true,
        None::<&str>,
    )?;
    let menu = MenuBuilder::new(app)
        .text("main", "打开主控面板")
        .item(&spotlight_item)
        .text("chat", "打开对话窗口")
        .text("show", "显示桌宠")
        .text("hide", "隐藏桌宠")
        .item(&click_through)
        .item(&pause_reminders)
        .text("recover-stage", "找回桌宠（主屏右下角）")
        .separator()
        .text("gentle", "温柔")
        .text("standard", "标准")
        .text("strict", "严格")
        .text("self_discipline", "自律")
        .text("dnd", "勿扰")
        .separator()
        .text("emergency", "紧急解除并恢复 (Ctrl+Alt+Shift+Esc)")
        .text("quit", "退出")
        .build()?;
    app.manage(TrayHandles {
        spotlight_item,
        click_through,
        pause_reminders,
    });
    let icon = app
        .default_window_icon()
        .ok_or("missing tray icon")?
        .clone();
    TrayIconBuilder::new()
        .icon(icon)
        .tooltip("DesktopPokemon")
        .menu(&menu)
        .on_menu_event(|app, event| {
            let command = match event.id().as_ref() {
                "main" => {
                    if let Err(e) = show_main(app) {
                        eprintln!("{e}");
                    }
                    return;
                }
                "spotlight" => {
                    toggle_spotlight(app);
                    return;
                }
                "chat" => {
                    if let Err(e) = open_chat_window_internal(app, None, None) {
                        eprintln!("chat: {e}");
                    }
                    return;
                }
                "recover-stage" => Control::Window(Action::RecoverStage, String::new(), false),
                "click-through" => Control::ToggleClickThrough,
                "pause-reminders" => Control::TogglePause,
                "show" => Control::Window(Action::ShowStage, String::new(), false),
                "hide" => Control::Window(Action::HideStage, String::new(), false),
                "gentle" => Control::Mode(Gentle),
                "standard" => Control::Mode(Standard),
                "strict" => Control::Mode(Strict),
                "self_discipline" => Control::Mode(SelfDiscipline),
                "dnd" => Control::Mode(Dnd),
                "emergency" => {
                    drop(emergency(app));
                    return;
                }
                "quit" => Control::Shutdown,
                _ => return,
            };
            dispatch(app, command);
        })
        .build(app)?;
    Ok(())
}

pub fn window_event(window: &tauri::Window, event: &WindowEvent) {
    let app = window.app_handle();
    match (window.label(), event) {
        (SPOTLIGHT, WindowEvent::Focused(focused)) => {
            if let Some(host) = app.try_state::<HermesHost>() {
                host.on_window_focus_changed(app, SPOTLIGHT, *focused);
            }
            if !*focused {
                // Hide Spotlight ONLY — never cancel an active Hermes turn.
                let _ = window.hide();
            }
        }
        (SPOTLIGHT, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            if let Some(host) = app.try_state::<HermesHost>() {
                host.on_window_focus_changed(app, SPOTLIGHT, false);
            }
            let _ = window.hide();
        }
        (CHAT, WindowEvent::Focused(focused)) => {
            if let Some(host) = app.try_state::<HermesHost>() {
                host.on_window_focus_changed(app, CHAT, *focused);
            }
        }
        (CHAT, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            if let Some(host) = app.try_state::<HermesHost>() {
                host.on_window_focus_changed(app, CHAT, false);
            }
            let _ = window.hide();
        }
        ("main", WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            if window.hide().is_ok() {
                let _ = app.emit_to("main", "main-hidden", ());
            }
        }
        ("main", WindowEvent::Resized(_)) => {
            let visible =
                window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true);
            let _ = app.emit_to(
                "main",
                if visible { "main-shown" } else { "main-hidden" },
                (),
            );
        }
        (OVERLAY, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            dispatch(
                app,
                Control::Window(Action::CloseOverlay, String::new(), false),
            );
        }
        (STAGE, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            dispatch(
                app,
                Control::Window(Action::HideStage, String::new(), false),
            );
        }
        _ => {}
    }
}
