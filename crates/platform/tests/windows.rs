//! Windows backend checks.
//!
//! `runtime_tables_match_bundled` runs anywhere. `end_to_end_in_own_window` needs an interactive
//! desktop. It starts a helper process (this binary, running `e2e_helper_window`) that owns the
//! target window (a RichEdit, which has UIA TextPattern, and a plain EDIT, which doesn't), and injects keys **only while that window is in the foreground** with focus in
//! the case's control. Every case asserts which read path ran (UIA or Ctrl+C) and the final text. Terminal cases assert zero injected keystrokes with a
//! low-level keyboard hook. The terminal case leaves its result on the clipboard by
//! design; the test then writes your previous clipboard *text* back (images etc. aren't kept):
//!   cargo test -p layoutfix-platform --test windows -- --ignored --nocapture
#![cfg(windows)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use layoutfix_core::layout::{Layout, LayoutPair, FA_LEGACY, FA_STANDARD, PERSIAN_EQUIVALENTS, US};
use layoutfix_core::{english, persian, Engine, Mode, Options};
use layoutfix_platform::{
    Config, InjectMethod, Platform, Replaced, SelectionSession, WindowsPlatform,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

#[test]
fn runtime_tables_match_bundled() {
    let p = WindowsPlatform::new(Config::default()).unwrap();
    let installed = p.installed_layouts().unwrap();
    eprintln!(
        "installed: {:?}",
        installed
            .iter()
            .map(|l| (&l.id, &l.lang))
            .collect::<Vec<_>>()
    );
    let mut checked = 0;
    for info in &installed {
        let bundled = match info.id.as_str() {
            "00000409" => US,
            "00000429" => FA_LEGACY,
            "00050429" => FA_STANDARD,
            _ => continue,
        };
        let os = p.layout_table(info).unwrap().unwrap();
        let bundled = Layout::parse(&info.id, bundled).unwrap();
        for k in &bundled.keys {
            let o = os
                .keys
                .iter()
                .find(|x| x.pos == k.pos)
                .unwrap_or_else(|| panic!("{} missing {}", info.id, k.pos));
            assert_eq!(o.levels, k.levels, "{} key {}", info.id, k.pos);
        }
        checked += 1;
    }
    assert!(checked > 0, "no known layout installed to compare");
}

// ---------------------------------------------------------------- end to end

/// winuser.h EM_SETSEL (avoids pulling the Win32_UI_Controls feature for one constant).
const EM_SETSEL: u32 = 0x00B1;

/// In the helper process: the control that should get focus on activation (raw HWND).
static TARGET: AtomicUsize = AtomicUsize::new(0);

/// Posted by `ensure_front` with the target control in wParam, so the helper's own thread moves
/// focus there (`SetFocus` only works for windows of the calling thread).
const WM_APP_FOCUS_TARGET: u32 = WM_APP + 1;

/// Runs on the helper's window thread. A plain top-level window keeps focus on itself when
/// activated, so activation, WM_SETFOCUS and our request all forward focus to the target control.
unsafe extern "system" fn parent_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_APP_FOCUS_TARGET {
        TARGET.store(wp.0, Ordering::SeqCst);
    }
    let target = TARGET.load(Ordering::SeqCst);
    let active = msg == WM_ACTIVATE && (wp.0 & 0xFFFF) as u32 != WA_INACTIVE;
    if target != 0 && (msg == WM_SETFOCUS || msg == WM_APP_FOCUS_TARGET || active) {
        let _ = unsafe { SetFocus(Some(HWND(target as *mut _))) };
        return LRESULT(0);
    }
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// The target app: a separate process, so requester/UIA/focus checks are cross-process like
/// real apps. Run by `end_to_end_in_own_window`; does nothing unless LAYOUTFIX_E2E_HELPER is set.
#[test]
#[ignore = "helper process for end_to_end_in_own_window"]
fn e2e_helper_window() {
    if std::env::var_os("LAYOUTFIX_E2E_HELPER").is_none() {
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null()).unwrap();
        LoadLibraryW(w!("msftedit.dll")).expect("msftedit.dll (RichEdit 5.0)");
        let class = w!("layoutfix_e2e");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(parent_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("layoutfix e2e test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            200,
            200,
            600,
            300,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap();
        let style = WINDOW_STYLE(
            (WS_CHILD | WS_VISIBLE | WS_BORDER).0 | (ES_MULTILINE as u32) | (ES_AUTOVSCROLL as u32),
        );
        let child = |class: PCWSTR, y: i32| {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                style,
                10,
                y,
                560,
                110,
                Some(parent),
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap()
        };
        let rich = child(w!("RICHEDIT50W"), 10);
        let plain = child(w!("EDIT"), 130);
        TARGET.store(rich.0 as usize, Ordering::SeqCst);
        // If the parent was activated at creation, its WM_SETFOCUS came before the controls existed.
        let _ = SetFocus(Some(rich));
        println!(
            "E2E_HWNDS {} {} {}",
            parent.0 as usize, rich.0 as usize, plain.0 as usize
        );
        use std::io::Write;
        std::io::stdout().flush().unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

struct TestWindow {
    parent: HWND,
    /// RICHEDIT50W (msftedit.dll): implements UIA TextPattern natively.
    rich: HWND,
    /// Plain Win32 EDIT: no TextPattern, so reads take the Ctrl+C fallback.
    plain: HWND,
    /// Helper process owning the window; killed on drop (also when the test panics).
    child: std::process::Child,
    pid: u32,
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts the helper process (this test binary, running only `e2e_helper_window`) and reads its
/// window handles from stdout.
fn spawn_window() -> TestWindow {
    use std::io::BufRead;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "e2e_helper_window",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LAYOUTFIX_E2E_HELPER", "1")
        .env_remove("LAYOUTFIX_LOG")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start helper process");
    let out = child.stdout.take().unwrap();
    // libtest prints "test e2e_helper_window ... " on the same line first: match anywhere.
    let line = std::io::BufReader::new(out)
        .lines()
        .map_while(|l| l.ok())
        .find_map(|l| l.split_once("E2E_HWNDS ").map(|(_, rest)| rest.to_string()))
        .expect("helper process printed no window handles");
    let h: Vec<usize> = line
        .split_whitespace()
        .map(|x| x.parse().unwrap())
        .collect();
    let pid = child.id();
    eprintln!("helper process {pid}: window {:#x}", h[0]);
    TestWindow {
        parent: HWND(h[0] as *mut _),
        rich: HWND(h[1] as *mut _),
        plain: HWND(h[2] as *mut _),
        child,
        pid,
    }
}

fn set_text_and_select(edit: HWND, s: &str) {
    let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(w.as_ptr() as isize)));
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

fn set_text_and_select_none(edit: HWND, s: &str) {
    set_text_and_select(edit, s);
    unsafe { SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0))) };
}

fn get_text(edit: HWND) -> String {
    let mut buf = vec![0u16; 4096];
    let n = unsafe {
        SendMessageW(
            edit,
            WM_GETTEXT,
            Some(WPARAM(buf.len())),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
    };
    String::from_utf16_lossy(&buf[..n.0 as usize])
}

/// Line endings differ: EDIT uses \r\n, RichEdit uses \r.
fn norm(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Tries to bring our window to the front: plain SetForegroundWindow, then with our input
/// attached to the current foreground thread (foreground lock: this test is a grandchild of the
/// shell, so Windows may refuse, and it varies run to run).
fn try_bring_to_front(parent: HWND) -> bool {
    for _ in 0..10 {
        if unsafe { GetForegroundWindow() } == parent {
            return true;
        }
        unsafe {
            let fg = GetForegroundWindow();
            let fg_tid = GetWindowThreadProcessId(fg, None);
            let me = GetCurrentThreadId();
            let attached =
                fg_tid != 0 && fg_tid != me && AttachThreadInput(me, fg_tid, true).as_bool();
            let _ = SetForegroundWindow(parent);
            let _ = BringWindowToTop(parent);
            if attached {
                let _ = AttachThreadInput(me, fg_tid, false);
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    let fg = unsafe { GetForegroundWindow() };
    fg == parent
}

/// Guard, run before every read and replace: never inject unless our window is in front with
/// keyboard focus in `target`. If Windows refuses to bring it forward, asks for a click (a real
/// click legitimately grants foreground) and waits up to 30 s. Then re-applies the case's
/// selection, since a click inside a control moves the caret.
fn ensure_front(win: &TestWindow, target: HWND, select_all: bool) {
    if !try_bring_to_front(win.parent) {
        eprintln!(">>> Click the 'layoutfix e2e test' window to continue (waiting 30 s)");
        let t = Instant::now();
        while unsafe { GetForegroundWindow() } != win.parent {
            if t.elapsed() > Duration::from_secs(30) {
                let fg = WindowsPlatform::new(Config::default())
                    .ok()
                    .and_then(|p| p.foreground_app());
                panic!(
                    "test window never came to the foreground; foreground is {:?}; aborting before injecting any keys",
                    fg.map(|a| (a.process, a.class))
                );
            }
            thread::sleep(Duration::from_millis(100));
        }
        eprintln!(">>> got the foreground, continuing");
    }
    // Ask the helper's window thread to focus the target (SetFocus is per-thread), then wait.
    let _ = unsafe {
        PostMessageW(
            Some(win.parent),
            WM_APP_FOCUS_TARGET,
            WPARAM(target.0 as usize),
            LPARAM(0),
        )
    };
    let tid = unsafe { GetWindowThreadProcessId(win.parent, None) };
    let mut gti = GUITHREADINFO::default();
    for _ in 0..40 {
        gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok() && gti.hwndFocus == target {
            let sel_end = if select_all { -1 } else { 0 };
            unsafe { SendMessageW(target, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(sel_end))) };
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!(
        "test window is in front but keyboard focus never reached the target control (focus {:#x}, target {:#x}, active {:#x}); aborting before injecting any keys",
        gti.hwndFocus.0 as usize,
        target.0 as usize,
        gti.hwndActive.0 as usize
    );
}

/// Read-only peek at the user's clipboard text (CF_UNICODETEXT), to prove it's restored.
fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let r = GetClipboardData(13).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(g) / 2);
            let s =
                String::from_utf16_lossy(&v[..v.iter().position(|&c| c == 0).unwrap_or(v.len())]);
            let _ = GlobalUnlock(g);
            Some(s)
        });
        let _ = CloseClipboard();
        r
    }
}

/// Writes plain text to the clipboard (only to put the user's text back after the terminal case).
fn set_clipboard_text(text: Option<&str>) {
    unsafe {
        OpenClipboard(None).unwrap();
        let _ = EmptyClipboard();
        if let Some(t) = text {
            let w: Vec<u16> = t.encode_utf16().chain([0]).collect();
            let g = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).unwrap();
            std::ptr::copy_nonoverlapping(w.as_ptr(), GlobalLock(g) as *mut u16, w.len());
            let _ = GlobalUnlock(g);
            let _ = SetClipboardData(13, Some(HANDLE(g.0)));
        }
        let _ = CloseClipboard();
    }
}

/// Injected keyboard events seen system-wide by a low-level hook (LLKHF_INJECTED). Other apps
/// that inject keys (AutoHotkey...) during the measured window would also count.
static INJECTED: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn ll_keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if k.flags.0 & LLKHF_INJECTED.0 != 0 {
            INJECTED.fetch_add(1, Ordering::SeqCst);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn start_injection_counter() {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null()).unwrap();
        let _hook =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard), Some(hinst.into()), 0).unwrap();
        tx.send(()).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
    });
    rx.recv().unwrap();
}

