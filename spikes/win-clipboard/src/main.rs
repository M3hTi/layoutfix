//! Phase-0 spike: Windows layout tables, clipboard snapshot/restore, and the
//! hotkey → copy → convert → paste → restore round trip.
//!
//!   win-clipboard-spike dump-layouts   writes out/<KLID>.tsv from ToUnicodeEx
//!   win-clipboard-spike roundtrip      non-destructive clipboard snapshot/restore check
//!   win-clipboard-spike hotkey         Ctrl+Alt+Space flips the selection in the focused app
//!
//! Never prints selected text, only lengths and timings.

use std::{
    collections::HashMap,
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::{w, Interface, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            DataExchange::*,
            LibraryLoader::GetModuleHandleW,
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::CF_UNICODETEXT,
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
            },
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const KLIDS: [&str; 3] = ["00000409", "00000429", "00050429"];
// Scan codes of the main alphanumeric block plus space and the ISO 102nd key.
const SCANCODES: &[u32] = &[
    0x29, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, // ` 1..=
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x2B, // q..] \
    0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, // a..'
    0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, // z../
    0x39, 0x56, // space, OEM_102
];

fn main() -> R<()> {
    match std::env::args().nth(1).as_deref() {
        Some("dump-layouts") => dump_layouts(),
        Some("roundtrip") => roundtrip(),
        Some("hotkey") => hotkey(),
        Some("history") => history(),
        Some("formats") => formats(),
        Some("uia-scan") => uia_scan(),
        _ => {
            eprintln!("usage: win-clipboard-spike dump-layouts|roundtrip|hotkey|history|formats|uia-scan <hwnd>");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- layouts

/// (scancode, vk, [base, shift, altgr]) — each level is the produced string, "" if none,
/// prefixed with "dead:" for dead keys.
type KeyRow = (u32, u32, [String; 3]);

fn installed_hkls() -> Vec<HKL> {
    unsafe {
        let n = GetKeyboardLayoutList(None);
        let mut v = vec![HKL::default(); n as usize];
        GetKeyboardLayoutList(Some(&mut v));
        v
    }
}

/// Loads a KLID without activating it; returns (hkl, was_already_loaded).
fn load_layout(klid: &str) -> R<(HKL, bool)> {
    let before = installed_hkls();
    let hkl = unsafe { LoadKeyboardLayoutW(&HSTRING::from(klid), KLF_NOTELLSHELL)? };
    Ok((hkl, before.contains(&hkl)))
}

fn layout_rows(hkl: HKL) -> Vec<KeyRow> {
    SCANCODES
        .iter()
        .map(|&sc| unsafe {
            let vk = MapVirtualKeyExW(sc, MAPVK_VSC_TO_VK, Some(hkl));
            let mut levels: [String; 3] = Default::default();
            for (i, mods) in [&[][..], &[VK_SHIFT][..], &[VK_CONTROL, VK_MENU][..]].iter().enumerate() {
                let mut ks = [0u8; 256];
                for m in mods.iter() {
                    ks[m.0 as usize] = 0x80;
                }
                let mut buf = [0u16; 8];
                // flag 0x4: don't change the keyboard (dead-key) state; Win10 1607+.
                let rc = ToUnicodeEx(vk, sc, &ks, &mut buf, 0x4, Some(hkl));
                let s = String::from_utf16_lossy(&buf[..rc.unsigned_abs() as usize]);
                levels[i] = if rc < 0 { format!("dead:{s}") } else { s };
            }
            (sc, vk, levels)
        })
        .collect()
}

fn cp(s: &str) -> String {
    if s.is_empty() {
        return "-".into();
    }
    s.chars().map(|c| format!("U+{:04X}", c as u32)).collect::<Vec<_>>().join("+")
}

fn dump_layouts() -> R<()> {
    fs::create_dir_all("out")?;
    for klid in KLIDS {
        let (hkl, already) = load_layout(klid)?;
        let mut out = String::from("# scancode\tvk\tbase\tshift\taltgr\t(codepoints base|shift|altgr)\n");
        for (sc, vk, l) in layout_rows(hkl) {
            out += &format!(
                "0x{sc:02X}\t0x{vk:02X}\t{}\t{}\t{}\t{}|{}|{}\n",
                l[0].replace('\u{200C}', "<ZWNJ>"),
                l[1].replace('\u{200C}', "<ZWNJ>"),
                l[2].replace('\u{200C}', "<ZWNJ>"),
                cp(&l[0]),
                cp(&l[1]),
                cp(&l[2])
            );
        }
        fs::write(format!("out/{klid}.tsv"), out)?;
        println!("{klid}: hkl={:?} already_loaded={already}", hkl.0);
        if !already {
            unsafe { UnloadKeyboardLayout(hkl)? };
        }
    }
    Ok(())
}

/// Naive char-for-char maps (en→fa, fa→en) by scan code, base + shift levels.
fn build_maps() -> R<(HashMap<char, char>, HashMap<char, char>)> {
    let (en, en_loaded) = load_layout("00000409")?;
    // Prefer an installed Persian layout, else Standard.
    let fa = installed_hkls()
        .into_iter()
        .find(|h| (h.0 as usize & 0xFFFF) == 0x0429)
        .map(Ok)
        .unwrap_or_else(|| load_layout("00050429").map(|x| x.0))?;
    let (mut e2f, mut f2e) = (HashMap::new(), HashMap::new());
    for ((_, _, a), (_, _, b)) in layout_rows(en).iter().zip(layout_rows(fa).iter()) {
        for lvl in 0..2 {
            let (mut ca, mut cb) = (a[lvl].chars(), b[lvl].chars());
            if let (Some(x), None, Some(y), None) = (ca.next(), ca.next(), cb.next(), cb.next()) {
                if x != y && !a[lvl].starts_with("dead:") {
                    e2f.entry(x).or_insert(y);
                    f2e.entry(y).or_insert(x);
                }
            }
        }
    }
    let _ = en_loaded;
    Ok((e2f, f2e))
}

// ---------------------------------------------------------------- clipboard

/// GDI-handle and private formats can't be copied as HGLOBAL bytes.
fn is_hglobal_format(f: u32) -> bool {
    !matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x200..=0x3FF)
}

fn open_clipboard(owner: Option<HWND>) -> R<()> {
    for _ in 0..50 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Err("OpenClipboard kept failing".into())
}

struct Snapshot(Vec<(u32, Vec<u8>)>);

fn snapshot() -> R<Snapshot> {
    open_clipboard(None)?;
    let mut items = Vec::new();
    let mut f = 0;
    unsafe {
        loop {
            f = EnumClipboardFormats(f);
            if f == 0 {
                break;
            }
            if !is_hglobal_format(f) {
                continue;
            }
            if let Ok(h) = GetClipboardData(f) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u8;
                if !p.is_null() {
                    items.push((f, std::slice::from_raw_parts(p, GlobalSize(g)).to_vec()));
                    let _ = GlobalUnlock(g);
                }
            }
        }
        CloseClipboard()?;
    }
    Ok(Snapshot(items))
}

fn hglobal_from(bytes: &[u8]) -> R<HANDLE> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let p = GlobalLock(g) as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        Ok(HANDLE(g.0))
    }
}

