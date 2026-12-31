//! Linux X11 backend (spec §5.2, ADR 0005).
//!
//! Two connections: the worker's (requests, key injection) and one owned by a thread that serves
//! the clipboard while we own it and remembers the last active window for tray-menu actions.

mod clipboard;
mod hotkeys;
mod keymap;

pub use hotkeys::{HotkeyError, X11Hotkeys};

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};
use xkeysym::Keysym;

use crate::{
    AppId, Config, Error, InjectMethod, Layout, LayoutInfo, Platform, Replaced, Result,
    SelectionSession,
};
use clipboard::{Atoms, Clipboard, Shared, Snapshot};

/// How long the target gets to read a paste. Every read is visible to us, so this only runs out
/// when the app ignored Ctrl+V or is badly stuck.
const PASTE_TIMEOUT: Duration = Duration::from_secs(2);

fn os(e: impl std::fmt::Display) -> Error {
    Error::Os(format!("X11: {e}"))
}

pub struct X11Platform {
    cfg: RwLock<Arc<Config>>,
    root: Window,
    clip: Clipboard,
    /// The user's clipboard while a session has changed it. Restored when the session ends
    /// (`Session::drop`) or at `shutdown`.
    saved: Mutex<Option<Snapshot>>,
    /// Last active window that isn't ours, for tray-menu actions.
    last_active: Arc<AtomicU32>,
}

fn connect(events: EventMask) -> Result<(RustConnection, Window, Window)> {
    let (conn, screen) = RustConnection::connect(None).map_err(os)?;
    let root = conn.setup().roots[screen].root;
    let window = conn.generate_id().map_err(os)?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        -1,
        -1,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(events),
    )
    .map_err(os)?
    .check()
    .map_err(os)?;
    Ok((conn, root, window))
}

impl X11Platform {
    pub fn new(cfg: Config) -> Result<X11Platform> {
        let (conn, root, window) = connect(EventMask::PROPERTY_CHANGE)?;
        let (owner_conn, _, owner_window) = connect(EventMask::NO_EVENT)?;
        let atoms = Atoms::new(&conn).map_err(os)?.reply().map_err(os)?;
        keymap::init(&conn)?;
        conn.xtest_get_version(2, 2)
            .map_err(os)?
            .reply()
            .map_err(|_| Error::Unsupported("the X server has no XTEST extension"))?;
        conn.prefetch_maximum_request_bytes();
        owner_conn
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .map_err(os)?;
        let platform = X11Platform {
            cfg: RwLock::new(Arc::new(cfg)),
            root,
            clip: Clipboard {
                conn: Arc::new(conn),
                atoms,
                window,
                owner_conn: Arc::new(owner_conn),
                owner_window,
                shared: Arc::new(Shared::default()),
            },
            saved: Mutex::new(None),
            last_active: Arc::new(AtomicU32::new(NONE)),
        };
        platform.clip.watch()?;
        let (c, shared, last) = (
            platform.clip.owner_conn.clone(),
            platform.clip.shared.clone(),
            platform.last_active.clone(),
        );
        thread::Builder::new()
            .name("layoutfix-x11".into())
            .spawn(move || owner_thread(&c, root, &atoms, &shared, &last))
            .map_err(os)?;
        plog!("platform ready: owner window {owner_window:#x}");
        Ok(platform)
    }

    fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap().clone()
    }

    fn app_of(&self, w: Window) -> Option<AppId> {
        let class = self
            .conn()
            .get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()?
            .reply()
            .ok()?
            .value;
        // `instance \0 class \0`
        let class = class.split(|b| *b == 0).nth(1).unwrap_or_default();
        Some(AppId {
            process: window_pid(self.conn(), w, &self.clip.atoms)
                .map(process_name)
                .unwrap_or_default(),
            class: String::from_utf8_lossy(class).into_owned(),
            elevated: false,
        })
    }

    fn conn(&self) -> &RustConnection {
        &self.clip.conn
    }

    /// Do two windows belong to the same X client (app connection)?
    fn same_client(&self, a: Window, b: Window) -> bool {
        let mask = self.conn().setup().resource_id_mask;
        a != NONE && b != NONE && a & !mask == b & !mask
    }

    fn focus_window(&self) -> Result<Window> {
        let active = active_window(self.conn(), self.root, &self.clip.atoms);
        if active != NONE {
            return Ok(active);
        }
        // No window manager, or one without EWMH.
        Ok(self
            .conn()
            .get_input_focus()
            .map_err(os)?
            .reply()
            .map_err(os)?
            .focus)
    }

    /// The text of PRIMARY if the focused app owns it. Anything else there is from another app.
    /// It may be stale (deselected since), so it's only for terminals, where nothing is replaced.
    fn primary_selection(&self) -> Result<Option<String>> {
        let owner = self.clip.owner(AtomEnum::PRIMARY.into())?;
        let focus = self.focus_window()?;
        let ours = self.same_client(owner, focus);
        plog!("primary: owner {owner:#x}, focused {focus:#x}, same app={ours}");
        if !ours {
            return Ok(None);
        }
        self.clip
            .fetch_text(AtomEnum::PRIMARY.into(), self.cfg().copy_timeout)
    }

    // ------------------------------------------------------------ keys

    fn pressed_keys(&self) -> Result<Vec<Keycode>> {
        let keys = self
            .conn()
            .query_keymap()
            .map_err(os)?
            .reply()
            .map_err(os)?
            .keys;
        Ok((0..=255u8)
            .filter(|k| keys[(k / 8) as usize] & (1 << (k % 8)) != 0)
            .collect())
    }

    /// Waits for *all* keys to go up: X keeps the keyboard grabbed for the hotkey's owner until
    /// the hotkey's own key is released, and injected keys would go there instead of the app.
    fn wait_keys_released(&self, timeout: Duration) -> Result<()> {
        let t = Instant::now();
        loop {
            let pressed = self.pressed_keys()?;
            if pressed.is_empty() {
                plog!("read: keys released after {:?}", t.elapsed());
                return Ok(());
            }
            if t.elapsed() > timeout {
                plog!("read: {} keys still down, releasing them", pressed.len());
                for k in pressed {
                    self.key(k, false)?;
                }
                return self.sync();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn key(&self, code: Keycode, down: bool) -> Result<()> {
        let kind = if down {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.conn()
            .xtest_fake_input(kind, code, CURRENT_TIME, NONE, 0, 0, 0)
            .map_err(os)?;
        Ok(())
    }

    fn sync(&self) -> Result<()> {
        self.conn().sync().map_err(os)
    }

    fn keyboard_mapping(&self) -> Result<(Keycode, GetKeyboardMappingReply)> {
        let s = self.conn().setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let map = self
            .conn()
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(os)?
            .reply()
            .map_err(os)?;
        Ok((min, map))
    }

    /// Ctrl + the key that types `letter` ('c' or 'v') in any configured layout. With only a
    /// Persian layout there is none; Ctrl+Insert and Shift+Insert do the same in any layout.
    fn send_ctrl(&self, letter: char) -> Result<()> {
        let (min, map) = self.keyboard_mapping()?;
        let find = |sym: Keysym| {
            map.keysyms
                .chunks(map.keysyms_per_keycode as usize)
                .position(|k| k.contains(&sym.raw()))
                .map(|i| min + i as u8)
                .ok_or_else(|| Error::Os(format!("no {sym:?} key in the keymap")))
        };
        let (modifier, key) = match find(Keysym::from_char(letter)) {
            Ok(key) => (Keysym::Control_L, key),
            Err(_) if letter == 'c' => (Keysym::Control_L, find(Keysym::Insert)?),
            Err(_) => (Keysym::Shift_L, find(Keysym::Insert)?),
        };
        let modifier = find(modifier)?;
        self.key(modifier, true)?;
        self.key(key, true)?;
        self.key(key, false)?;
        self.key(modifier, false)?;
        self.sync()
    }

    /// Types any characters by binding them to unused keycodes for a moment.
    fn type_text(&self, text: &str) -> Result<()> {
        let (min, map) = self.keyboard_mapping()?;
        let free: Vec<Keycode> = map
            .keysyms
            .chunks(map.keysyms_per_keycode as usize)
            .enumerate()
            .filter(|(_, syms)| syms.iter().all(|s| *s == 0))
            .map(|(i, _)| min + i as u8)
            .collect();
        if free.is_empty() {
            return Err(Error::Os("no unused keycode to type with".into()));
        }
        let mut rest: &[char] = &text.chars().collect::<Vec<_>>();
        let mut used = 0;
        let result = (|| {
            while !rest.is_empty() {
                // The longest run whose distinct characters fit in the unused keycodes.
                let mut distinct: Vec<char> = Vec::new();
                let mut n = 0;
                for c in rest {
                    if !distinct.contains(c) {
                        if distinct.len() == free.len() {
                            break;
                        }
                        distinct.push(*c);
                    }
                    n += 1;
                }
                used = used.max(distinct.len());
                for (c, code) in distinct.iter().zip(&free) {
                    self.bind(*code, Keysym::from_char(*c).raw())?;
                }
                self.sync()?;
                thread::sleep(KEYMAP_SETTLE);
                for c in &rest[..n] {
                    let code = free[distinct.iter().position(|d| d == c).unwrap()];
                    self.key(code, true)?;
                    self.key(code, false)?;
                    self.sync()?;
                    thread::sleep(Duration::from_millis(2));
                }
                // The app looks characters up when it handles the events, so don't rebind early.
                thread::sleep(KEYMAP_SETTLE);
                rest = &rest[n..];
            }
            Ok(())
        })();
        // Only the used ones: every app reloads its keymap after each change.
        for code in &free[..used] {
            self.bind(*code, 0)?;
        }
        self.sync()?;
        result
    }

    fn bind(&self, code: Keycode, sym: u32) -> Result<()> {
        // Same symbol for base/Shift in both core groups, so layout and Shift state don't matter.
        self.conn()
            .change_keyboard_mapping(1, code, 4, &[sym; 4])
            .map_err(os)?;
        Ok(())
    }

    // ------------------------------------------------------------ clipboard

    /// Snapshots the user's clipboard once per session, before we first change it.
    fn save_clipboard(&self) -> Result<()> {
        let mut saved = self.saved.lock().unwrap();
        if saved.is_none() {
            *saved = Some(self.clip.snapshot()?);
        }
        Ok(())
    }

    fn restore_saved(&self) {
        if let Some(s) = self.saved.lock().unwrap().take() {
            if self.cfg().restore_clipboard {
                let n = s.len();
                match self.clip.restore(s) {
                    Ok(()) => plog!("clipboard restore ({n} formats): ok"),
                    Err(e) => plog!("clipboard restore ({n} formats) FAILED: {e}"),
                }
            }
        }
    }

    fn copy_selection(&self) -> Result<Option<String>> {
        self.save_clipboard()?;
        let app = self.focus_window()?;
        self.clip.drain()?;
        let t = Instant::now();
        self.send_ctrl('c')?;
        // The clipboard isn't emptied first: clipboard managers refill an empty one, and that
        // looks like a copy.
        if !self
            .clip
            .wait_owner(&|w| self.same_client(w, app), self.cfg().copy_timeout)?
        {
            plog!("copy: nothing copied within {:?}", self.cfg().copy_timeout);
            self.saved.lock().unwrap().take(); // still the user's: nothing to restore
            return Ok(None);
        }
        for (format, marker) in &self.cfg().line_copy_markers {
            if let Some(data) = self.clip.fetch_named(format, self.cfg().copy_timeout)? {
                if marker.is_empty() || crate::has_marker(&data, marker) {
                    plog!("copy: a line-copy marker matched, treating it as no selection");
                    return Ok(None);
                }
            }
        }
        let text = self
            .clip
            .fetch_text(self.clip.atoms.CLIPBOARD, self.cfg().copy_timeout)?;
        plog!(
            "copy: got {:?} chars after {:?}",
            text.as_ref().map(|s| s.chars().count()),
            t.elapsed()
        );
        Ok(text)
    }

    fn paste(&self, text: &str) -> Result<()> {
        self.save_clipboard()?;
        let target = self.focus_window()?;
        self.clip.offer_text(text, true)?;
        let t = Instant::now();
        self.send_ctrl('v')?;
        let read = self
            .clip
            .wait_read(&|w| self.same_client(w, target), PASTE_TIMEOUT);
        plog!("paste: read by the target={read} after {:?}", t.elapsed());
        if !read {
            return Err(Error::Os("The app didn't accept the paste.".into()));
        }
        // Some apps ask for several formats in a row: let them finish.
        thread::sleep(Duration::from_millis(50));
        Ok(())
    }
}

/// Time for apps to pick up a changed keymap (they reload it on a notification).
const KEYMAP_SETTLE: Duration = Duration::from_millis(60);

/// RAII session: whatever happens after `read_selection` starts, dropping this restores the
/// user's clipboard.
struct Session<'a> {
    p: &'a X11Platform,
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
            self.p.clip.offer_text(text, false)?;
            self.p.saved.lock().unwrap().take();
            return Ok(Replaced::CopiedForTerminal);
        }
        match method {
            // Type mode never sends Enter or Tab: such text goes through Paste.
            InjectMethod::Type if !text.contains(char::is_control) => self.p.type_text(text)?,
            _ => self.p.paste(text)?,
        }
        Ok(Replaced::InPlace)
    }
}