fn injected() -> usize {
    INJECTED.load(Ordering::SeqCst)
}

/// Which read path `read_selection` took, observed from outside: the UIA path neither touches
/// the clipboard nor injects keys; the Ctrl+C path does both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadPath {
    Uia,
    CtrlC,
}

fn read_observed<'a>(p: &'a WindowsPlatform) -> (Option<Box<dyn SelectionSession + 'a>>, ReadPath) {
    let (seq, n) = (unsafe { GetClipboardSequenceNumber() }, injected());
    let sel = p.read_selection().unwrap();
    let path = if unsafe { GetClipboardSequenceNumber() } == seq && injected() == n {
        ReadPath::Uia
    } else {
        ReadPath::CtrlC
    };
    (sel, path)
}

/// Non-interactive: the helper process starts, and cross-process WM_SETTEXT / WM_GETTEXT work.
/// No focus change, no keystrokes.
#[test]
#[ignore = "shows the helper window briefly"]
fn helper_process_plumbing() {
    let win = spawn_window();
    assert_ne!(win.pid, std::process::id());
    for (control, text) in [(win.rich, "سلام\r\nhello"), (win.plain, "plain ✓")] {
        set_text_and_select(control, text);
        assert_eq!(norm(&get_text(control)), norm(text));
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(win.parent, Some(&mut pid)) };
    assert_eq!(pid, win.pid, "window belongs to the helper process");
}