/// Formats that keep our temporary writes out of Win+V history and cloud sync.
fn set_exclusion_formats() -> R<()> {
    unsafe {
        let zero = 0u32.to_le_bytes();
        for (name, data) in [
            (w!("ExcludeClipboardContentFromMonitorProcessing"), &zero[..]),
            (w!("CanIncludeInClipboardHistory"), &zero[..]),
            (w!("CanUploadToCloudClipboard"), &zero[..]),
        ] {
            let f = RegisterClipboardFormatW(name);
            SetClipboardData(f, Some(hglobal_from(data)?))?;
        }
    }
    Ok(())
}

fn restore(s: &Snapshot) -> R<()> {
    open_clipboard(None)?;
    unsafe {
        EmptyClipboard()?;
        for (f, bytes) in &s.0 {
            // Ignore single-format failures so one odd format can't lose the rest.
            if let Ok(h) = hglobal_from(bytes) {
                let _ = SetClipboardData(*f, Some(h));
            }
        }
        CloseClipboard()?;
    }
    Ok(())
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn write_text(s: &str, owner: Option<HWND>) -> R<()> {
    open_clipboard(owner)?;
    unsafe {
        EmptyClipboard()?;
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(hglobal_from(&utf16z(s))?))?;
        set_exclusion_formats()?;
        CloseClipboard()?;
    }
    Ok(())
}

