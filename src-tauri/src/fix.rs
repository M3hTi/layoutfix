//! The fix session: read selection → core → replace, on a worker thread, one at a time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use layoutfix_core::layout::{Layout, LayoutPair, FA_LEGACY, FA_STANDARD, PERSIAN_EQUIVALENTS, US};
use layoutfix_core::{english, persian, Engine, Mode, Notice, Options};
use layoutfix_platform::{LayoutInfo, Platform, Replaced};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::i18n::{platform_error, tr};
use crate::settings::{pretty_shortcut, Settings, VariantSetting};

pub struct AppState {
    pub platform: Arc<dyn Platform>,
    pub settings: RwLock<Arc<Settings>>,
    /// Held while the settings change.
    pub saving: Mutex<()>,
    /// The settings window is recording a shortcut; ours are off.
    pub recording: AtomicBool,
    pub enabled: AtomicBool,
    busy: AtomicBool,
}

impl AppState {
    pub fn new(platform: Arc<dyn Platform>, settings: Settings) -> AppState {
        AppState {
            platform,
            settings: RwLock::new(Arc::new(settings)),
            saving: Mutex::new(()),
            recording: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            busy: AtomicBool::new(false),
        }
    }

    /// The settings right now. Take one copy per fix, so a change can't affect a running one.
    pub fn settings(&self) -> Arc<Settings> {
        self.settings.read().unwrap().clone()
    }

    /// Waits (bounded) for an in-flight fix, then lets the platform put the clipboard back.
    pub fn shutdown(&self) {
        let t = Instant::now();
        while self.busy.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        self.platform.shutdown();
    }
}

/// Debug builds (or LAYOUTFIX_LOG=1) only, and never with user text.
macro_rules! debug_log {
    ($($t:tt)*) => {
        if cfg!(debug_assertions) || std::env::var_os("LAYOUTFIX_LOG").is_some() {
            eprintln!("[layoutfix] {}", format!($($t)*));
        }
    };
}
pub(crate) use debug_log;

/// Loads the dictionaries (~140 ms in release) so the first hotkey press doesn't pay for them.
pub fn warm_up() {
    let t = Instant::now();
    english();
    persian();
    debug_log!("dictionaries ready in {:?}", t.elapsed());
}

/// The bundled table for a KLID we ship, for comparison and as the last-resort fallback.
fn bundled(klid: &str) -> Option<&'static str> {
    match klid {
        "00000409" => Some(US),
        "00050429" => Some(FA_STANDARD),
        "00000429" => Some(FA_LEGACY),
        _ => None,
    }
}

/// OS table of an installed layout; logs (debug) how many keys differ from our bundled copy.
fn os_table(p: &dyn Platform, info: &LayoutInfo) -> Option<Layout> {
    let os = p.layout_table(info).ok().flatten()?;
    if let Some(b) = bundled(&info.id).and_then(|t| Layout::parse(&info.id, t).ok()) {
        let differ = os
            .keys
            .iter()
            .filter(|k| {
                b.keys
                    .iter()
                    .find(|x| x.pos == k.pos)
                    .is_none_or(|x| x.levels != k.levels)
            })
            .count();
        if differ > 0 {
            debug_log!(
                "layout {}: {differ} keys differ from the bundled table; using the OS table",
                info.id
            );
        }
    }
    Some(os)
}

/// Picks the layout pair at trigger time (review amendment 5): the foreground window's layout
/// if it is Persian, else the first Persian layout in GetKeyboardLayoutList order. Bundled
/// tables only when no matching layout is installed.
pub fn build_engine(p: &dyn Platform, s: &Settings) -> Engine {
    let installed = p.installed_layouts().unwrap_or_default();
    let current = p.current_layout();
    let pick = |lang: &str| {
        current
            .clone()
            .filter(|l| l.lang == lang)
            .or_else(|| installed.iter().find(|l| l.lang == lang).cloned())
    };
    let fa_info = match s.persian_variant {
        VariantSetting::Auto => pick("fa"),
        VariantSetting::Standard => installed.iter().find(|l| l.id == "00050429").cloned(),
        VariantSetting::Legacy => installed.iter().find(|l| l.id == "00000429").cloned(),
    };
    let fa_fallback = if s.persian_variant == VariantSetting::Legacy {
        ("00000429", FA_LEGACY)
    } else {
        ("00050429", FA_STANDARD)
    };
    let fa = fa_info
        .as_ref()
        .and_then(|i| os_table(p, i))
        .unwrap_or_else(|| Layout::parse(fa_fallback.0, fa_fallback.1).expect("bundled"));
    let en = pick("en")
        .and_then(|i| os_table(p, &i))
        .unwrap_or_else(|| Layout::parse("00000409", US).expect("bundled"));
    debug_log!("engine: {} ↔ {}", en.id, fa.id);
    Engine::new(
        LayoutPair::new(&en, &fa, PERSIAN_EQUIVALENTS),
        [english(), persian()],
        Options {
            convert_digits: s.convert_digits,
            ignored: s.ignored_words.clone(),
            ..Options::default()
        },
    )
}