fn engine() -> Engine {
    let fa = Layout::parse("fa-legacy", FA_LEGACY).unwrap();
    Engine::new(
        LayoutPair::new(&Layout::parse("us", US).unwrap(), &fa, PERSIAN_EQUIVALENTS),
        [english(), persian()],
        Options::default(),
    )
}

#[test]
#[ignore = "needs an interactive desktop; injects keys into its own window only"]
fn end_to_end_in_own_window() {
    // Platform diagnostics (paths, lengths, handles, timings; never text) on stderr.
    std::env::set_var("LAYOUTFIX_LOG", "1");
    let engine = engine();
    let win = spawn_window();
    assert_ne!(
        win.pid,
        std::process::id(),
        "target window must live in another process"
    );
    start_injection_counter();
    let before = clipboard_text();
    let uia = WindowsPlatform::new(Config::default()).unwrap();
    // UIA off forces the Ctrl+C clipboard path, where the RAII restore matters.
    let copy = WindowsPlatform::new(Config {
        uia: false,
        ..Config::default()
    })
    .unwrap();
    use ReadPath::{CtrlC, Uia};

    for (p, label, control, want_path, method, input, mode, expected) in [
        (
            &uia,
            "rich, uia on",
            win.rich,
            Uia,
            InjectMethod::Paste,
            "من امروز به lnvsi رفتم",
            Mode::Smart,
            "من امروز به مدرسه رفتم",
        ),
        (
            &copy,
            "rich, uia off",
            win.rich,
            CtrlC,
            InjectMethod::Paste,
            "I said اثممخ to him",
            Mode::Smart,
            "I said hello to him",
        ),
        (
            &uia,
            "rich, uia on",
            win.rich,
            Uia,
            InjectMethod::Type,
            "ld o,hil",
            Mode::Smart,
            "می\u{200C}خواهم",
        ),
        (
            &copy,
            "rich, uia off",
            win.rich,
            CtrlC,
            InjectMethod::Type,
            "sghl ofv",
            Mode::Smart,
            "سلام خبر",
        ),
        // Type mode never sends Enter: multi-line text falls back to Paste.
        (
            &copy,
            "rich, uia off",
            win.rich,
            CtrlC,
            InjectMethod::Type,
            "sghl\r\nofv",
            Mode::Flip,
            "سلام\r\nخبر",
        ),
        // Plain EDIT has no TextPattern: UIA is on but the read must fall back to Ctrl+C.
        (
            &uia,
            "plain EDIT, uia on",
            win.plain,
            CtrlC,
            InjectMethod::Paste,
            "lk odgd o,aphgl",
            Mode::Smart,
            "من خیلی خوشحالم",
        ),
    ] {
        eprintln!(
            "--- case: {label}, {method:?} {mode:?}, {} chars",
            input.chars().count()
        );
        set_text_and_select(control, input);
        ensure_front(&win, control, true);
        let fg = p.foreground_app().unwrap();
        assert!(!fg.elevated);
        let (sel, path) = read_observed(p);
        let sel = sel.expect("selection");
        assert_eq!(path, want_path, "{label}: wrong read path");
        assert_eq!(norm(sel.text()), norm(input), "{label}: read");
        let fix = engine.fix(sel.text(), mode);
        ensure_front(&win, control, true);
        assert_eq!(sel.replace(&fix.output, method).unwrap(), Replaced::InPlace);
        thread::sleep(Duration::from_millis(150));
        assert_eq!(
            norm(&get_text(control)),
            norm(expected),
            "{label} {method:?}: final window text"
        );
        assert_eq!(
            clipboard_text(),
            before,
            "{label} {method:?}: clipboard not restored"
        );
        eprintln!("--- case ok: {label}, read via {path:?}, {method:?} {mode:?}: window text == expected, clipboard restored");
    }

    // RAII: read via Ctrl+C, then drop without replacing → clipboard restored, text untouched.
    eprintln!("--- case: dropped session (rich, uia off)");
    set_text_and_select(win.rich, "sghl");
    ensure_front(&win, win.rich, true);
    let (sel, path) = read_observed(&copy);
    assert_eq!(path, CtrlC);
    drop(sel.expect("selection"));
    assert_eq!(
        clipboard_text(),
        before,
        "clipboard not restored after dropping the session"
    );
    assert_eq!(norm(&get_text(win.rich)), "sghl");
    eprintln!("--- case ok: dropped session restored the clipboard, window text untouched");

    // Terminals: zero synthesized keystrokes, for reading and writing (keyboard-hook asserted).
    let term = WindowsPlatform::new(Config {
        terminals: vec!["layoutfix_e2e".into()],
        ..Config::default()
    })
    .unwrap();

    // Nothing selected: abort without injecting anything (Ctrl+C would be SIGINT).
    eprintln!("--- case: terminal, nothing selected (rich)");
    set_text_and_select_none(win.rich, "sghl");
    ensure_front(&win, win.rich, false);
    let n0 = injected();
    let err = term
        .read_selection()
        .err()
        .expect("terminal with no selection must fail")
        .to_string();
    thread::sleep(Duration::from_millis(200));
    assert!(err.contains("Select the text"), "{err}");
    assert_eq!(
        injected() - n0,
        0,
        "keystrokes were injected into a terminal (no selection)"
    );
    eprintln!("--- case ok: terminal, nothing selected: aborted with {err:?}, 0 keystrokes");

    // Selected: read via UIA only; the result lands on the clipboard; nothing is injected.
    eprintln!("--- case: terminal, selection (rich)");
    set_text_and_select(win.rich, "sghl");
    ensure_front(&win, win.rich, true);
    let n0 = injected();
    let (sel, path) = read_observed(&term);
    let sel = sel.expect("selection");
    assert_eq!(path, Uia);
    assert_eq!(norm(sel.text()), "sghl");
    assert_eq!(
        sel.replace("سلام", InjectMethod::Paste).unwrap(),
        Replaced::CopiedForTerminal
    );
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        injected() - n0,
        0,
        "keystrokes were injected into a terminal (selection)"
    );
    assert_eq!(
        norm(&get_text(win.rich)),
        "sghl",
        "terminal must not be typed/pasted into"
    );
    assert_eq!(clipboard_text().as_deref(), Some("سلام"));
    set_clipboard_text(before.as_deref()); // put the user's text back (non-text formats aren't kept here)
    eprintln!("--- case ok: terminal, selection: read via Uia, result on the clipboard only, 0 keystrokes");

    // Convert clipboard: smart fix of mixed clipboard text in place, zero keystrokes.
    eprintln!("--- case: Convert clipboard");
    set_clipboard_text(Some("git commit -m \"efj nvo,hsj\""));
    let n0 = injected();
    let changed = uia
        .convert_clipboard(&|t| engine.fix(t, Mode::Smart).output)
        .unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(changed);
    assert_eq!(injected() - n0, 0, "Convert clipboard injected keystrokes");
    // Only the wrong segment changed: the command, the flag and the quotes are untouched.
    assert_eq!(
        clipboard_text().as_deref(),
        Some("git commit -m \"ثبت درخواست\"")
    );
    set_clipboard_text(before.as_deref());
    eprintln!("--- case ok: Convert clipboard: converted in place, 0 keystrokes");

    drop(win); // kills the helper process
}