fn read_text() -> R<Option<String>> {
    open_clipboard(None)?;
    let r = unsafe {
        match GetClipboardData(CF_UNICODETEXT.0 as u32) {
            Ok(h) => {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u16;
                let n = GlobalSize(g) / 2;
                let v = std::slice::from_raw_parts(p, n);
                let end = v.iter().position(|&c| c == 0).unwrap_or(n);
                let s = String::from_utf16_lossy(&v[..end]);
                let _ = GlobalUnlock(g);
                Some(s)
            }
            Err(_) => None,
        }
    };
    unsafe { CloseClipboard()? };
    Ok(r)
}

fn roundtrip() -> R<()> {
    let seq0 = unsafe { GetClipboardSequenceNumber() };
    let snap = snapshot()?;
    println!("snapshot: {} formats, {} bytes", snap.0.len(), snap.0.iter().map(|x| x.1.len()).sum::<usize>());
    let probe = "layoutfix spike ✓ سلام\u{200C}ها";
    write_text(probe, None)?;
    let back = read_text()?;
    println!("write/read unicode text ok: {}", back.as_deref() == Some(probe));
    restore(&snap)?;
    let snap2 = snapshot()?;
    let restored = snap.0.iter().all(|(f, b)| snap2.0.iter().any(|(f2, b2)| f2 == f && b2 == b));
    println!("restore byte-identical for all snapshotted formats: {restored}");
    println!("sequence number advanced: {}", unsafe { GetClipboardSequenceNumber() } != seq0);
    Ok(())
}

// ---------------------------------------------------------------- Win+V history

/// Can an unpackaged Win32 process delete the history entry a forced Ctrl+C created?
/// Simulates the target app's copy with a plain (non-excluded) write of a unique probe string.
fn history() -> R<()> {
    use windows::ApplicationModel::DataTransfer::Clipboard as WinRtClipboard;
    unsafe {
        let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    println!("IsHistoryEnabled: {:?}", WinRtClipboard::IsHistoryEnabled());
    let snap = snapshot()?;
    let probe = format!("layoutfix-history-probe-{}", std::process::id());
    open_clipboard(None)?;
    unsafe {
        EmptyClipboard()?;
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(hglobal_from(&utf16z(&probe))?))?;
        CloseClipboard()?;
    }
    thread::sleep(Duration::from_millis(800)); // let the history service ingest it

    let find = || -> R<(String, Vec<windows::ApplicationModel::DataTransfer::ClipboardHistoryItem>, usize)> {
        let res = WinRtClipboard::GetHistoryItemsAsync()?.join()?;
        let status = format!("{:?}", res.Status()?);
        let items = res.Items()?;
        let mut hit = Vec::new();
        for i in 0..items.Size()? {
            let it = items.GetAt(i)?;
            let c = it.Content()?;
            if c.Contains(&HSTRING::from("Text"))? && c.GetTextAsync()?.join()?.to_string() .starts_with("layoutfix-history-probe-") {
                hit.push(it);
            }
        }
        Ok((status, hit, items.Size()? as usize))
    };

    let t = Instant::now();
    let outcome = match find() {
        Ok((status, hit, n)) => {
            println!("GetHistoryItemsAsync: status={status}, {n} items, probes found={} ({:?})", hit.len(), t.elapsed());
            match hit {
                items if !items.is_empty() => {
                    let t = Instant::now();
                    let r: Vec<_> = items.iter().map(|i| WinRtClipboard::DeleteItemFromHistory(i)).collect();
                    println!("DeleteItemFromHistory → {r:?} ({:?})", t.elapsed());
                    thread::sleep(Duration::from_millis(300));
                    match find() {
                        Ok((_, still, _)) => println!("probe still in history after delete: {}", !still.is_empty()),
                        Err(e) => println!("re-list failed: {e}"),
                    }
                }
                _ => println!("probe not in history — cannot test delete"),
            }
            Ok(())
        }
        Err(e) => {
            println!("GetHistoryItemsAsync failed: {e}");
            Ok(())
        }
    };
    let count = || WinRtClipboard::GetHistoryItemsAsync().and_then(|o| o.join()).and_then(|r| r.Items()?.Size());
    let before = count();
    restore(&snap)?;
    thread::sleep(Duration::from_millis(800));
    println!("restored {} clipboard formats; history items before/after restore: {before:?} → {:?}", snap.0.len(), count());
    outcome
}

// ---------------------------------------------------------------- uia-scan

