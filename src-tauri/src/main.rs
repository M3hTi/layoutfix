//! layoutfix tray app: hotkeys (or `layoutfix --trigger smart|flip`) fix the selected text.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fix;
mod settings;

use std::sync::Arc;

use fix::{debug_log, notify, trigger, Action, AppState};
use layoutfix_core::Mode;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// `--trigger smart|flip|clipboard` from a second instance (spec: Wayland fallback, scripting).
fn trigger_arg(args: &[String]) -> Option<Action> {
    let i = args.iter().position(|a| a == "--trigger")?;
    match args.get(i + 1).map(String::as_str) {
        Some("smart") => Some(Action::Fix(Mode::Smart)),
        Some("flip") => Some(Action::Fix(Mode::Flip)),
        Some("clipboard") => Some(Action::Clipboard),
        _ => None,
    }
}

#[cfg(windows)]
fn platform(
    cfg: layoutfix_platform::Config,
) -> Result<Arc<dyn layoutfix_platform::Platform>, String> {
    Ok(Arc::new(
        layoutfix_platform::WindowsPlatform::new(cfg).map_err(|e| e.to_string())?,
    ))
}

#[cfg(target_os = "linux")]
fn platform(
    cfg: layoutfix_platform::Config,
) -> Result<Arc<dyn layoutfix_platform::Platform>, String> {
    // Connecting to XWayland would work, but only X11 apps are visible through it.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Err("Wayland sessions aren't supported yet; log in to an X11 session.".into());
    }
    Ok(Arc::new(
        layoutfix_platform::X11Platform::new(cfg).map_err(|e| e.to_string())?,
    ))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform(
    _: layoutfix_platform::Config,
) -> Result<Arc<dyn layoutfix_platform::Platform>, String> {
    Err("this platform is not supported".into())
}

fn register_hotkeys(app: &AppHandle) {
    let st = app.state::<AppState>();
    let hotkeys = [
        (
            Some(st.settings.hotkey_smart.clone()),
            Action::Fix(Mode::Smart),
        ),
        (
            Some(st.settings.hotkey_flip.clone()),
            Action::Fix(Mode::Flip),
        ),
        (st.settings.hotkey_clipboard.clone(), Action::Clipboard),
    ];
    for (keys, action) in hotkeys.into_iter().filter_map(|(k, a)| Some((k?, a))) {
        let r = app
            .global_shortcut()
            .on_shortcut(keys.as_str(), move |app, _, ev| {
                if ev.state == ShortcutState::Pressed {
                    trigger(app, action, false);
                }
            });
        match r {
            Ok(()) => debug_log!("hotkey {keys} registered"),
            Err(e) => {
                debug_log!("hotkey {keys} failed: {e}");
                notify(
                    app,
                    &format!("Couldn't register {keys} (another app may use it): {e}"),
                );
            }
        }
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let enabled = CheckMenuItem::with_id(app, "enabled", "Enabled", true, true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &enabled,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "fix", "Fix selection", true, None::<&str>)?,
            &MenuItem::with_id(app, "flip", "Force flip", true, None::<&str>)?,
            &MenuItem::with_id(app, "clipboard", "Convert clipboard", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
        ],
    )?;
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("bundled icon"))
        .tooltip("layoutfix — select text, press Ctrl+Alt+Space")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "enabled" => {
                let on = enabled.is_checked().unwrap_or(true);
                app.state::<AppState>()
                    .enabled
                    .store(on, std::sync::atomic::Ordering::SeqCst);
            }
            "fix" => trigger(app, Action::Fix(Mode::Smart), true),
            "flip" => trigger(app, Action::Fix(Mode::Flip), true),
            "clipboard" => trigger(app, Action::Clipboard, true),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(action) = trigger_arg(&args) {
                trigger(app, action, false);
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let settings = settings::Settings::default();
            let platform = platform(settings.platform.clone())?;
            app.manage(AppState::new(platform, settings));
            std::thread::spawn(fix::warm_up);
            build_tray(app.handle())?;
            register_hotkeys(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build layoutfix");
    app.run(|app, ev| match ev {
        // Tray-only: keep running with no windows.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        // Quit mid-fix must not leave a dangling delayed-render clipboard.
        RunEvent::Exit => app.state::<AppState>().shutdown(),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_args() {
        let a = |v: &[&str]| trigger_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            a(&["layoutfix", "--trigger", "smart"]),
            Some(Action::Fix(Mode::Smart))
        );
        assert_eq!(
            a(&["layoutfix", "--trigger", "flip"]),
            Some(Action::Fix(Mode::Flip))
        );
        assert_eq!(
            a(&["layoutfix", "--trigger", "clipboard"]),
            Some(Action::Clipboard)
        );
        assert_eq!(a(&["layoutfix", "--trigger", "nope"]), None);
        assert_eq!(a(&["layoutfix", "--trigger"]), None);
        assert_eq!(a(&["layoutfix"]), None);
    }
}
