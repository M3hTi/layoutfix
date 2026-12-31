//! Windows 10/11 backend (spec §5.1).
//!
//! A dedicated thread owns a message-only window. It is the delayed-render clipboard owner
//! (WM_RENDERFORMAT) and runs a WinEvent hook that remembers the last foreground app window
//! (for tray-menu actions). Everything else runs on the caller's worker thread.
//!
//! UIPI: a non-elevated layoutfix can't read from or inject into elevated windows.
//! `foreground_app().elevated` lets the caller refuse early, without touching the clipboard.

mod clipboard;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use layoutfix_core::layout::{KeyEntry, WIN_SCANCODES};
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::GetOpenClipboardWindow;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, SetWinEventHook, UIA_TextPatternId,
    HWINEVENTHOOK,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{
    AppId, Config, Error, InjectMethod, Layout, LayoutInfo, Platform, Replaced, Result,
    SelectionSession,
};
use clipboard::Snapshot;

/// Last foreground window that isn't ours or the taskbar/tray (HWND as usize).
static LAST_FG: AtomicUsize = AtomicUsize::new(0);

pub struct WindowsPlatform {
    cfg: RwLock<Arc<Config>>,
    /// Message-only window (HWND as usize) on the platform thread.
    owner: usize,
    /// The user's clipboard while a session has changed it. Restored when the session ends
    /// (`Session::drop`) or at `shutdown`.
    saved: Mutex<Option<Snapshot>>,
}

impl WindowsPlatform {
    pub fn new(cfg: Config) -> Result<WindowsPlatform> {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("layoutfix-platform".into())
            .spawn(move || platform_thread(tx))
            .map_err(|e| Error::Os(e.to_string()))?;
        let owner = rx.recv().map_err(|e| Error::Os(e.to_string()))??;
        plog!(
            "platform ready: owner window {owner:#x}, uia={}, {} terminal names, {} element rules",
            cfg.uia,
            cfg.terminals.len(),
            cfg.terminal_elements.len()
        );
        Ok(WindowsPlatform {
            cfg: RwLock::new(Arc::new(cfg)),
            owner,
            saved: Mutex::new(None),
        })
    }

    fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap().clone()
    }

    fn owner(&self) -> HWND {
        HWND(self.owner as *mut _)
    }

    /// Snapshots the user's clipboard once per session, before we first change it.
    fn save_clipboard(&self) -> Result<()> {
        let mut saved = self.saved.lock().unwrap();
        if saved.is_none() {
            let s = clipboard::snapshot()?;
            plog!("clipboard snapshot: {} formats", s.len());
            *saved = Some(s);
        }
        Ok(())
    }

    /// Puts the user's clipboard back (if that setting is on) and forgets the snapshot.
    fn restore_saved(&self) {
        if let Some(s) = self.saved.lock().unwrap().take() {
            if self.cfg().restore_clipboard {
                match clipboard::restore(&s) {
                    Ok(()) => plog!("clipboard restore ({} formats): ok", s.len()),
                    Err(e) => plog!("clipboard restore ({} formats) FAILED: {e}", s.len()),
                }
            }
        }
    }

    fn copy_selection(&self) -> Result<Option<String>> {
        self.save_clipboard()?;
        clipboard::clear()?;
        let seq = clipboard::sequence();
        let (fg, focus) = focus_hwnds();
        plog!("copy: sending Ctrl+C (clipboard seq {seq}, foreground {fg:#x}, keyboard focus {focus:#x})");
        send_shortcut(b'C');
        let t = Instant::now();
        let mut changed_at = None;
        while t.elapsed() < self.cfg().copy_timeout {
            if clipboard::sequence() != seq {
                changed_at.get_or_insert(t.elapsed());
                if let Some(s) = clipboard::read_text(&self.cfg().line_copy_markers)? {
                    plog!(
                        "copy: got {} chars after {:?}",
                        s.chars().count(),
                        t.elapsed()
                    );
                    return Ok(Some(s));
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        plog!(
            "copy: no text within {:?} (clipboard seq changed: {:?}, now {})",
            self.cfg().copy_timeout,
            changed_at,
            clipboard::sequence()
        );
        Ok(None)
    }

    fn paste(&self, text: &str) -> Result<()> {
        self.save_clipboard()?;
        clipboard::offer_delayed(self.owner(), text)?;
        plog!(
            "paste: offered {} chars (delayed render), sending Ctrl+V",
            text.chars().count()
        );
        let own = unsafe { GetCurrentProcessId() };
        let target_pid = pid_of(unsafe { GetForegroundWindow() });
        // The target is another process: a requester that is us, or unknown, proves nothing.
        let is_target = |pid: u32| pid != 0 && pid == target_pid && pid != own;
        let sent = Instant::now();
        let deadline = sent + Duration::from_secs(1);
        send_shortcut(b'V');
        while !clipboard::RENDERED.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        let rendered = clipboard::RENDERED.load(Ordering::SeqCst);
        let who = clipboard::RENDER_REQUESTER.lock().unwrap().clone();
        // A delayed format renders once. If the target requested it, it has read the text. If
        // someone else did (WSLg's msrdc.exe syncs every clipboard change), watch the target
        // open and release the clipboard instead. 400 ms is the last resort.
        let signal = match &who {
            Some((pid, _)) if rendered && is_target(*pid) => Some("target requested the render"),
            _ if rendered => wait_target_clipboard_use(&is_target, deadline)
                .then_some("target opened and released the clipboard"),
            _ => None,
        };
        plog!(
            "paste: rendered={rendered} (requested by {who:?}; target pid {target_pid}, own pid {own}); wait ended by: {} after {:?}",
            signal.unwrap_or("nothing observed: fixed wait"),
            sent.elapsed()
        );
        // Let the target finish reading before the clipboard changes under it.
        thread::sleep(if signal.is_some() {
            Duration::from_millis(50)
        } else {
            PASTE_UNOBSERVED_WAIT
        });
        *clipboard::PENDING.lock().unwrap() = None;
        Ok(())
    }
}

/// After a non-target rendered our delayed format, the target's read no longer notifies us.
/// Watch who holds the clipboard open instead: a window of the target process opening it and
/// then releasing it means the target has read. Polls every ~1 ms until `deadline`; an open and
/// close shorter than one poll is missed (then the caller falls back to the fixed wait).
fn wait_target_clipboard_use(is_target: &dyn Fn(u32) -> bool, deadline: Instant) -> bool {
    let mut opened = false;
    while Instant::now() < deadline {
        let w = unsafe { GetOpenClipboardWindow() }.unwrap_or_default();
        let holder = if w.is_invalid() { 0 } else { pid_of(w) };
        if is_target(holder) {
            opened = true;
        } else if opened {
            return true;
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
}

/// shortcut: fixed wait before restoring when the target's read can't be observed at all
/// (no render within 1 s, or a listener rendered and the target's clipboard use was missed); tune it from the manual test matrix if slow apps
/// paste the restored clipboard instead.
const PASTE_UNOBSERVED_WAIT: Duration = Duration::from_millis(400);

/// RAII session: whatever happens after `read_selection` starts, dropping this restores the
/// user's clipboard.
struct Session<'a> {
    p: &'a WindowsPlatform,
    text: String,
    terminal: bool,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.p.restore_saved();
    }
}

impl SelectionSession for Session<'_> {
    fn text(&self) -> &str {
        &self.text
    }

    fn replace(self: Box<Self>, text: &str, method: InjectMethod) -> Result<Replaced> {
        if self.terminal {
            // Never paste or type into a terminal: leave the result on the clipboard instead.
            // Write first, so a failure still restores the user's clipboard on drop.
            clipboard::write_text(text)?;
            self.p.saved.lock().unwrap().take();
            return Ok(Replaced::CopiedForTerminal);
        }
        match method {
            // Type mode never sends Enter: multi-line text goes through Paste.
            InjectMethod::Type if !text.contains(['\n', '\r']) => type_text(text)?,
            _ => self.p.paste(text)?,
        }
        Ok(Replaced::InPlace)
    }
}

impl Platform for WindowsPlatform {
    fn read_selection(&self) -> Result<Option<Box<dyn SelectionSession + '_>>> {
        let t = Instant::now();
        let released = wait_modifiers_released(Duration::from_millis(1500));
        let app = self.foreground_app().unwrap_or_default();
        plog!(
            "read: modifiers released={released} after {:?}; foreground {} / {} elevated={}",
            t.elapsed(),
            app.process,
            app.class,
            app.elevated
        );
        if app.elevated {
            return Err(Error::Os("the target window runs as administrator".into()));
        }
        let focus = uia_focus();
        let terminal = self.cfg().is_terminal(&app)
            || focus.as_ref().is_some_and(|f| {
                self.cfg()
                    .is_terminal_element(&app.process, &f.class, &f.name)
            });
        plog!("read: terminal={terminal}, uia enabled={}", self.cfg().uia);
        if terminal {
            // No synthesized keystrokes in terminals, not even for reading: Ctrl+C with nothing
            // selected sends SIGINT, and conhost doesn't treat Ctrl+Shift+C as copy.
            let text = focus.and_then(|f| f.selection).ok_or_else(|| {
                Error::Os(
                    "Select the text and try again — or copy it and use Convert clipboard.".into(),
                )
            })?;
            return Ok(Some(Box::new(Session {
                p: self,
                text,
                terminal: true,
            })));
        }
        if !released {
            release_modifiers();
        }
        let mut session = Session {
            p: self,
            text: String::new(),
            terminal: false,
        };
        let uia = if self.cfg().uia {
            focus.and_then(|f| f.selection)
        } else {
            None
        };
        let text = match uia {
            Some(t) => {
                plog!("read: path UIA, {} chars", t.chars().count());
                Some(t)
            }
            None => {
                plog!("read: path Ctrl+C (UIA gave no selection or is disabled)");
                self.copy_selection()?
            }
        };
        Ok(text.map(|t| {
            session.text = t;
            Box::new(session) as Box<dyn SelectionSession + '_>
        }))
    }

    fn switch_input_layout(&self, lang: &str) -> Result<()> {
        let target = self
            .installed_layouts()?
            .into_iter()
            .find(|l| l.lang == lang)
            .ok_or(Error::Unsupported("no installed layout for that language"))?;
        let hwnd = unsafe { GetForegroundWindow() };
        unsafe {
            PostMessageW(
                Some(hwnd),
                WM_INPUTLANGCHANGEREQUEST,
                WPARAM(0),
                LPARAM(target.handle as isize),
            )
        }
        .map_err(|e| Error::Os(e.to_string()))
    }

    fn installed_layouts(&self) -> Result<Vec<LayoutInfo>> {
        let hkls = unsafe {
            let n = GetKeyboardLayoutList(None);
            let mut v = vec![HKL::default(); n.max(0) as usize];
            GetKeyboardLayoutList(Some(&mut v));
            v
        };
        Ok(hkls.into_iter().map(info_of).collect())
    }

    fn current_layout(&self) -> Option<LayoutInfo> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid() {
            return None;
        }
        let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
        let hkl = unsafe { GetKeyboardLayout(tid) };
        (!hkl.is_invalid()).then(|| info_of(hkl))
    }

    fn layout_table(&self, info: &LayoutInfo) -> Result<Option<Layout>> {
        let hkl = HKL(info.handle as usize as *mut _);
        let keys = WIN_SCANCODES
            .iter()
            .map(|&(sc, pos)| {
                let vk = unsafe { MapVirtualKeyExW(sc as u32, MAPVK_VSC_TO_VK, Some(hkl)) };
                let level = |shift: bool| {
                    let mut ks = [0u8; 256];
                    if shift {
                        ks[VK_SHIFT.0 as usize] = 0x80;
                    }
                    let mut buf = [0u16; 8];
                    // wFlags bit 2: don't change the keyboard (dead-key) state (ADR 0001 amendment 3).
                    let rc = unsafe { ToUnicodeEx(vk, sc as u32, &ks, &mut buf, 0x4, Some(hkl)) };
                    (rc > 0).then(|| String::from_utf16_lossy(&buf[..rc as usize]))
                };
                KeyEntry {
                    pos: pos.to_string(),
                    levels: [level(false), level(true)],
                }
            })
            .collect();
        Ok(Some(Layout {
            id: info.id.clone(),
            keys,
        }))
    }

    fn convert_clipboard(&self, convert: &dyn Fn(&str) -> String) -> Result<bool> {
        let text = clipboard::read_text(&[])?
            .ok_or_else(|| Error::Os("The clipboard has no text.".into()))?;
        if text.len() > crate::MAX_CLIPBOARD_TEXT {
            return Err(Error::Os(
                "The clipboard text is over 100 KB — skipped.".into(),
            ));
        }
        let out = convert(&text);
        if out == text {
            return Ok(false);
        }
        clipboard::write_text(&out)?;
        Ok(true)
    }

    fn foreground_app(&self) -> Option<AppId> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.is_invalid()).then(|| app_of(hwnd))
    }

    fn last_app(&self) -> Option<AppId> {
        let hwnd = HWND(LAST_FG.load(Ordering::SeqCst) as *mut _);
        (!hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)) }.as_bool()).then(|| app_of(hwnd))
    }

    fn configure(&self, cfg: Config) {
        *self.cfg.write().unwrap() = Arc::new(cfg);
    }

    fn restore_focus(&self) -> Result<()> {
        let hwnd = HWND(LAST_FG.load(Ordering::SeqCst) as *mut _);
        if !hwnd.is_invalid()
            && unsafe { IsWindow(Some(hwnd)) }.as_bool()
            && unsafe { GetForegroundWindow() } != hwnd
        {
            let _ = unsafe { SetForegroundWindow(hwnd) };
            thread::sleep(Duration::from_millis(80));
        }
        Ok(())
    }

    fn shutdown(&self) {
        // Render a still-pending delayed format, then put the user's clipboard back.
        clipboard::render_all(self.owner());
        self.restore_saved();
    }
}