/// Read-only: walks a window's UIA tree and lists elements that look like embedded terminals
/// (class contains "xterm", or Name starts with "Terminal"). No focus change, no input.
fn uia_scan() -> R<()> {
    use windows::Win32::UI::Accessibility::TreeScope_Descendants;
    let hwnd: usize = std::env::args().nth(2).ok_or("usage: uia-scan <hwnd>")?.parse()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = uia.ElementFromHandle(HWND(hwnd as *mut _))?;
        // Chromium builds its accessibility tree lazily on the first UIA query: ask twice.
        for attempt in 0..2 {
            let all = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
            let n = all.Length()?;
            let mut hits = 0;
            for i in 0..n {
                let el = all.GetElement(i)?;
                let class = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                if class.contains("xterm") || name.starts_with("Terminal") {
                    hits += 1;
                    let text = el.GetCurrentPattern(UIA_TextPatternId).is_ok();
                    let short: String = name.chars().take(70).collect();
                    println!("  class={class:?} controltype={} textpattern={text} name={short:?}", el.CurrentControlType()?.0);
                }
            }
            println!("attempt {attempt}: {n} elements, {hits} terminal-like");
            if hits > 0 {
                break;
            }
            thread::sleep(Duration::from_millis(1500));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- formats

/// Lists what's on the clipboard: format id, name, size. For non-text formats (IDE metadata)
/// also a short printable-ASCII peek, to find "copied a whole line" markers. Text formats are
/// never printed.
fn formats() -> R<()> {
    const TEXT: &[u32] = &[1, 7, 13, 16]; // CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE
    open_clipboard(None)?;
    let mut f = 0;
    unsafe {
        loop {
            f = EnumClipboardFormats(f);
            if f == 0 {
                break;
            }
            let mut name = [0u16; 256];
            let n = GetClipboardFormatNameW(f, &mut name);
            let name = if n > 0 { String::from_utf16_lossy(&name[..n as usize]) } else { format!("<standard {f}>") };
            let (size, peek) = match (is_hglobal_format(f), GetClipboardData(f)) {
                (true, Ok(h)) => {
                    let g = HGLOBAL(h.0);
                    let p = GlobalLock(g) as *const u8;
                    let size = GlobalSize(g);
                    let rich = name.contains("HTML") || name.contains("Rich Text") || name.contains("RTF");
                    let peek = if p.is_null() || TEXT.contains(&f) || rich {
                        String::new()
                    } else {
                        std::slice::from_raw_parts(p, size.min(160)).iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect()
                    };
                    let _ = GlobalUnlock(g);
                    (size, peek)
                }
                _ => (0, String::new()),
            };
            println!("{f:>6}  {name:<55} {size:>7} B  {peek}");
        }
        CloseClipboard()?;
    }
    Ok(())
}

// ---------------------------------------------------------------- input

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    }
}

fn send_ctrl(letter: u16) {
    let k = VIRTUAL_KEY(letter);
    let seq = [key(VK_CONTROL, false), key(k, false), key(k, true), key(VK_CONTROL, true)];
    unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
}

const MODS: [VIRTUAL_KEY; 5] = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];

/// Waits until the hotkey's modifiers are physically up; on timeout sends key-ups.
fn wait_modifiers_released(timeout: Duration) -> (Duration, bool) {
    let t = Instant::now();
    while t.elapsed() < timeout {
        if MODS.iter().all(|m| unsafe { GetAsyncKeyState(m.0 as i32) } as u16 & 0x8000 == 0) {
            return (t.elapsed(), true);
        }
        thread::sleep(Duration::from_millis(5));
    }
    let ups: Vec<INPUT> = MODS.iter().map(|&m| key(m, true)).collect();
    unsafe { SendInput(&ups, std::mem::size_of::<INPUT>() as i32) };
    (t.elapsed(), false)
}

// ---------------------------------------------------------------- UIA

fn uia_selection() -> R<Option<String>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let el = uia.GetFocusedElement()?;
        let Ok(p) = el.GetCurrentPattern(UIA_TextPatternId) else { return Ok(None) };
        let Ok(tp) = p.cast::<IUIAutomationTextPattern>() else { return Ok(None) };
        let ranges = tp.GetSelection()?;
        let mut s = String::new();
        for i in 0..ranges.Length()? {
            s += &ranges.GetElement(i)?.GetText(-1)?.to_string();
        }
        Ok((!s.is_empty()).then_some(s))
    }
}

// ---------------------------------------------------------------- hotkey flow

