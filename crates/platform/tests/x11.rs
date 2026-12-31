//! X11 backend checks against real toolkits. They change the keymap, the clipboard and the focus,
//! so they're ignored by default and meant for the throwaway container in `tests/x11/`:
//!   crates/platform/tests/x11/run.sh
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use layoutfix_core::layout::{Layout, LayoutPair, FA_LEGACY, FA_STANDARD, PERSIAN_EQUIVALENTS, US};
use layoutfix_core::{english, persian, Engine, Mode, Options};
use layoutfix_platform::{
    Config, HotkeyError, InjectMethod, Platform, Replaced, X11Hotkeys, X11Platform,
};

/// One display, one focus, one clipboard: run one test at a time.
static DISPLAY: Mutex<()> = Mutex::new(());

fn display() -> MutexGuard<'static, ()> {
    std::env::set_var("LAYOUTFIX_LOG", "1");
    let guard = DISPLAY.lock().unwrap_or_else(|e| e.into_inner());
    setxkbmap("us,ir", ",");
    guard
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd).args(args).output().expect(cmd);
    assert!(out.status.success(), "{cmd} {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn setxkbmap(layouts: &str, variants: &str) {
    run(
        "setxkbmap",
        &["-model", "pc105", "-layout", layouts, "-variant", variants],
    );
}

fn keys(k: &[&str]) {
    run("xdotool", &[&["key", "--delay", "30"], k].concat());
    sleep(Duration::from_millis(250));
}

fn set_clipboard(target: &str, data: &[u8]) {
    let mut c = Command::new("xclip")
        .args(["-i", "-selection", "clipboard", "-t", target])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(data).unwrap();
    assert!(c.wait().unwrap().success());
}

fn clipboard(target: &str) -> Vec<u8> {
    let args = ["2", "xclip", "-o", "-selection", "clipboard", "-t", target];
    Command::new("timeout").args(args).output().unwrap().stdout
}

fn engine(p: &X11Platform) -> Engine {
    let layouts = p.installed_layouts().unwrap();
    let table = |lang: &str| {
        let info = layouts.iter().find(|l| l.lang == lang).unwrap();
        p.layout_table(info).unwrap().unwrap()
    };
    Engine::new(
        LayoutPair::new(&table("en"), &table("fa"), PERSIAN_EQUIVALENTS),
        [english(), persian()],
        Options::default(),
    )
}

