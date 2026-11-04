//! Phase-0 Wayland spike probe (Linux only). Fills the matrix in docs/adr/0002-wayland-strategy.md.
//! Run each subcommand inside a GNOME-Wayland and a KDE-Wayland session:
//!
//!   wayland-probe env           session info, portal interface versions, /dev/uinput access
//!   wayland-probe primary-wl    read PRIMARY via wl-clipboard-rs (data-control protocols)
//!   wayland-probe primary-x11   read PRIMARY via XWayland (x11rb)
//!   wayland-probe shortcuts     bind Ctrl+Alt+Space via GlobalShortcuts portal, log activations 30 s
//!   wayland-probe type          RemoteDesktop portal: type "ok سلام" into the focused app (persisted permission)
//!   wayland-probe copy-replace  RemoteDesktop + Clipboard portal: Ctrl+C, read, write back, Ctrl+V
//!   wayland-probe layout        layout-switch surfaces: KDE org.kde.keyboard introspection, GNOME gsettings
//!   wayland-probe session-latency     kept-open session vs per-trigger session with restore token
//!   wayland-probe clipboard-restored  is the Clipboard portal still enabled on a token-restored session?
//!
//! Never prints selected text, only lengths.

use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};

use ashpd::{
    desktop::{
        clipboard::{Clipboard, SetSelectionOptions},
        global_shortcuts::{GlobalShortcuts, NewShortcut},
        remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
        PersistMode, Session,
    },
    enumflags2::BitFlags,
};
use futures_util::StreamExt;

type R<T> = Result<T, Box<dyn std::error::Error>>;

#[tokio::main]
async fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let r = match cmd.as_str() {
        "env" => env().await,
        "primary-wl" => primary_wl(),
        "primary-x11" => primary_x11(),
        "shortcuts" => shortcuts().await,
        "type" => type_keys().await,
        "copy-replace" => copy_replace().await,
        "layout" => layout().await,
        "session-latency" => session_latency().await,
        "clipboard-restored" => clipboard_restored().await,
        _ => Err("usage: wayland-probe env|primary-wl|primary-x11|shortcuts|type|copy-replace|layout|session-latency|clipboard-restored".into()),
    };
    match r {
        Ok(()) => println!("RESULT {cmd}: OK"),
        Err(e) => println!("RESULT {cmd}: FAIL — {e}"),
    }
}

async fn env() -> R<()> {
    for v in ["XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "WAYLAND_DISPLAY", "DISPLAY"] {
        println!("{v}={}", std::env::var(v).unwrap_or_default());
    }
    match GlobalShortcuts::new().await {
        Ok(p) => println!("GlobalShortcuts portal version {}", p.version()),
        Err(e) => println!("GlobalShortcuts portal: unavailable ({e})"),
    }
    match RemoteDesktop::new().await {
        Ok(p) => println!(
            "RemoteDesktop portal version {}, devices {:?}",
            p.version(),
            p.available_device_types().await
        ),
        Err(e) => println!("RemoteDesktop portal: unavailable ({e})"),
    }
    match Clipboard::new().await {
        Ok(p) => println!("Clipboard portal version {}", p.version()),
        Err(e) => println!("Clipboard portal: unavailable ({e})"),
    }
    let uinput = std::fs::OpenOptions::new().write(true).open("/dev/uinput");
    println!("/dev/uinput writable without root: {}", uinput.is_ok());
    Ok(())
}

fn primary_wl() -> R<()> {
    use wl_clipboard_rs::paste::{get_contents, ClipboardType, MimeType, Seat};
    let t = Instant::now();
    let (mut pipe, mime) = get_contents(ClipboardType::Primary, Seat::Unspecified, MimeType::Text)?;
    let mut s = String::new();
    pipe.read_to_string(&mut s)?;
    println!("PRIMARY via data-control: {} chars, mime {mime}, {:?}", s.chars().count(), t.elapsed());
    Ok(())
}

