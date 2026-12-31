//! X11 selections. X has no clipboard store: whoever owns a selection answers requests for it, so
//! a thread here serves what we offer, and "restoring" means owning a copy of the user's data.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use super::os;
use crate::{Error, Result};

x11rb::atom_manager! {
    pub(super) Atoms: AtomsCookie {
        CLIPBOARD,
        CLIPBOARD_MANAGER,
        SAVE_TARGETS,
        TARGETS,
        TIMESTAMP,
        MULTIPLE,
        ATOM_PAIR,
        INCR,
        UTF8_STRING,
        TEXT_UTF8: b"text/plain;charset=utf-8",
        // Asks clipboard managers (Klipper and others) not to record the entry.
        PASSWORD_HINT: b"x-kde-passwordManagerHint",
        IMAGE_PNG: b"image/png",
        LAYOUTFIX_DATA,
        _NET_ACTIVE_WINDOW,
        _NET_WM_PID,
    }
}

/// One format of a selection's content.
#[derive(Clone)]
pub(super) struct Item {
    target: Atom,
    type_: Atom,
    format: u8,
    data: Vec<u8>,
}

/// The user's clipboard: every format we could copy. Empty = nothing owned the clipboard.
pub(super) type Snapshot = Vec<Item>;

struct Offer {
    items: Vec<Item>,
    time: Timestamp,
}

#[derive(Default)]
pub(super) struct Shared {
    offer: Mutex<Option<Offer>>,
    /// Windows that read our offered text since the last offer.
    readers: Mutex<Vec<Window>>,
    read: Condvar,
}

/// Serves one selection request on the owner thread's connection.
pub(super) fn serve(conn: &RustConnection, a: &Atoms, shared: &Shared, e: &SelectionRequestEvent) {
    // Obsolete requestors pass no property; ICCCM says to use the target's name.
    let property = if e.property == NONE {
        e.target
    } else {
        e.property
    };
    let ok = if e.target == a.MULTIPLE {
        serve_multiple(conn, a, shared, e.requestor, property)
    } else {
        serve_one(conn, a, shared, e.requestor, e.target, property)
    };
    let reply = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: e.time,
        requestor: e.requestor,
        selection: e.selection,
        target: e.target,
        property: if ok { property } else { NONE },
    };
    let _ = conn.send_event(false, e.requestor, EventMask::NO_EVENT, reply);
    let _ = conn.flush();
}

fn serve_one(
    conn: &RustConnection,
    a: &Atoms,
    shared: &Shared,
    requestor: Window,
    target: Atom,
    property: Atom,
) -> bool {
    let offer = shared.offer.lock().unwrap();
    let Some(offer) = offer.as_ref() else {
        return false;
    };
    if target == a.TARGETS {
        let mut list = vec![a.TARGETS, a.TIMESTAMP, a.MULTIPLE];
        list.extend(offer.items.iter().map(|i| i.target));
        return conn
            .change_property32(
                PropMode::REPLACE,
                requestor,
                property,
                AtomEnum::ATOM,
                &list,
            )
            .is_ok();
    }
    if target == a.TIMESTAMP {
        return conn
            .change_property32(
                PropMode::REPLACE,
                requestor,
                property,
                AtomEnum::INTEGER,
                &[offer.time],
            )
            .is_ok();
    }
    let Some(i) = offer.items.iter().find(|i| i.target == target) else {
        return false;
    };
    let units = i.data.len() / (i.format as usize / 8);
    let ok = conn
        .change_property(
            PropMode::REPLACE,
            requestor,
            property,
            i.type_,
            i.format,
            units as u32,
            &i.data,
        )
        .is_ok();
    if ok && (target == a.UTF8_STRING || target == a.TEXT_UTF8) {
        shared.readers.lock().unwrap().push(requestor);
        shared.read.notify_all();
    }
    ok
}

