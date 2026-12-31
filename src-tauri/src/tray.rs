//! Tray icon and menu.

use std::sync::atomic::Ordering;

use layoutfix_core::Mode;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::fix::{trigger, Action, AppState};
use crate::i18n::tr;
use crate::settings::{pretty_shortcut, Settings};
use crate::ui;

pub struct Tray {
    icon: TrayIcon,
    enabled: CheckMenuItem<Wry>,
    /// Their ids are the locale keys without `tray.`.
    items: Vec<MenuItem<Wry>>,
}

pub fn build(app: &AppHandle, s: &Settings) -> tauri::Result<()> {
    let enabled = CheckMenuItem::with_id(app, "enabled", "", true, true, None::<&str>)?;
    let items = ["fix", "flip", "clipboard", "settings", "quit"]
        .map(|id| MenuItem::with_id(app, id, "", true, None::<&str>))
        .into_iter()
        .collect::<tauri::Result<Vec<_>>>()?;
    let line = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &enabled,
            &line()?,
            &items[0],
            &items[1],
            &items[2],
            &line()?,
            &items[3],
            &items[4],
        ],
    )?;
    let check = enabled.clone();
    let icon = TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("bundled icon"))
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "enabled" => {
                let on = check.is_checked().unwrap_or(true);
                app.state::<AppState>().enabled.store(on, Ordering::SeqCst);
            }
            "fix" => trigger(app, Action::Fix(Mode::Smart), true),
            "flip" => trigger(app, Action::Fix(Mode::Flip), true),
            "clipboard" => trigger(app, Action::Clipboard, true),
            "settings" => ui::open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(Tray {
        icon,
        enabled,
        items,
    });
    update(app, s);
    Ok(())
}

/// Shows the menu and tooltip in the chosen language.
pub fn update(app: &AppHandle, s: &Settings) {
    let tray = app.state::<Tray>();
    let _ = tray.enabled.set_text(tr(s.language, "tray.enabled", &[]));
    for item in &tray.items {
        let key = format!("tray.{}", item.id().as_ref());
        let _ = item.set_text(tr(s.language, &key, &[]));
    }
    let shortcut = pretty_shortcut(&s.hotkey_smart);
    let _ = tray.icon.set_tooltip(Some(tr(
        s.language,
        "tray.tooltip",
        &[("shortcut", &shortcut)],
    )));
}