pub fn notify(app: &AppHandle, body: &str) {
    if let Err(e) = app
        .notification()
        .builder()
        .title("layoutfix")
        .body(body)
        .show()
    {
        debug_log!("notification failed: {e}");
    }
}

/// What a hotkey, tray item or `--trigger` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Fix the selection (smart or force flip).
    Fix(Mode),
    /// Smart-fix the clipboard text in place; no keystrokes.
    Clipboard,
}

/// Starts an action on a worker thread unless disabled or one is already running.
pub fn trigger(app: &AppHandle, action: Action, from_tray: bool) {
    let st = app.state::<AppState>();
    if !st.enabled.load(Ordering::SeqCst) || st.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        let st = app.state::<AppState>();
        let s = st.settings();
        let r = match action {
            Action::Fix(mode) => run(&st, &app, &s, mode, from_tray),
            Action::Clipboard => convert_clipboard(&st, &app, &s),
        };
        if let Err(e) = r {
            notify(&app, &e);
        }
        st.busy.store(false, Ordering::SeqCst);
    });
}

/// Smart mode: clipboard text from terminals is often mixed (`git commit -m "efj nvo,hsj"`), and
/// the explicit-intent fallback still flips single-script text. Replacing the clipboard is the
/// intended result.
fn convert_clipboard(st: &AppState, app: &AppHandle, s: &Settings) -> Result<(), String> {
    let engine = build_engine(st.platform.as_ref(), s);
    let changed = st
        .platform
        .convert_clipboard(&|t| engine.fix(t, Mode::Smart).output)
        .map_err(|e| platform_error(s.language, &e))?;
    if !changed {
        return Err(tr(s.language, "notice.nothingClipboard", &[]));
    }
    if s.notify_on_fix {
        notify(app, &tr(s.language, "notice.clipboard", &[]));
    }
    Ok(())
}

fn run(
    st: &AppState,
    app: &AppHandle,
    s: &Settings,
    mode: Mode,
    from_tray: bool,
) -> Result<(), String> {
    let p = st.platform.as_ref();
    let err = |e| platform_error(s.language, &e);
    if from_tray {
        p.restore_focus().map_err(err)?;
    }
    let target = p.foreground_app().unwrap_or_default();
    if target.is_in(&s.excluded_apps) {
        debug_log!("excluded app: nothing done");
        // A hotkey stays silent; a tray click needs an answer.
        let name = if target.process.is_empty() {
            &target.class
        } else {
            &target.process
        };
        return if from_tray {
            Err(tr(s.language, "notice.excluded", &[("app", name)]))
        } else {
            Ok(())
        };
    }
    if target.elevated {
        return Err(tr(s.language, "notice.elevated", &[]));
    }
    let engine = build_engine(p, s);
    // The session restores the user's clipboard when dropped, on every path below.
    let Some(sel) = p.read_selection().map_err(err)? else {
        return Err(tr(s.language, "notice.noSelection", &[]));
    };
    let fix = engine.fix(sel.text(), mode);
    debug_log!(
        "{mode:?}: {} chars in, changed={}, fallback={}",
        sel.text().chars().count(),
        fix.changed,
        fix.fallback
    );
    if !fix.changed {
        drop(sel);
        if fix.notice == Some(Notice::NothingToFix) {
            let keys = pretty_shortcut(&s.hotkey_flip);
            notify(
                app,
                &tr(s.language, "notice.nothing", &[("shortcut", &keys)]),
            );
        }
        return Ok(());
    }
    match sel.replace(&fix.output, s.inject).map_err(err)? {
        Replaced::CopiedForTerminal => notify(app, &tr(s.language, "notice.terminal", &[])),
        Replaced::InPlace => {
            if s.switch_layout_after_fix {
                if let Some(t) = fix.target {
                    if let Err(e) = p.switch_input_layout(engine.lang(t)) {
                        debug_log!("layout switch failed: {e}");
                    }
                }
            }
            if s.notify_on_fix {
                notify(app, &tr(s.language, "notice.fixed", &[]));
            }
        }
    }
    Ok(())
}