static HWND_OWNER: OnceLock<usize> = OnceLock::new();
static PENDING: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static RENDERED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_RENDERFORMAT if wp.0 as u32 == CF_UNICODETEXT.0 as u32 => {
            // Clipboard is already open by the requesting app; just hand over the data.
            if let Some(bytes) = PENDING.lock().unwrap().as_ref() {
                if let Ok(hm) = hglobal_from(bytes) {
                    let _ = unsafe { SetClipboardData(CF_UNICODETEXT.0 as u32, Some(hm)) };
                }
            }
            RENDERED.store(true, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_HOTKEY => {
            if !BUSY.swap(true, Ordering::SeqCst) {
                thread::spawn(|| {
                    if let Err(e) = fix_flow() {
                        println!("flow error: {e}");
                    }
                    BUSY.store(false, Ordering::SeqCst);
                });
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

fn convert(s: &str, maps: &(HashMap<char, char>, HashMap<char, char>)) -> String {
    let fa_like = s.chars().any(|c| maps.1.contains_key(&c) && !c.is_ascii());
    let m = if fa_like { &maps.1 } else { &maps.0 };
    s.chars().map(|c| *m.get(&c).unwrap_or(&c)).collect()
}

fn fix_flow() -> R<()> {
    let owner = HWND(*HWND_OWNER.get().unwrap() as *mut _);
    let (waited, released) = wait_modifiers_released(Duration::from_millis(1500));
    println!("--- hotkey: modifiers released={released} after {waited:?}");

    let t = Instant::now();
    match uia_selection() {
        Ok(Some(s)) => println!("UIA TextPattern selection: {} chars in {:?}", s.chars().count(), t.elapsed()),
        Ok(None) => println!("UIA: no TextPattern selection ({:?})", t.elapsed()),
        Err(e) => println!("UIA error: {e}"),
    }

    let snap = snapshot()?;
    open_clipboard(None)?;
    unsafe {
        EmptyClipboard()?;
        CloseClipboard()?;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    let t = Instant::now();
    send_ctrl(b'C' as u16);
    let mut text = None;
    while t.elapsed() < Duration::from_millis(300) {
        if unsafe { GetClipboardSequenceNumber() } != seq {
            text = read_text()?;
            if text.is_some() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    let copy_ms = t.elapsed();
    let Some(text) = text else {
        println!("copy: nothing after {copy_ms:?}; restoring clipboard");
        return restore(&snap);
    };
    println!("copy: {} chars after {copy_ms:?}", text.chars().count());

    let out = convert(&text, &build_maps()?);
    *PENDING.lock().unwrap() = Some(utf16z(&out));
    RENDERED.store(false, Ordering::SeqCst);
    // Delayed rendering: WM_RENDERFORMAT tells us exactly when the target app reads it.
    open_clipboard(Some(owner))?;
    unsafe {
        EmptyClipboard()?;
        let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, None);
        set_exclusion_formats()?;
        CloseClipboard()?;
    }
    let early = RENDERED.load(Ordering::SeqCst);
    let t = Instant::now();
    send_ctrl(b'V' as u16);
    while !RENDERED.load(Ordering::SeqCst) && t.elapsed() < Duration::from_millis(1000) {
        thread::sleep(Duration::from_millis(2));
    }
    let rendered = RENDERED.load(Ordering::SeqCst);
    println!("paste: rendered={rendered} (before paste sent: {early}) after {:?}", t.elapsed());
    thread::sleep(Duration::from_millis(50));
    restore(&snap)?;
    *PENDING.lock().unwrap() = None;
    println!("restored {} clipboard formats", snap.0.len());
    Ok(())
}

fn hotkey() -> R<()> {
    unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null())?;
        let class = w!("layoutfix_spike");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() });
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0,
            Some(HWND_MESSAGE), None, Some(hinst.into()), None,
        )?;
        HWND_OWNER.set(hwnd.0 as usize).unwrap();
        // Another app may own Ctrl+Alt+Space (seen on the dev machine); fall back to adding Shift.
        let name = if RegisterHotKey(Some(hwnd), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok() {
            "Ctrl+Alt+Space"
        } else {
            println!("Ctrl+Alt+Space is taken by another app; using Ctrl+Alt+Shift+Space.");
            RegisterHotKey(Some(hwnd), 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_SPACE.0 as u32)?;
            "Ctrl+Alt+Shift+Space"
        };
        println!("{name} registered. Select text in any app and press it. Ctrl+C here to quit.");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