fn primary_x11() -> R<()> {
    use x11rb::{
        connection::Connection,
        protocol::{xproto::*, Event},
        CURRENT_TIME, NONE,
    };
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let win = conn.generate_id()?;
    conn.create_window(0, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &Default::default())?;
    let atom = |n: &[u8]| -> R<Atom> { Ok(conn.intern_atom(false, n)?.reply()?.atom) };
    let (primary, utf8, prop) = (atom(b"PRIMARY")?, atom(b"UTF8_STRING")?, atom(b"LAYOUTFIX_SEL")?);
    conn.convert_selection(win, primary, utf8, prop, CURRENT_TIME)?;
    conn.flush()?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(500) {
        if let Some(Event::SelectionNotify(ev)) = conn.poll_for_event()? {
            if ev.property == NONE {
                return Err("selection owner refused / no PRIMARY".into());
            }
            let reply = conn.get_property(true, win, prop, AtomEnum::ANY, 0, u32::MAX)?.reply()?;
            let s = String::from_utf8_lossy(&reply.value);
            println!("PRIMARY via XWayland: {} chars, {:?}", s.chars().count(), t.elapsed());
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("timeout waiting for SelectionNotify".into())
}

async fn shortcuts() -> R<()> {
    let gs = GlobalShortcuts::new().await?;
    let session = gs.create_session(Default::default()).await?;
    let bound = gs
        .bind_shortcuts(
            &session,
            &[NewShortcut::new("smart", "Fix selection (layoutfix)").preferred_trigger("CTRL+ALT+space")],
            None,
            Default::default(),
        )
        .await?
        .response()?;
    for s in bound.shortcuts() {
        println!("bound {} → {:?}", s.id(), s.trigger_description());
    }
    println!("Press the shortcut (any app focused) during the next 30 s…");
    let mut acts = gs.receive_activated().await?;
    let deadline = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(deadline);
    let mut n = 0;
    loop {
        tokio::select! {
            Some(a) = acts.next() => { n += 1; println!("activated {} at {:?}", a.shortcut_id(), a.timestamp()); }
            _ = &mut deadline => break,
        }
    }
    session.close().await?;
    if n == 0 { Err("no activations received".into()) } else { Ok(()) }
}

fn token_path(with_clipboard: bool) -> std::path::PathBuf {
    let base = std::env::var("XDG_CACHE_HOME").unwrap_or_else(|_| format!("{}/.cache", std::env::var("HOME").unwrap_or_default()));
    std::path::PathBuf::from(base).join(if with_clipboard { "layoutfix-probe-token-kbd-clip" } else { "layoutfix-probe-token-kbd" })
}

/// Starts a keyboard RemoteDesktop session, reusing/persisting the restore token.
async fn rd_session(with_clipboard: bool) -> R<(RemoteDesktop, Session<RemoteDesktop>, Option<Clipboard>)> {
    let rd = RemoteDesktop::new().await?;
    let session = rd.create_session(Default::default()).await?;
    let token = std::fs::read_to_string(token_path(with_clipboard)).ok();
    rd.select_devices(
        &session,
        SelectDevicesOptions::default()
            .set_devices(BitFlags::from(DeviceType::Keyboard))
            .set_persist_mode(PersistMode::ExplicitlyRevoked)
            .set_restore_token(token.as_deref()),
    )
    .await?;
    let clip = if with_clipboard {
        let c = Clipboard::new().await?;
        c.request(&session, Default::default()).await?;
        Some(c)
    } else {
        None
    };
    let t = Instant::now();
    let sel = rd.start(&session, None, Default::default()).await?.response()?;
    println!(
        "session started in {:?} (had token: {}, >1 s usually means a dialog was shown); clipboard enabled: {}",
        t.elapsed(),
        token.is_some(),
        sel.is_clipboard_enabled()
    );
    if let Some(tok) = sel.restore_token() {
        std::fs::write(token_path(with_clipboard), tok)?;
    }
    Ok((rd, session, clip))
}

async fn keysym(rd: &RemoteDesktop, s: &Session<RemoteDesktop>, sym: i32, down: bool) -> R<()> {
    let st = if down { KeyState::Pressed } else { KeyState::Released };
    rd.notify_keyboard_keysym(s, sym, st, Default::default()).await?;
    Ok(())
}

/// X keysym for a char: Latin-1 maps directly, everything else via the 0x0100_0000 Unicode range.
fn sym_for(c: char) -> i32 {
    let cp = c as i32;
    if (0x20..=0x7E).contains(&cp) || (0xA0..=0xFF).contains(&cp) { cp } else { 0x0100_0000 | cp }
}

async fn chord(rd: &RemoteDesktop, s: &Session<RemoteDesktop>, mods: &[i32], key: i32) -> R<()> {
    for &m in mods { keysym(rd, s, m, true).await?; }
    keysym(rd, s, key, true).await?;
    keysym(rd, s, key, false).await?;
    for &m in mods.iter().rev() { keysym(rd, s, m, false).await?; }
    Ok(())
}

async fn countdown(what: &str) {
    println!("{what} — 4 s…");
    tokio::time::sleep(Duration::from_secs(4)).await;
}

async fn type_keys() -> R<()> {
    let (rd, s, _) = rd_session(false).await?;
    countdown("Focus a text field").await;
    for c in "ok سلام".chars() {
        let k = sym_for(c);
        keysym(&rd, &s, k, true).await?;
        keysym(&rd, &s, k, false).await?;
    }
    println!("sent keysyms for \"ok سلام\" — check what appeared (Latin only? Persian too?)");
    s.close().await?;
    Ok(())
}

const CTRL_L: i32 = 0xFFE3;
const SHIFT_L: i32 = 0xFFE1;
const MIME: &str = "text/plain;charset=utf-8";

async fn copy_replace() -> R<()> {
    let terminal = std::env::args().any(|a| a == "--terminal");
    let mods: &[i32] = if terminal { &[CTRL_L, SHIFT_L] } else { &[CTRL_L] };
    let (rd, s, clip) = rd_session(true).await?;
    let clip = clip.unwrap();
    let mut owner = Box::pin(clip.receive_selection_owner_changed::<RemoteDesktop>().await?);
    countdown("Select some text in another app and focus it").await;

    let t = Instant::now();
    chord(&rd, &s, mods, 'c' as i32).await?;
    let changed = tokio::time::timeout(Duration::from_millis(500), owner.next()).await;
    println!("SelectionOwnerChanged after copy: {} ({:?})", changed.is_ok(), t.elapsed());
    let fd = clip.selection_read(&s, MIME).await?;
    let mut f = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
    let mut text = String::new();
    f.read_to_string(&mut text)?;
    println!("read clipboard via portal: {} chars ({:?})", text.chars().count(), t.elapsed());

    // Write back a marker and paste it over the selection.
    let mut transfers = Box::pin(clip.receive_selection_transfer::<RemoteDesktop>().await?);
    clip.set_selection(&s, SetSelectionOptions::default().set_mime_types(&[MIME])).await?;
    chord(&rd, &s, mods, 'v' as i32).await?;
    match tokio::time::timeout(Duration::from_millis(1000), transfers.next()).await {
        Ok(Some((_, mime, serial))) => {
            let fd = clip.selection_write(&s, serial).await?;
            let mut f = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
            let ok = f.write_all("[layoutfix ✓ سلام]".as_bytes()).is_ok();
            drop(f);
            clip.selection_write_done(&s, serial, ok).await?;
            println!("SelectionTransfer for {mime}: wrote marker ({:?}); check the target app", t.elapsed());
        }
        _ => println!("no SelectionTransfer within 1 s — paste didn't reach our selection"),
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.close().await?;
    Ok(())
}

async fn layout() -> R<()> {
    let conn = ashpd::zbus::Connection::session().await?;
    let intro: Result<String, _> = conn
        .call_method(Some("org.kde.keyboard"), "/Layouts", Some("org.freedesktop.DBus.Introspectable"), "Introspect", &())
        .await
        .and_then(|m| m.body().deserialize::<String>());
    match intro {
        Ok(xml) => println!("KDE org.kde.keyboard /Layouts introspection:\n{xml}"),
        Err(e) => println!("KDE org.kde.keyboard: not available ({e})"),
    }
    for key in ["sources", "mru-sources", "current"] {
        let out = tokio::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.input-sources", key])
            .output()
            .await;
        match out {
            Ok(o) => println!("gsettings input-sources {key}: {}", String::from_utf8_lossy(&o.stdout).trim()),
            Err(e) => println!("gsettings: {e}"),
        }
    }
    Ok(())
}

/// Kept-open session (one start, N triggers) vs per-trigger session (start/notify/close each time).
/// Shift_L press/release is the no-op "trigger". Run `type` once first so a restore token exists.
async fn session_latency() -> R<()> {
    const N: usize = 5;
    let t = Instant::now();
    let (rd, s, _) = rd_session(false).await?;
    println!("kept-open: initial start {:?}", t.elapsed());
    let mut lat = Vec::new();
    for _ in 0..N {
        let t = Instant::now();
        chord(&rd, &s, &[], SHIFT_L).await?;
        lat.push(t.elapsed());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("kept-open: per-trigger notify latency {lat:?}");
    println!("Session is open for 10 s — LOOK AT THE TOP BAR / SYSTEM TRAY: is a remote-control/screen-sharing indicator shown?");
    tokio::time::sleep(Duration::from_secs(10)).await;
    s.close().await?;

    let mut lat = Vec::new();
    for _ in 0..N {
        let t = Instant::now();
        let (rd, s, _) = rd_session(false).await?;
        chord(&rd, &s, &[], SHIFT_L).await?;
        s.close().await?;
        lat.push(t.elapsed());
    }
    println!("per-trigger (create+select+start+notify+close with token): {lat:?}");
    println!("Did any dialog or indicator flash during the per-trigger runs? Note it in the matrix.");
    Ok(())
}

/// Second start uses the restore token from the first; reports whether clipboard stays enabled.
async fn clipboard_restored() -> R<()> {
    for round in 1..=2 {
        println!("round {round}:");
        let (_rd, s, clip) = rd_session(true).await?;
        let clip = clip.unwrap();
        match clip.selection_read(&s, MIME).await {
            Ok(fd) => {
                let mut f = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
                let mut text = String::new();
                let r = f.read_to_string(&mut text);
                println!("  SelectionRead ok: {} chars ({r:?})", text.chars().count());
            }
            Err(e) => println!("  SelectionRead failed: {e}"),
        }
        s.close().await?;
    }
    Ok(())
}