/// MULTIPLE: the property lists (target, property) pairs; failed ones are set to None.
/// Clipboard managers use it when they take over a quitting app's clipboard.
fn serve_multiple(
    conn: &RustConnection,
    a: &Atoms,
    shared: &Shared,
    requestor: Window,
    property: Atom,
) -> bool {
    let pairs = conn
        .get_property(false, requestor, property, a.ATOM_PAIR, 0, 4096)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect::<Vec<Atom>>()));
    let Some(mut pairs) = pairs else {
        return false;
    };
    for p in pairs.as_chunks_mut::<2>().0 {
        if p[0] == a.MULTIPLE || !serve_one(conn, a, shared, requestor, p[0], p[1]) {
            p[1] = NONE;
        }
    }
    conn.change_property32(PropMode::REPLACE, requestor, property, a.ATOM_PAIR, &pairs)
        .is_ok()
}

/// Another app took the selection. A late event for an ownership we've since renewed is ignored.
pub(super) fn lost(shared: &Shared, e: &SelectionClearEvent) {
    let mut offer = shared.offer.lock().unwrap();
    if offer.as_ref().is_some_and(|o| e.time >= o.time) {
        *offer = None;
    }
}

/// The worker's side: requests data with its own connection and window.
pub(super) struct Clipboard {
    pub conn: Arc<RustConnection>,
    pub atoms: Atoms,
    /// Receives converted selections (PropertyChange events selected).
    pub window: Window,
    /// Owner thread's connection and window.
    pub owner_conn: Arc<RustConnection>,
    pub owner_window: Window,
    pub shared: Arc<Shared>,
}

impl Clipboard {
    pub fn owner(&self, selection: Atom) -> Result<Window> {
        Ok(self
            .conn
            .get_selection_owner(selection)
            .map_err(os)?
            .reply()
            .map_err(os)?
            .owner)
    }