/// tests/x11/app.py: a text field in a real toolkit.
struct App {
    child: Child,
    text: Arc<Mutex<String>>,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl App {
    fn start(kind: &str) -> App {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/x11/app.py");
        let mut child = Command::new("python3")
            .args([script, kind])
            .envs([
                ("GDK_BACKEND", "x11"),
                ("GSK_RENDERER", "cairo"),
                ("QT_QPA_PLATFORM", "xcb"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let text = Arc::new(Mutex::new(String::new()));
        let t = text.clone();
        std::thread::spawn(move || {
            for line in out.lines().map_while(|l| l.ok()) {
                *t.lock().unwrap() = json_string(&line);
            }
        });
        activate("layoutfix-test");
        App { child, text }
    }

    /// Replaces the text and puts the caret at the start, with nothing selected.
    fn set(&mut self, s: &str) {
        let line = format!("{s:?}\n"); // Rust's debug form is valid JSON for these texts
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        self.expect(s);
        keys(&["ctrl+Home"]);
    }

    fn expect(&self, want: &str) {
        let t = Instant::now();
        while *self.text.lock().unwrap() != want && t.elapsed() < Duration::from_secs(2) {
            sleep(Duration::from_millis(10));
        }
        assert_eq!(*self.text.lock().unwrap(), want);
    }
}

fn json_string(line: &str) -> String {
    let mut out = String::new();
    let mut units: Vec<u16> = Vec::new();
    let mut c = line.trim().trim_matches('"').chars();
    while let Some(ch) = c.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match c.next().unwrap() {
            'n' => out.push('\n'),
            'u' => {
                let hex: String = c.by_ref().take(4).collect();
                units.push(u16::from_str_radix(&hex, 16).unwrap());
                if let Ok(s) = String::from_utf16(&units) {
                    out.push_str(&s);
                    units.clear();
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn activate(title: &str) {
    // xdotool gives up when another window closes while it searches.
    let search = format!("until xdotool search --sync --onlyvisible --name {title}; do :; done");
    run("timeout", &["20", "sh", "-c", &search]);
    sleep(Duration::from_millis(700));
    run(
        "timeout",
        &[
            "5",
            "xdotool",
            "search",
            "--name",
            title,
            "windowactivate",
            "--sync",
        ],
    );
    sleep(Duration::from_millis(300));
}

/// (key, level) pairs where two tables differ.
fn differences(a: &Layout, b: &Layout) -> Vec<(String, usize)> {
    let mut v = Vec::new();
    for k in &a.keys {
        let o = b.keys.iter().find(|x| x.pos == k.pos).unwrap();
        for l in 0..2 {
            if k.levels[l] != o.levels[l] {
                v.push((k.pos.clone(), l));
            }
        }
    }
    v.sort();
    v
}

/// The live tables match the bundled ones except where xkb really differs from Windows
/// (docs/research/xkb-ir.md).
#[test]
#[ignore = "changes the keymap; run in tests/x11/"]
fn live_tables_match_bundled() {
    let _d = display();
    setxkbmap("us,ir,ir", ",,winkeys");
    let p = X11Platform::new(Config::default()).unwrap();
    let layouts = p.installed_layouts().unwrap();
    assert_eq!(
        layouts.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["us", "ir", "ir(winkeys)"]
    );
    let expected: [(&str, &[(&str, usize)]); 3] = [
        (US, &[("LSGT", 0), ("LSGT", 1)]),
        (
            FA_STANDARD,
            &[
                ("AB02", 1),
                ("AE04", 1),
                ("LSGT", 0),
                ("LSGT", 1),
                ("TLDE", 1),
            ],
        ),
        (FA_LEGACY, &[("AB05", 1), ("AB06", 1), ("AD04", 1)]),
    ];
    for (info, (bundled, diff)) in layouts.iter().zip(expected) {
        let live = p.layout_table(info).unwrap().unwrap();
        let bundled = Layout::parse("bundled", bundled).unwrap();
        assert_eq!(live.keys.len(), bundled.keys.len(), "{}", info.id);
        let got = differences(&bundled, &live);
        let got: Vec<_> = got.iter().map(|(k, l)| (k.as_str(), *l)).collect();
        assert_eq!(got, diff, "{}", info.id);
    }
}

#[test]
#[ignore = "changes the layout; run in tests/x11/"]
fn switches_layout() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    for lang in ["fa", "en"] {
        p.switch_input_layout(lang).unwrap();
        assert_eq!(p.current_layout().unwrap().lang, lang);
    }
}

fn fixes_text_in(kind: &str) {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let engine = engine(&p);
    let mut app = App::start(kind);
    // The user has just been typing in the wrong layout, so either one can be active.
    for lang in ["en", "fa"] {
        for (method, input, mode, want) in [
            (
                InjectMethod::Paste,
                "من امروز به lnvsi رفتم",
                Mode::Smart,
                "من امروز به مدرسه رفتم",
            ),
            (InjectMethod::Paste, "sghl\nofv", Mode::Flip, "سلام\nخبر"),
            (
                InjectMethod::Type,
                "ld o,hil",
                Mode::Smart,
                "می\u{200C}خواهم",
            ),
            (
                InjectMethod::Type,
                "I said اثممخ to him",
                Mode::Smart,
                "I said hello to him",
            ),
        ] {
            eprintln!("--- {kind}, {lang} active, {method:?}");
            p.switch_input_layout("en").unwrap(); // xdotool needs Latin keys
            set_clipboard("UTF8_STRING", b"KEEP");
            app.set(input);
            keys(&["ctrl+a"]);
            p.switch_input_layout(lang).unwrap();
            let sel = p.read_selection().unwrap().expect("a selection");
            assert_eq!(sel.text(), input);
            let fix = engine.fix(sel.text(), mode);
            assert_eq!(sel.replace(&fix.output, method).unwrap(), Replaced::InPlace);
            app.expect(want);
            assert_eq!(clipboard("UTF8_STRING"), b"KEEP");
        }
    }
    p.switch_input_layout("en").unwrap();

    eprintln!("--- {kind}, part of the text selected");
    app.set("sghl ofv");
    keys(&["shift+Right", "shift+Right", "shift+Right", "shift+Right"]);
    let sel = p.read_selection().unwrap().expect("a selection");
    assert_eq!(sel.text(), "sghl");
    sel.replace("سلام", InjectMethod::Paste).unwrap();
    app.expect("سلام ofv");

    eprintln!("--- {kind}, nothing selected any more");
    app.set("sghl ofv");
    keys(&["ctrl+a"]);
    keys(&["Right"]);
    let sel = p.read_selection().unwrap();
    assert!(sel.is_none(), "deselected text was read as a selection");
    drop(sel);
    app.expect("sghl ofv");
    assert_eq!(clipboard("UTF8_STRING"), b"KEEP");
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn fixes_text_in_gtk3() {
    fixes_text_in("gtk3");
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn fixes_text_in_gtk4() {
    fixes_text_in("gtk4");
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn fixes_text_in_qt6() {
    fixes_text_in("qt6");
}

/// Selected text of another app must never be pasted into the focused one.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn ignores_another_apps_selection() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let mut app = App::start("gtk3");
    app.set("untouched");
    let mut other = Command::new("sh")
        .args(["-c", "printf sghl | xclip -i -quiet -selection primary"])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    sleep(Duration::from_millis(400));
    assert!(p.read_selection().unwrap().is_none());
    let _ = other.kill();
    let _ = other.wait();
}

/// Clipboard managers take the clipboard on their own initiative, for example to refill it.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn ignores_a_clipboard_manager() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let mut app = App::start("gtk3");
    app.set("untouched");
    set_clipboard("UTF8_STRING", b"KEEP");
    let manager = std::thread::spawn(|| {
        for _ in 0..8 {
            sleep(Duration::from_millis(50));
            set_clipboard("UTF8_STRING", b"KEEP");
        }
    });
    assert!(p.read_selection().unwrap().is_none());
    manager.join().unwrap();
    assert_eq!(clipboard("UTF8_STRING"), b"KEEP");
}

/// The settings window changes the configuration while the app runs.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn new_settings_apply_to_the_next_read() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let mut app = App::start("gtk3");
    app.set("sghl");
    set_clipboard("UTF8_STRING", b"KEEP");
    let last = p.last_app().expect("the test app was active");
    assert_eq!(last, p.foreground_app().unwrap());
    assert!(!last.process.is_empty());

    let mut cfg = Config::default();
    cfg.terminals.push(last.process);
    p.configure(cfg);
    // Read with Ctrl+C, this would be "sghl". Text selected by a script isn't in PRIMARY, so the
    // terminal path has nothing to read.
    let Err(e) = p.read_selection() else {
        panic!("the app wasn't treated as a terminal");
    };
    assert!(e.to_string().contains("Select the text"), "{e}");
    assert_eq!(clipboard("UTF8_STRING"), b"KEEP");
}

/// No key types a Latin letter then, so Ctrl+C and Ctrl+V can't be sent.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn fixes_text_with_only_a_persian_layout() {
    let _d = display();
    for kind in ["gtk3", "gtk4", "qt6"] {
        for method in [InjectMethod::Paste, InjectMethod::Type] {
            eprintln!("--- {kind}, {method:?}");
            setxkbmap("us,ir", ",");
            let mut app = App::start(kind);
            set_clipboard("UTF8_STRING", b"KEEP");
            app.set("sghl");
            keys(&["ctrl+a"]);
            setxkbmap("ir", "");
            sleep(Duration::from_millis(300));
            let keymap = keysyms();
            let p = X11Platform::new(Config::default()).unwrap();
            let sel = p.read_selection().unwrap().expect("a selection");
            assert_eq!(sel.text(), "sghl");
            sel.replace("سلام", method).unwrap();
            app.expect("سلام");
            assert_eq!(clipboard("UTF8_STRING"), b"KEEP");
            assert_eq!(keysyms(), keymap, "keymap not restored");
        }
    }
}

fn keysyms() -> Vec<u32> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    let (conn, _) = x11rb::connect(None).unwrap();
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).unwrap();
    let mut syms = map.reply().unwrap().keysyms;
    syms.retain(|s| *s != 0);
    syms
}

const K: &str = "45"; // the physical K key

fn press(hotkey: &str) {
    run("xdotool", &["key", "--delay", "30", hotkey]);
    sleep(Duration::from_millis(100));
}

/// A registered hotkey and how often it ran.
fn counted(h: &X11Hotkeys, keys: &str) -> Arc<AtomicUsize> {
    let n = Arc::new(AtomicUsize::new(0));
    let m = n.clone();
    h.register(keys, move || {
        m.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap_or_else(|e| panic!("{keys}: {e:?}"));
    assert!(h.is_registered(keys));
    n
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn hotkeys_work_with_any_layout() {
    let _d = display();
    let h = X11Hotkeys::new().unwrap();
    for (layouts, variants) in [
        ("us,ir", ","),
        ("ir", ""),
        ("ir", "winkeys"),
        ("us", "dvorak"),
    ] {
        eprintln!("--- {layouts} {variants}");
        setxkbmap(layouts, variants);
        let n = counted(&h, "control+alt+KeyK");
        let ran = || n.swap(0, Ordering::SeqCst);
        press(&format!("ctrl+alt+{K}"));
        assert_eq!(ran(), 1);
        press(&format!("ctrl+{K}"));
        press(&format!("ctrl+alt+shift+{K}"));
        assert_eq!(ran(), 0, "ran with other modifiers");
        for lock in ["Num_Lock", "Caps_Lock"] {
            press(lock);
            press(&format!("ctrl+alt+{K}"));
            press(lock);
            assert_eq!(ran(), 1, "{lock} on");
        }
        h.unregister("control+alt+KeyK");
        press(&format!("ctrl+alt+{K}"));
        assert_eq!(ran(), 0, "still active");
    }
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn held_hotkey_runs_once() {
    let _d = display();
    let h = X11Hotkeys::new().unwrap();
    let n = counted(&h, "control+alt+KeyK");
    run(
        "xdotool",
        &["keydown", "ctrl", "keydown", "alt", "keydown", K],
    );
    sleep(Duration::from_millis(1200)); // key repeat starts after 660 ms
    run("xdotool", &["keyup", K, "keyup", "alt", "keyup", "ctrl"]);
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

/// The layout can change while the app runs, and the hotkey must still be released later.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn hotkeys_survive_a_layout_change() {
    let _d = display();
    let h = X11Hotkeys::new().unwrap();
    let n = counted(&h, "control+alt+KeyK");
    setxkbmap("ir", "");
    press(&format!("ctrl+alt+{K}"));
    assert_eq!(n.load(Ordering::SeqCst), 1);
    h.unregister_all();
    assert!(!h.is_registered("control+alt+KeyK"));
    let other = X11Hotkeys::new().unwrap();
    counted(&other, "control+alt+KeyK");
}

#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn refused_hotkeys_say_why() {
    let _d = display();
    setxkbmap("ir", "");
    let (h, other) = (X11Hotkeys::new().unwrap(), X11Hotkeys::new().unwrap());
    let n = counted(&other, "control+alt+KeyK");
    assert_eq!(
        h.register("control+alt+KeyK", || ()),
        Err(HotkeyError::Taken)
    );
    assert!(!h.is_registered("control+alt+KeyK"));
    press(&format!("ctrl+alt+{K}"));
    assert_eq!(n.load(Ordering::SeqCst), 1, "the other program lost it");
    let e = h.register("control+alt+NumpadEqual1", || ());
    assert!(matches!(e, Err(HotkeyError::Failed(_))), "{e:?}");
}

/// xterm: read from PRIMARY, result on the clipboard, nothing typed into the terminal.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn terminals_get_no_keystrokes() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    // `cat` exits on Ctrl+C and records anything typed or pasted.
    let log = std::env::temp_dir().join("layoutfix-xterm.log");
    let cmd = format!(
        "printf 'sghl\\n'; stty -echo -icanon; cat > {}",
        log.display()
    );
    let mut term = Command::new("xterm")
        .args(["-T", "layoutfix-test", "-e", "sh", "-c", &cmd])
        .spawn()
        .unwrap();
    activate("layoutfix-test");
    set_clipboard("UTF8_STRING", b"KEEP");
    let Err(e) = p.read_selection() else {
        panic!("read a selection in a terminal with nothing selected");
    };
    assert!(e.to_string().contains("Select the text"), "{e}");
    assert_eq!(clipboard("UTF8_STRING"), b"KEEP");

    // Double-click the word on the first line.
    let id = run("xdotool", &["getactivewindow"]);
    run("xdotool", &["mousemove", "--window", id.trim(), "14", "9"]);
    run("xdotool", &["click", "--repeat", "2", "--delay", "60", "1"]);
    sleep(Duration::from_millis(400));
    let sel = p.read_selection().unwrap().expect("a selection");
    assert_eq!(sel.text(), "sghl");
    assert_eq!(
        sel.replace("سلام", InjectMethod::Paste).unwrap(),
        Replaced::CopiedForTerminal
    );
    assert_eq!(clipboard("UTF8_STRING"), "سلام".as_bytes());
    assert_eq!(
        term.try_wait().unwrap(),
        None,
        "the terminal's program was killed"
    );
    assert_eq!(
        std::fs::read(&log).unwrap(),
        b"",
        "something was typed into the terminal"
    );
    let _ = term.kill();
    let _ = term.wait();
}

/// Restoring keeps non-text content byte for byte, including transfers big enough for INCR.
#[test]
#[ignore = "needs a display of its own; run in tests/x11/"]
fn restores_a_large_image() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let mut app = App::start("gtk3");
    app.set("sghl");
    keys(&["ctrl+a"]);
    let image: Vec<u8> = (0..5_000_000u32).map(|i| (i % 251) as u8).collect();
    set_clipboard("image/png", &image);
    let sel = p.read_selection().unwrap().expect("a selection");
    sel.replace("سلام", InjectMethod::Paste).unwrap();
    app.expect("سلام");
    assert!(clipboard("image/png") == image, "the image changed");
}

#[test]
#[ignore = "changes the clipboard; run in tests/x11/"]
fn converts_the_clipboard() {
    let _d = display();
    let p = X11Platform::new(Config::default()).unwrap();
    let engine = engine(&p);
    let convert = |t: &str| engine.fix(t, Mode::Smart).output;
    set_clipboard("UTF8_STRING", "git commit -m \"efj nvo,hsj\"".as_bytes());
    assert!(p.convert_clipboard(&convert).unwrap());
    assert_eq!(
        clipboard("UTF8_STRING"),
        "git commit -m \"ثبت درخواست\"".as_bytes()
    );
    assert!(!p.convert_clipboard(&|t| t.to_string()).unwrap());
}