fn info_of(h: HKL) -> LayoutInfo {
    let raw = h.0 as usize as u64;
    let lang = match raw & 0x3FF {
        0x09 => "en".to_string(),
        0x29 => "fa".to_string(),
        other => format!("x-{other:03x}"),
    };
    LayoutInfo {
        id: klid_of(raw),
        lang,
        handle: raw,
    }
}

// ---------------------------------------------------------------- platform thread

fn platform_thread(tx: mpsc::Sender<Result<usize>>) {
    let created = unsafe {
        (|| -> windows::core::Result<HWND> {
            let hinst = GetModuleHandleW(PCWSTR::null())?;
            let class = w!("layoutfix_platform");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst.into()),
                None,
            )
        })()
    };
    let hwnd = match created {
        Ok(h) => h,
        Err(e) => {
            let _ = tx.send(Err(Error::Os(format!("platform window: {e}"))));
            return;
        }
    };
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
    }
    let _ = tx.send(Ok(hwnd.0 as usize));
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_RENDERFORMAT if wp.0 as u32 == clipboard::CF_TEXT_U => {
            clipboard::render_pending();
            LRESULT(0)
        }
        // Sent before our window is destroyed while it still owns delayed formats.
        WM_RENDERALLFORMATS => {
            clipboard::render_all(h);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

const SHELL_CLASSES: &[&str] = &[
    "shell_traywnd",
    "shell_secondarytraywnd",
    "notifyiconoverflowwindow",
    "toplevelwindowforoverflowxamlisland",
    "#32768",
    // Notifications, Start and search. Store apps aren't hit: their top-level window is
    // ApplicationFrameWindow.
    "windows.ui.core.corewindow",
    // Quick settings (Windows 11).
    "controlcenterwindow",
];

fn is_shell_class(class: &str) -> bool {
    SHELL_CLASSES.contains(&class.to_lowercase().as_str())
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    id_object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if id_object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    if !is_shell_class(&class_of(hwnd)) {
        LAST_FG.store(hwnd.0 as usize, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------- foreground app

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn app_of(hwnd: HWND) -> AppId {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let (process, elevated) = match unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
    } {
        Ok(h) => {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let name = unsafe {
                QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            }
            .ok()
            .map(|_| String::from_utf16_lossy(&buf[..len as usize]))
            .and_then(|p| p.rsplit('\\').next().map(str::to_lowercase))
            .unwrap_or_default();
            // Fail safe: if the target's token can't be queried, treat it as elevated.
            let elevated = !is_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
                && is_elevated(h).unwrap_or(true);
            let _ = unsafe { CloseHandle(h) };
            (name, elevated)
        }
        Err(_) => (String::new(), pid != unsafe { GetCurrentProcessId() }),
    };
    AppId {
        process,
        class: class_of(hwnd),
        elevated,
    }
}

fn is_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let r = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut e as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        r.ok().map(|_| e.TokenIsElevated != 0)
    }
}

// ---------------------------------------------------------------- input

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    }
}