    /// Next event before `deadline`. Only this window's selection traffic arrives here.
    fn next_event(&self, deadline: Instant) -> Result<Option<Event>> {
        loop {
            if let Some(e) = self.conn.poll_for_event().map_err(os)? {
                return Ok(Some(e));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The server's current time, needed to take ownership (ICCCM forbids CurrentTime).
    fn server_time(&self) -> Result<Timestamp> {
        self.conn
            .change_property8(
                PropMode::APPEND,
                self.window,
                self.atoms.TIMESTAMP,
                AtomEnum::STRING,
                &[],
            )
            .map_err(os)?;
        self.conn.flush().map_err(os)?;
        let deadline = Instant::now() + Duration::from_secs(1);
        while let Some(e) = self.next_event(deadline)? {
            if let Event::PropertyNotify(p) = e {
                if p.atom == self.atoms.TIMESTAMP {
                    return Ok(p.time);
                }
            }
        }
        Err(Error::Os("the X server didn't answer".into()))
    }

    /// Asks for an event whenever any app takes the clipboard.
    pub fn watch(&self) -> Result<()> {
        self.conn
            .xfixes_query_version(5, 0)
            .map_err(os)?
            .reply()
            .map_err(|_| Error::Unsupported("the X server has no XFIXES extension"))?;
        self.conn
            .xfixes_select_selection_input(
                self.window,
                self.atoms.CLIPBOARD,
                SelectionEventMask::SET_SELECTION_OWNER,
            )
            .map_err(os)?
            .check()
            .map_err(os)
    }

    /// Drops events that arrived before now.
    pub fn drain(&self) -> Result<()> {
        self.conn.sync().map_err(os)?;
        while self.conn.poll_for_event().map_err(os)?.is_some() {}
        Ok(())
    }

    /// Waits until a window accepted by `is_app` takes the clipboard. Others are ignored: a
    /// clipboard manager may take it at any time.
    pub fn wait_owner(&self, is_app: &dyn Fn(Window) -> bool, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        while let Some(e) = self.next_event(deadline)? {
            if matches!(e, Event::XfixesSelectionNotify(n) if is_app(n.owner)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Converts `selection` to `target`. None if the owner refuses or doesn't answer in time.
    pub fn fetch(&self, selection: Atom, target: Atom, deadline: Instant) -> Result<Option<Item>> {
        let prop = self.atoms.LAYOUTFIX_DATA;
        while self.conn.poll_for_event().map_err(os)?.is_some() {} // leftovers of a timed-out fetch
        self.conn.delete_property(self.window, prop).map_err(os)?;
        self.conn
            .convert_selection(self.window, selection, target, prop, CURRENT_TIME)
            .map_err(os)?;
        self.conn.flush().map_err(os)?;
        loop {
            match self.next_event(deadline)? {
                None => return Ok(None),
                Some(Event::SelectionNotify(e))
                    if e.selection == selection && e.target == target =>
                {
                    if e.property == NONE {
                        return Ok(None);
                    }
                    break;
                }
                Some(_) => {}
            }
        }
        let first = self.take_property()?;
        if first.type_ != self.atoms.INCR {
            return Ok((first.type_ != NONE).then_some(Item {
                target,
                type_: first.type_,
                format: first.format.max(8),
                data: first.value,
            }));
        }
        // INCR: the owner writes a chunk each time we delete the property; an empty one ends it.
        let mut item = Item {
            target,
            type_: NONE,
            format: 8,
            data: Vec::new(),
        };
        loop {
            match self.next_event(deadline)? {
                None => return Ok(None),
                Some(Event::PropertyNotify(e))
                    if e.atom == prop && e.state == Property::NEW_VALUE =>
                {
                    let part = self.take_property()?;
                    if part.value.is_empty() {
                        return Ok((item.type_ != NONE).then_some(item));
                    }
                    item.type_ = part.type_;
                    item.format = part.format.max(8);
                    item.data.extend(part.value);
                }
                Some(_) => {}
            }
        }
    }

    fn take_property(&self) -> Result<GetPropertyReply> {
        self.conn
            .get_property(
                true,
                self.window,
                self.atoms.LAYOUTFIX_DATA,
                AtomEnum::ANY,
                0,
                u32::MAX / 4,
            )
            .map_err(os)?
            .reply()
            .map_err(os)
    }

    pub fn fetch_text(&self, selection: Atom, timeout: Duration) -> Result<Option<String>> {
        if self.owner(selection)? == NONE {
            return Ok(None);
        }
        let item = self.fetch(selection, self.atoms.UTF8_STRING, Instant::now() + timeout)?;
        Ok(item
            .map(|i| String::from_utf8_lossy(&i.data).into_owned())
            .filter(|s| !s.is_empty()))
    }

    fn targets(&self, deadline: Instant) -> Result<Vec<Atom>> {
        Ok(self
            .fetch(self.atoms.CLIPBOARD, self.atoms.TARGETS, deadline)?
            .map(|i| {
                i.data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_ne_bytes(*b))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Data of the first of the named formats that the clipboard has.
    pub fn fetch_named(&self, name: &str, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let atom = self
            .conn
            .intern_atom(true, name.as_bytes())
            .map_err(os)?
            .reply()
            .map_err(os)?
            .atom;
        if atom == NONE {
            return Ok(None);
        }
        let deadline = Instant::now() + timeout;
        if !self.targets(deadline)?.contains(&atom) {
            return Ok(None);
        }
        Ok(self
            .fetch(self.atoms.CLIPBOARD, atom, deadline)?
            .map(|i| i.data))
    }

    /// Copies every format of the user's clipboard so it can be offered again afterwards.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let a = &self.atoms;
        let owner = self.owner(a.CLIPBOARD)?;
        if owner == NONE {
            return Ok(Vec::new());
        }
        if owner == self.owner_window {
            // Already ours (the last fix restored it): no round trip needed.
            let offer = self.shared.offer.lock().unwrap();
            return Ok(offer.as_ref().map(|o| o.items.clone()).unwrap_or_default());
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        let targets = self.targets(deadline)?;
        let mut items: Vec<Item> = Vec::new();
        let mut lost = 0;
        for t in &targets {
            if items.iter().any(|i| i.target == *t) || !self.is_data(*t, &targets)? {
                continue;
            }
            match self.fetch(a.CLIPBOARD, *t, deadline)? {
                // shortcut: formats over the server's request limit (16 MB) aren't kept; serve
                // them with INCR if someone loses a huge image.
                Some(i) if i.data.len() + 64 < self.owner_conn.maximum_request_bytes() => {
                    items.push(i)
                }
                _ => lost += 1,
            }
        }
        plog!(
            "clipboard snapshot: {} formats, {lost} not readable",
            items.len()
        );
        if items.is_empty() {
            // Taking the clipboard now would destroy it: refuse instead.
            return Err(Error::Os(
                "The app that owns the clipboard isn't answering, so it can't be restored.".into(),
            ));
        }
        Ok(items)
    }

    /// False for protocol targets (some have side effects) and for redundant image encodings.
    fn is_data(&self, t: Atom, all: &[Atom]) -> Result<bool> {
        let name = self
            .conn
            .get_atom_name(t)
            .map_err(os)?
            .reply()
            .map_err(os)?
            .name;
        let protocol: [&[u8]; 7] = [
            b"TARGETS",
            b"TIMESTAMP",
            b"MULTIPLE",
            b"SAVE_TARGETS",
            b"DELETE",
            b"INSERT_SELECTION",
            b"INSERT_PROPERTY",
        ];
        let png = self.atoms.IMAGE_PNG;
        // Toolkits offer one image in a dozen encodings and convert on request; PNG is enough.
        let extra_image = name.starts_with(b"image/") && t != png && all.contains(&png);
        Ok(!protocol.contains(&name.as_slice()) && !extra_image)
    }

    fn own(&self, items: Vec<Item>) -> Result<()> {
        let time = self.server_time()?;
        self.shared.readers.lock().unwrap().clear();
        *self.shared.offer.lock().unwrap() = Some(Offer { items, time });
        self.owner_conn
            .set_selection_owner(self.owner_window, self.atoms.CLIPBOARD, time)
            .map_err(os)?
            .check()
            .map_err(os)?;
        if self.owner(self.atoms.CLIPBOARD)? != self.owner_window {
            return Err(Error::Os("couldn't take the clipboard".into()));
        }
        Ok(())
    }

    /// Offers `text`. `temporary` asks clipboard managers not to keep it.
    pub fn offer_text(&self, text: &str, temporary: bool) -> Result<()> {
        let a = &self.atoms;
        let item = |target, type_, data: &[u8]| Item {
            target,
            type_,
            format: 8,
            data: data.to_vec(),
        };
        let mut items = vec![
            item(a.UTF8_STRING, a.UTF8_STRING, text.as_bytes()),
            item(a.TEXT_UTF8, a.TEXT_UTF8, text.as_bytes()),
        ];
        if temporary {
            items.push(item(a.PASSWORD_HINT, a.PASSWORD_HINT, b"secret"));
        }
        self.own(items)
    }

    /// Leaves the clipboard without an owner, as we found it.
    fn clear(&self) -> Result<()> {
        let time = self.server_time()?;
        *self.shared.offer.lock().unwrap() = None;
        self.owner_conn
            .set_selection_owner(NONE, self.atoms.CLIPBOARD, time)
            .map_err(os)?
            .check()
            .map_err(os)
    }

    pub fn restore(&self, s: Snapshot) -> Result<()> {
        if s.is_empty() {
            self.clear()
        } else {
            self.own(s)
        }
    }

    /// Waits until a window accepted by `is_target` has read the offered text.
    pub fn wait_read(&self, is_target: &dyn Fn(Window) -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut readers = self.shared.readers.lock().unwrap();
        loop {
            if readers.iter().any(|w| is_target(*w)) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            readers = self.shared.read.wait_timeout(readers, left).unwrap().0;
        }
    }

    /// Before exiting: hand what we own to the clipboard manager, if the desktop has one. Without
    /// one, the content goes away with us, like for any X11 app.
    pub fn hand_over(&self) -> Result<()> {
        let a = &self.atoms;
        if self.owner(a.CLIPBOARD)? != self.owner_window || self.owner(a.CLIPBOARD_MANAGER)? == NONE
        {
            return Ok(());
        }
        // The manager reads from CLIPBOARD's owner, then answers this request.
        let deadline = Instant::now() + Duration::from_secs(1);
        self.fetch(a.CLIPBOARD_MANAGER, a.SAVE_TARGETS, deadline)?;
        Ok(())
    }
}
