//! The settings window and the commands it may call. Rust checks, applies and stores every change;
//! the window only shows the state it gets back.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use layoutfix_core::{Decision, Kind, Mode};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_store::StoreExt;

use crate::fix::{build_engine, debug_log, notify, AppState};
use crate::i18n::tr;
use crate::settings::{set_aside_if_damaged, Errors, Settings};
use crate::{hotkeys, tray};

const FILE: &str = "settings.json";
const WINDOW: &str = "settings";

/// Reads the settings file. Must run once, before anything else uses the store.
pub fn load_settings(app: &AppHandle) -> Settings {
    let damaged = tauri_plugin_store::resolve_store_path(app, FILE)
        .is_ok_and(|path| set_aside_if_damaged(&path));
    let settings = match app.store_builder(FILE).disable_auto_save().build() {
        Ok(store) => Settings::from_map(&store.entries().into_iter().collect()),
        Err(e) => {
            debug_log!("settings: {e}");
            Settings::default()
        }
    };
    if damaged {
        notify(app, &tr(settings.language, "notice.damaged", &[]));
    }
    settings
}

fn store(app: &AppHandle, s: &Settings) -> Result<(), String> {
    let store = app.get_store(FILE).ok_or("the store isn't open")?;
    for (name, value) in s.to_map() {
        store.set(name, value);
    }
    store.save().map_err(|e| e.to_string())
}

/// Shows the settings window. On its own thread: creating a window inside an event handler
/// deadlocks on Windows.
pub fn open(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(w) = app.get_webview_window(WINDOW) {
            let _ = w.unminimize();
            let _ = w.set_focus();
            return;
        }
        let lang = app.state::<AppState>().settings().language;
        let window = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::default())
            .title(tr(lang, "window.title", &[]))
            .inner_size(760.0, 560.0)
            .min_inner_size(640.0, 480.0)
            .build();
        match window {
            Ok(w) => {
                w.on_window_event(move |ev| {
                    if matches!(ev, WindowEvent::Destroyed) {
                        hotkeys::resume(&app);
                    }
                });
            }
            Err(e) => debug_log!("settings window: {e}"),
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    settings: Settings,
    errors: Errors,
    /// None: can't be changed (development build).
    autostart: Option<bool>,
    builtin_terminals: Vec<String>,
    last_app: Option<String>,
    version: String,
    linux: bool,
}

fn state(app: &AppHandle, mut errors: Errors) -> State {
    let st = app.state::<AppState>();
    let settings = st.settings();
    if !st.recording.load(Ordering::SeqCst) {
        for (name, _, why) in hotkeys::register_missing(app, &settings) {
            errors.entry(name.into()).or_insert(
                why.message("error.shortcutInactive", "error.shortcutFailed")
                    .into(),
            );
        }
    }
    State {
        settings: (*settings).clone(),
        errors,
        autostart: autostart_allowed().then(|| app.autolaunch().is_enabled().unwrap_or(false)),
        builtin_terminals: layoutfix_platform::Config::default().terminals,
        last_app: st
            .platform
            .last_app()
            .map(|a| {
                if a.process.is_empty() {
                    a.class.to_lowercase()
                } else {
                    a.process
                }
            })
            .filter(|n| !n.is_empty()),
        version: app.package_info().version.to_string(),
        linux: cfg!(target_os = "linux"),
    }
}

/// A development build would register a temporary program.
fn autostart_allowed() -> bool {
    !cfg!(debug_assertions)
}

#[tauri::command(async)]
pub fn load(app: AppHandle) -> State {
    state(&app, Errors::new())
}

#[tauri::command(async)]
pub fn save(app: AppHandle, settings: Settings) -> State {
    let st = app.state::<AppState>();
    let _one_at_a_time = st.saving.lock().unwrap();
    let old = st.settings();
    let (mut new, mut errors) = settings.checked(&old);
    hotkeys::change(&app, &old, &mut new, &mut errors);
    st.platform.configure(new.platform_config());
    *st.settings.write().unwrap() = Arc::new(new.clone());
    tray::update(&app, &new);
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.set_title(&tr(new.language, "window.title", &[]));
    }
    if let Err(e) = store(&app, &new) {
        debug_log!("settings not saved: {e}");
        errors.insert("file".into(), "error.file".into());
    }
    state(&app, errors)
}

#[tauri::command(async)]
pub fn set_autostart(app: AppHandle, on: bool) -> State {
    let mut errors = Errors::new();
    if autostart_allowed() {
        let auto = app.autolaunch();
        if let Err(e) = if on { auto.enable() } else { auto.disable() } {
            debug_log!("autostart: {e}");
            errors.insert("autostart".into(), "error.autostart".into());
        }
    }
    state(&app, errors)
}

#[tauri::command(async)]
pub fn record_hotkeys(app: AppHandle, on: bool) {
    if on {
        hotkeys::pause(&app);
    } else {
        hotkeys::resume(&app);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    output: String,
    changed: bool,
    tokens: Vec<Token>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    text: String,
    candidate: String,
    /// Locale key.
    reason: &'static str,
    scores: Option<[f32; 2]>,
}

fn reason(kind: Kind, d: Decision) -> &'static str {
    match (kind, d) {
        (Kind::Protected, _) => "reason.protected",
        (_, Decision::Flip) => "reason.flip",
        (_, Decision::Context) => "reason.context",
        (_, Decision::Segment) => "reason.segment",
        (_, Decision::Keep) => "reason.keep",
        (_, Decision::Unsure) => "reason.unsure",
        (_, Decision::Neutral) => "reason.neutral",
        (_, Decision::Forced) => "reason.forced",
    }
}

/// The Test box. The text is never stored or logged, not even in an error.
#[tauri::command(async)]
pub fn preview(app: AppHandle, text: String, flip: bool) -> Preview {
    let st = app.state::<AppState>();
    let engine = build_engine(st.platform.as_ref(), &st.settings());
    let fix = engine.fix(&text, if flip { Mode::Flip } else { Mode::Smart });
    Preview {
        output: fix.output,
        changed: fix.changed,
        tokens: fix
            .tokens
            .into_iter()
            .filter(|t| t.kind != Kind::Space)
            .map(|t| Token {
                reason: reason(t.kind, t.decision),
                scores: t
                    .original
                    .as_ref()
                    .zip(t.converted.as_ref())
                    .map(|(a, b)| [a.value, b.value]),
                text: t.text,
                candidate: t.candidate,
            })
            .collect(),
    }
}
