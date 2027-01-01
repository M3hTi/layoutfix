//! layoutfix tray app: hotkeys (or `layoutfix --trigger smart|flip`) fix the selected text.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fix;
mod hotkeys;
mod i18n;
mod settings;
mod tray;
mod ui;

use std::sync::Arc;

use fix::{notify, trigger, Action, AppState};
use i18n::platform_error;
use layoutfix_core::Mode;
use layoutfix_platform::{Config, Error, Platform};
use tauri::{AppHandle, Manager, RunEvent};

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
fn platform(cfg: Config) -> Result<Arc<dyn Platform>, Error> {
    Ok(Arc::new(layoutfix_platform::WindowsPlatform::new(cfg)?))
}

#[cfg(target_os = "linux")]
fn platform(cfg: Config) -> Result<Arc<dyn Platform>, Error> {
    // Connecting to XWayland would work, but only X11 apps are visible through it.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Err(Error::Os(
            "Wayland sessions aren't supported yet. Log in to an X11 (Xorg) session.".into(),
        ));
    }
    Ok(Arc::new(layoutfix_platform::X11Platform::new(cfg)?))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform(_: Config) -> Result<Arc<dyn Platform>, Error> {
    Err(Error::Unsupported("this system"))
}

/// Started from a menu, nobody sees an error on stderr.
fn cannot_start(app: &AppHandle, why: &str) -> ! {
    eprintln!("layoutfix: {why}");
    notify(app, why);
    // GNOME removes a notification when the app that sent it exits.
    std::thread::sleep(std::time::Duration::from_secs(10));
    std::process::exit(1)
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(action) = trigger_arg(&args) {
                trigger(app, action, false);
            } else if !args.iter().any(|a| a == "--trigger") {
                // Started again: the way to Settings on desktops that hide tray icons.
                ui::open(app);
            }
        }))
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let app = app.handle();
            let settings = ui::load_settings(app);
            let platform = platform(settings.platform_config())
                .unwrap_or_else(|e| cannot_start(app, &platform_error(settings.language, &e)));
            app.manage(AppState::new(platform, settings.clone()));
            hotkeys::init(app)?;
            std::thread::spawn(fix::warm_up);
            tray::build(app, &settings)?;
            for (_, keys, why) in hotkeys::register_missing(app, &settings) {
                let keys = settings::pretty_shortcut(&keys);
                let text = i18n::tr(
                    settings.language,
                    why.message("notice.shortcut", "notice.shortcutFailed"),
                    &[("shortcut", &keys)],
                );
                notify(app, &text);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ui::load,
            ui::save,
            ui::set_autostart,
            ui::preview,
            ui::record_hotkeys
        ])
        .build(tauri::generate_context!())
        .expect("failed to build layoutfix");
    app.run(|app, ev| match ev {
        // Keep running in the tray with no windows.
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
