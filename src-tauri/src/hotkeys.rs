//! Registers the global shortcuts and changes them while the app runs.

use std::sync::atomic::Ordering;

use layoutfix_core::Mode;
use tauri::{AppHandle, Manager};

use crate::fix::{debug_log, trigger, Action, AppState};
use crate::settings::{Errors, Settings};

/// Setting name, its shortcut and what it does.
fn all(s: &Settings) -> [(&'static str, Option<&str>, Action); 3] {
    [
        (
            "hotkeySmart",
            Some(&s.hotkey_smart),
            Action::Fix(Mode::Smart),
        ),
        ("hotkeyFlip", Some(&s.hotkey_flip), Action::Fix(Mode::Flip)),
        (
            "hotkeyClipboard",
            s.hotkey_clipboard.as_deref(),
            Action::Clipboard,
        ),
    ]
}

/// Why a shortcut can't be registered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refused {
    /// Another program has it.
    Taken,
    /// The system or the keyboard can't do it.
    Failed,
}

impl Refused {
    /// Picks the message for this reason.
    pub fn message(self, taken: &'static str, failed: &'static str) -> &'static str {
        match self {
            Refused::Taken => taken,
            Refused::Failed => failed,
        }
    }
}

fn register(app: &AppHandle, keys: &str, action: Action) -> Result<(), Refused> {
    let r = os::register(app, keys, action);
    match &r {
        Ok(()) => debug_log!("hotkey {keys} registered"),
        Err((why, e)) => debug_log!("hotkey {keys} {why:?}: {e}"),
    }
    r.map_err(|(why, _)| why)
}

#[cfg(not(target_os = "linux"))]
mod os {
    use super::*;
    use tauri_plugin_global_shortcut::{Builder, GlobalShortcutExt, ShortcutState};

    pub fn init(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        Ok(app.plugin(Builder::new().build())?)
    }

    pub fn register(app: &AppHandle, keys: &str, action: Action) -> Result<(), (Refused, String)> {
        app.global_shortcut()
            .on_shortcut(keys, move |app, _, ev| {
                if ev.state == ShortcutState::Pressed {
                    trigger(app, action, false);
                }
            })
            .map_err(|e| (refusal(&e.to_string()), e.to_string()))
    }

    /// The plugin only passes the reason on as text.
    pub fn refusal(error: &str) -> Refused {
        if error.contains("already registered") {
            Refused::Taken
        } else {
            Refused::Failed
        }
    }

    pub fn is_active(app: &AppHandle, keys: &str) -> bool {
        app.global_shortcut().is_registered(keys)
    }

    pub fn unregister(app: &AppHandle, keys: &str) {
        let _ = app.global_shortcut().unregister(keys);
    }

    pub fn unregister_all(app: &AppHandle) {
        let _ = app.global_shortcut().unregister_all();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_a_shortcut_in_use_blames_another_app() {
            use tauri_plugin_global_shortcut::Error;
            let why = |s: &str| refusal(&Error::GlobalHotkey(s.into()).to_string());
            assert_eq!(
                why("HotKey already registered: HotKey { .. }"),
                Refused::Taken
            );
            assert_eq!(
                why("Unable to register hotkey: Unknown VKCode for F24"),
                Refused::Failed
            );
        }
    }
}

/// X11 needs its own, see `X11Hotkeys`. The plugin's parser is still what reads the settings.
#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use layoutfix_platform::{HotkeyError, X11Hotkeys};
    use tauri_plugin_global_shortcut::Shortcut;

    pub fn init(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        app.manage(X11Hotkeys::new()?);
        Ok(())
    }

    /// One spelling per shortcut: `ctrl+alt+space` → `control+alt+Space`.
    fn spelled(keys: &str) -> String {
        keys.parse::<Shortcut>()
            .map_or(keys.into(), |k| k.into_string())
    }

    pub fn register(app: &AppHandle, keys: &str, action: Action) -> Result<(), (Refused, String)> {
        let handle = app.clone();
        app.state::<X11Hotkeys>()
            .register(&spelled(keys), move || trigger(&handle, action, false))
            .map_err(|e| match e {
                HotkeyError::Taken => (Refused::Taken, String::new()),
                HotkeyError::Failed(e) => (Refused::Failed, e),
            })
    }

    pub fn is_active(app: &AppHandle, keys: &str) -> bool {
        app.state::<X11Hotkeys>().is_registered(&spelled(keys))
    }

    pub fn unregister(app: &AppHandle, keys: &str) {
        app.state::<X11Hotkeys>().unregister(&spelled(keys));
    }

    pub fn unregister_all(app: &AppHandle) {
        app.state::<X11Hotkeys>().unregister_all();
    }
}

pub use os::init;

/// Registers every shortcut that isn't active yet; returns the ones that still aren't.
pub fn register_missing(app: &AppHandle, s: &Settings) -> Vec<(&'static str, String, Refused)> {
    all(s)
        .into_iter()
        .filter_map(|(name, keys, action)| Some((name, keys?, action)))
        .filter(|(_, keys, _)| !os::is_active(app, keys))
        .filter_map(|(name, keys, action)| {
            let why = register(app, keys, action).err()?;
            Some((name, keys.to_string(), why))
        })
        .collect()
}

/// Moves from the shortcuts in `old` to those in `new`. One that can't be registered goes back to
/// the old one, in `new` as well.
pub fn change(app: &AppHandle, old: &Settings, new: &mut Settings, errors: &mut Errors) {
    let wanted = new.clone();
    let changed = || {
        all(old)
            .into_iter()
            .zip(all(&wanted))
            .filter(|((_, a, _), (_, b, _))| a != b)
    };
    // All old ones first, so two actions can swap shortcuts.
    for ((_, keys, _), _) in changed() {
        if let Some(keys) = keys.filter(|k| os::is_active(app, k)) {
            os::unregister(app, keys);
        }
    }
    for ((name, before, action), (_, keys, _)) in changed() {
        let Some(Err(why)) = keys.map(|k| register(app, k, action)) else {
            continue;
        };
        let error = why.message("error.shortcutTaken", "error.shortcutFailed");
        errors.insert(name.into(), error.into());
        match name {
            "hotkeySmart" => new.hotkey_smart = old.hotkey_smart.clone(),
            "hotkeyFlip" => new.hotkey_flip = old.hotkey_flip.clone(),
            _ => new.hotkey_clipboard = old.hotkey_clipboard.clone(),
        }
        if let Some(k) = before {
            let _ = register(app, k, action);
        }
    }
}

/// Turns our shortcuts off while the settings window records a new one, so pressing the current
/// one is recorded instead of running a fix.
pub fn pause(app: &AppHandle) {
    app.state::<AppState>()
        .recording
        .store(true, Ordering::SeqCst);
    os::unregister_all(app);
}

pub fn resume(app: &AppHandle) {
    let st = app.state::<AppState>();
    if st.recording.swap(false, Ordering::SeqCst) {
        register_missing(app, &st.settings());
    }
}
