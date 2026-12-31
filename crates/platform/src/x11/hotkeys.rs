//! Global hotkeys, grabbed by physical key. The hotkey plugin looks for a key that types the
//! hotkey's letter, and with only a Persian layout installed there is none.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, Keycode, ModMask, Window};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;

use super::{keymap, os};

#[derive(Debug, PartialEq)]
pub enum HotkeyError {
    /// Another program has it.
    Taken,
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> HotkeyError {
    HotkeyError::Failed(e.to_string())
}

struct Hotkey {
    keys: String,
    code: Keycode,
    mods: ModMask,
    down: bool,
    run: Arc<dyn Fn() + Send + Sync>,
}

/// Hotkeys are written like `control+alt+KeyK`: modifiers, then a W3C key code.
pub struct X11Hotkeys {
    conn: Arc<RustConnection>,
    root: Window,
    active: Arc<Mutex<Vec<Hotkey>>>,
}

/// A grab matches the exact modifiers, and these locks count as modifiers.
fn with_locks(mods: ModMask) -> [ModMask; 4] {
    let (num, caps) = (ModMask::M2, ModMask::LOCK);
    [mods, mods | num, mods | caps, mods | num | caps]
}

fn parse(keys: &str) -> Option<(ModMask, &'static str)> {
    let (mods, key) = keys.rsplit_once('+')?;
    let mut mask = ModMask::default();
    for m in mods.split('+') {
        mask |= match m {
            "shift" => ModMask::SHIFT,
            "control" => ModMask::CONTROL,
            "alt" => ModMask::M1,
            "super" => ModMask::M4,
            _ => return None,
        };
    }
    Some((mask, keymap::key_name(key)?))
}

impl X11Hotkeys {
    pub fn new() -> crate::Result<X11Hotkeys> {
        let (conn, screen) = RustConnection::connect(None).map_err(os)?;
        keymap::init(&conn)?;
        // Without this, holding a key looks like pressing it again and again.
        let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let none = Default::default();
        conn.xkb_per_client_flags(keymap::CORE_KBD, repeat, repeat, none, none, none)
            .map_err(os)?
            .reply()
            .map_err(os)?;
        let h = X11Hotkeys {
            root: conn.setup().roots[screen].root,
            conn: Arc::new(conn),
            active: Arc::default(),
        };
        let (conn, active) = (h.conn.clone(), h.active.clone());
        thread::Builder::new()
            .name("layoutfix-hotkeys".into())
            .spawn(move || listen(&conn, &active))
            .map_err(os)?;
        Ok(h)
    }

    pub fn register(
        &self,
        keys: &str,
        run: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), HotkeyError> {
        let (mods, name) =
            parse(keys).ok_or_else(|| failed("this key isn't supported in a hotkey"))?;
        let code = keymap::keycode(&self.conn, name)
            .map_err(failed)?
            .ok_or_else(|| failed(format!("the keyboard has no {name} key")))?;
        let mut active = self.lock();
        for m in with_locks(mods) {
            let grab = self
                .conn
                .grab_key(false, self.root, m, code, GrabMode::ASYNC, GrabMode::ASYNC)
                .map_err(failed)?;
            if let Err(e) = grab.check() {
                self.ungrab(code, mods);
                return Err(match e {
                    ReplyError::X11Error(e) if e.error_kind == ErrorKind::Access => {
                        HotkeyError::Taken
                    }
                    e => failed(e),
                });
            }
        }
        active.push(Hotkey {
            keys: keys.into(),
            code,
            mods,
            down: false,
            run: Arc::new(run),
        });
        Ok(())
    }

    pub fn unregister(&self, keys: &str) {
        self.remove(|h| h.keys == keys);
    }

    pub fn unregister_all(&self) {
        self.remove(|_| true);
    }

    pub fn is_registered(&self, keys: &str) -> bool {
        self.lock().iter().any(|h| h.keys == keys)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Hotkey>> {
        self.active.lock().unwrap()
    }

    fn remove(&self, which: impl Fn(&Hotkey) -> bool) {
        self.lock().retain(|h| {
            if which(h) {
                self.ungrab(h.code, h.mods);
            }
            !which(h)
        });
    }

    fn ungrab(&self, code: Keycode, mods: ModMask) {
        for m in with_locks(mods) {
            if let Ok(r) = self.conn.ungrab_key(code, self.root, m) {
                let _ = r.check();
            }
        }
    }
}

impl Drop for X11Hotkeys {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

fn listen(conn: &RustConnection, active: &Mutex<Vec<Hotkey>>) {
    let known = ModMask::SHIFT | ModMask::CONTROL | ModMask::M1 | ModMask::M4;
    loop {
        match conn.wait_for_event() {
            Ok(Event::KeyPress(e)) => {
                let mods = u16::from(e.state) & u16::from(known);
                let mut run = None;
                for h in active.lock().unwrap().iter_mut() {
                    if h.code == e.detail && u16::from(h.mods) == mods && !h.down {
                        h.down = true;
                        run = Some(h.run.clone());
                    }
                }
                if let Some(run) = run {
                    run();
                }
            }
            Ok(Event::KeyRelease(e)) => {
                for h in active.lock().unwrap().iter_mut() {
                    h.down &= h.code != e.detail;
                }
            }
            Ok(_) => {}
            Err(e) => {
                plog!("hotkeys: X connection lost: {e}");
                return;
            }
        }
    }
}