impl Platform for X11Platform {
    fn read_selection(&self) -> Result<Option<Box<dyn SelectionSession + '_>>> {
        self.wait_keys_released(Duration::from_millis(1500))?;
        let app = self.foreground_app().unwrap_or_default();
        let terminal = self.cfg().is_terminal(&app);
        plog!(
            "read: foreground {} / {}, terminal={terminal}",
            app.process,
            app.class
        );
        if terminal {
            // No synthesized keystrokes in terminals: Ctrl+C there is SIGINT.
            let text = self.primary_selection()?.ok_or_else(|| {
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
        let mut session = Session {
            p: self,
            text: String::new(),
            terminal: false,
        };
        // Not PRIMARY: Qt, Chromium and Firefox keep the old text there after it's deselected
        // (ADR 0005), and we'd paste a stale conversion at the caret.
        Ok(self.copy_selection()?.map(|t| {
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
        keymap::lock_group(self.conn(), target.handle)
    }

    fn installed_layouts(&self) -> Result<Vec<LayoutInfo>> {
        keymap::installed(self.conn(), self.root)
    }

    fn current_layout(&self) -> Option<LayoutInfo> {
        let group = keymap::current_group(self.conn()).ok()?;
        self.installed_layouts()
            .ok()?
            .into_iter()
            .find(|l| l.handle == group)
    }

    fn layout_table(&self, info: &LayoutInfo) -> Result<Option<Layout>> {
        keymap::table(self.conn(), info).map(Some)
    }

    fn convert_clipboard(&self, convert: &dyn Fn(&str) -> String) -> Result<bool> {
        let text = self
            .clip
            .fetch_text(self.clip.atoms.CLIPBOARD, Duration::from_secs(1))?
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
        self.clip.offer_text(&out, false)?;
        Ok(true)
    }

    fn foreground_app(&self) -> Option<AppId> {
        self.app_of(self.focus_window().ok()?)
    }

    fn last_app(&self) -> Option<AppId> {
        match self.last_active.load(Ordering::SeqCst) {
            NONE => None,
            w => self.app_of(w),
        }
    }

    fn configure(&self, cfg: Config) {
        *self.cfg.write().unwrap() = Arc::new(cfg);
    }

    fn restore_focus(&self) -> Result<()> {
        let last = self.last_active.load(Ordering::SeqCst);
        let active = || active_window(self.conn(), self.root, &self.clip.atoms);
        if last == NONE || active() == last {
            return Ok(());
        }
        // Source indication 2: a direct user action, like a pager or taskbar.
        let msg = ClientMessageEvent::new(
            32,
            last,
            self.clip.atoms._NET_ACTIVE_WINDOW,
            [2, CURRENT_TIME, NONE, 0, 0],
        );
        self.conn()
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                msg,
            )
            .map_err(os)?;
        self.sync()?;
        let t = Instant::now();
        while active() != last && t.elapsed() < Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn shutdown(&self) {
        self.restore_saved();
        if let Err(e) = self.clip.hand_over() {
            plog!("clipboard hand-over failed: {e}");
        }
    }
}

fn owner_thread(
    conn: &RustConnection,
    root: Window,
    atoms: &Atoms,
    shared: &Shared,
    last_active: &AtomicU32,
) {
    let remember = || {
        let w = active_window(conn, root, atoms);
        if w != NONE && window_pid(conn, w, atoms) != Some(std::process::id()) {
            last_active.store(w, Ordering::SeqCst);
        }
    };
    remember();
    loop {
        match conn.wait_for_event() {
            Ok(Event::SelectionRequest(e)) => clipboard::serve(conn, atoms, shared, &e),
            Ok(Event::SelectionClear(e)) => clipboard::lost(shared, &e),
            Ok(Event::PropertyNotify(e)) if e.atom == atoms._NET_ACTIVE_WINDOW => remember(),
            Ok(_) => {}
            Err(e) => {
                plog!("X connection lost: {e}");
                return;
            }
        }
    }
}

fn cardinal(conn: &RustConnection, w: Window, atom: Atom) -> Option<u32> {
    conn.get_property(false, w, atom, AtomEnum::ANY, 0, 1)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()
}

fn active_window(conn: &RustConnection, root: Window, atoms: &Atoms) -> Window {
    cardinal(conn, root, atoms._NET_ACTIVE_WINDOW).unwrap_or(NONE)
}

fn window_pid(conn: &RustConnection, w: Window, atoms: &Atoms) -> Option<u32> {
    cardinal(conn, w, atoms._NET_WM_PID)
}

/// Lower-case executable name; `comm` (cut at 15 bytes) when the link isn't readable.
fn process_name(pid: u32) -> String {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .or_else(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok())
        .unwrap_or_default()
        .trim()
        .to_lowercase()
}