fn unicode(unit: u16, up: bool) -> INPUT {
    let flags = if up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: unit,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    let n = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if n as usize != inputs.len() {
        plog!(
            "SendInput injected {n}/{} events (blocked by UIPI or another desktop?)",
            inputs.len()
        );
    }
}

/// (foreground window, keyboard-focus window of the foreground thread) as raw handles.
fn focus_hwnds() -> (usize, usize) {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if GetGUIThreadInfo(tid, &mut gti).is_ok() {
            gti.hwndFocus.0 as usize
        } else {
            0
        };
        (fg.0 as usize, focus)
    }
}

/// Ctrl+<letter>. Never used on terminals.
fn send_shortcut(letter: u8) {
    let k = VIRTUAL_KEY(letter as u16);
    send(&[
        key(VK_CONTROL, false),
        key(k, false),
        key(k, true),
        key(VK_CONTROL, true),
    ]);
}

const MODS: [VIRTUAL_KEY; 5] = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];

/// Waits until the hotkey's modifiers are physically up. False on timeout.
fn wait_modifiers_released(timeout: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < timeout {
        if MODS
            .iter()
            .all(|m| unsafe { GetAsyncKeyState(m.0 as i32) } as u16 & 0x8000 == 0)
        {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Explicit key-ups for stuck modifiers, before we inject (non-terminal targets only).
fn release_modifiers() {
    send(&MODS.iter().map(|&m| key(m, true)).collect::<Vec<_>>());
}

/// Types text as Unicode keystrokes. Never sends Enter: callers route multi-line text to Paste.
fn type_text(text: &str) -> Result<()> {
    if text.contains(['\n', '\r']) {
        return Err(Error::Unsupported("multi-line text in Type mode"));
    }
    let mut batch = Vec::new();
    for c in text.chars() {
        let mut b = [0u16; 2];
        for &u in c.encode_utf16(&mut b).iter() {
            batch.extend([unicode(u, false), unicode(u, true)]);
        }
        // Small batches: some apps drop events that arrive in one huge burst.
        if batch.len() >= 64 {
            send(&batch);
            batch.clear();
            thread::sleep(Duration::from_millis(5));
        }
    }
    send(&batch);
    Ok(())
}

// ---------------------------------------------------------------- UI Automation

/// The focused UIA element: its class and name (for embedded-terminal rules) and its
/// TextPattern selection, if non-empty.
struct Focus {
    class: String,
    name: String,
    selection: Option<String>,
}

fn uia_focus() -> Option<Focus> {
    let r = unsafe {
        (|| -> std::result::Result<Focus, String> {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance: {e}"))?;
            let el = uia
                .GetFocusedElement()
                .map_err(|e| format!("GetFocusedElement: {e}"))?;
            let class = el
                .CurrentClassName()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
            let hwnd = el
                .CurrentNativeWindowHandle()
                .map(|h| h.0 as usize)
                .unwrap_or(0);
            let pid = el.CurrentProcessId().unwrap_or(0);
            let (fg, focus) = focus_hwnds();
            let selection = (|| -> std::result::Result<String, String> {
                let tp = el
                    .GetCurrentPattern(UIA_TextPatternId)
                    .map_err(|e| format!("no TextPattern ({e})"))?
                    .cast::<IUIAutomationTextPattern>()
                    .map_err(|e| format!("TextPattern cast: {e}"))?;
                let ranges = tp
                    .GetSelection()
                    .map_err(|e| format!("GetSelection: {e}"))?;
                let n = ranges.Length().map_err(|e| format!("ranges: {e}"))?;
                let mut s = String::new();
                for i in 0..n {
                    s += &ranges
                        .GetElement(i)
                        .and_then(|r| r.GetText(-1))
                        .map_err(|e| format!("GetText: {e}"))?
                        .to_string();
                }
                if s.is_empty() {
                    Err(format!("selection empty ({n} ranges)"))
                } else {
                    Ok(s)
                }
            })();
            plog!(
                "uia: focused element class={class:?} name_len={} hwnd={hwnd:#x} pid={pid}; foreground {fg:#x}, keyboard focus {focus:#x}; selection: {}",
                name.chars().count(),
                match &selection {
                    Ok(s) => format!("{} chars", s.chars().count()),
                    Err(e) => e.clone(),
                }
            );
            Ok(Focus {
                class,
                name,
                selection: selection.ok(),
            })
        })()
    };
    r.map_err(|e| plog!("uia: unavailable: {e}")).ok()
}

// ---------------------------------------------------------------- layouts

/// KLID of an HKL. High word 0xFnnn is a layout id looked up in the registry ("Layout Id"),
/// otherwise it's the KLID's low word (0x04290429 → 00000429).
fn klid_of(hkl: u64) -> String {
    let hi = ((hkl >> 16) & 0xFFFF) as u16;
    if hi & 0xF000 != 0xF000 {
        return format!("{hi:08X}");
    }
    let id = format!("{:04x}", hi & 0x0FFF);
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts"),
            None,
            KEY_READ,
            &mut root,
        )
        .is_ok()
        {
            let mut i = 0;
            loop {
                let mut name = [0u16; 16];
                let mut len = name.len() as u32;
                if RegEnumKeyExW(
                    root,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
                .is_err()
                {
                    break;
                }
                let klid = String::from_utf16_lossy(&name[..len as usize]);
                let mut val = [0u16; 16];
                let mut size = std::mem::size_of_val(&val) as u32;
                let r = RegGetValueW(
                    root,
                    &HSTRING::from(klid.as_str()),
                    w!("Layout Id"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(val.as_mut_ptr().cast()),
                    Some(&mut size),
                );
                if r.is_ok() {
                    let v = String::from_utf16_lossy(&val[..(size as usize / 2).saturating_sub(1)]);
                    if v.eq_ignore_ascii_case(&id) {
                        let _ = RegCloseKey(root);
                        return klid.to_uppercase();
                    }
                }
                i += 1;
            }
            let _ = RegCloseKey(root);
        }
    }
    format!("{hkl:016X}")
}

#[cfg(test)]
mod tests {
    use super::is_shell_class;

    #[test]
    fn shell_popups_are_not_remembered_as_the_last_app() {
        for class in [
            "Shell_TrayWnd",
            "Windows.UI.Core.CoreWindow",
            "ControlCenterWindow",
        ] {
            assert!(is_shell_class(class), "{class}");
        }
        for class in ["Chrome_WidgetWin_1", "ApplicationFrameWindow"] {
            assert!(!is_shell_class(class), "{class}");
        }
    }
}
