//! Clipboard snapshot/restore and delayed-render writes (verified in spikes/win-clipboard).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

use crate::{Error, Result};

pub(super) const CF_TEXT_U: u32 = CF_UNICODETEXT.0 as u32;

/// Text waiting for WM_RENDERFORMAT, and whether the target app asked for it.
pub(super) static PENDING: Mutex<Option<Vec<u8>>> = Mutex::new(None);
pub(super) static RENDERED: AtomicBool = AtomicBool::new(false);
/// (pid, exe) of the process whose GetClipboardData made us render: the target app, or a
/// clipboard listener that got there first. `None` if it opened the clipboard without a window.
pub(super) static RENDER_REQUESTER: Mutex<Option<(u32, String)>> = Mutex::new(None);

fn os(what: &str) -> impl Fn(windows::core::Error) -> Error + '_ {
    move |e| Error::Os(format!("{what}: {e}"))
}

pub(super) fn open(owner: Option<HWND>) -> Result<()> {
    for _ in 0..50 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Err(Error::Os("clipboard is held by another app".into()))
}

fn close() {
    let _ = unsafe { CloseClipboard() };
}

/// GDI-handle and private formats can't be copied as HGLOBAL bytes.
fn is_hglobal_format(f: u32) -> bool {
    !matches!(
        f,
        2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x200..=0x3FF
    )
}

pub(super) struct Snapshot(Vec<(u32, Vec<u8>)>);

impl Snapshot {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

pub(super) fn snapshot() -> Result<Snapshot> {
    open(None)?;
    let mut items = Vec::new();
    let mut f = 0;
    unsafe {
        loop {
            f = EnumClipboardFormats(f);
            if f == 0 {
                break;
            }
            if let (true, Ok(h)) = (is_hglobal_format(f), GetClipboardData(f)) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u8;
                if !p.is_null() {
                    items.push((f, std::slice::from_raw_parts(p, GlobalSize(g)).to_vec()));
                    let _ = GlobalUnlock(g);
                }
            }
        }
    }
    close();
    Ok(Snapshot(items))
}

fn hglobal_from(bytes: &[u8]) -> Result<HANDLE> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(os("GlobalAlloc"))?;
        let p = GlobalLock(g) as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        Ok(HANDLE(g.0))
    }
}

/// Keeps a write out of Win+V history and cloud clipboard. Clipboard must be open.
fn set_exclusion_formats() -> Result<()> {
    let zero = 0u32.to_le_bytes();
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ] {
        unsafe {
            let f = RegisterClipboardFormatW(name);
            SetClipboardData(f, Some(hglobal_from(&zero)?)).map_err(os("SetClipboardData"))?;
        }
    }
    Ok(())
}

/// Puts the snapshot back. Restored data also carries the exclusion formats: it already is in
/// history from when the user copied it.
pub(super) fn restore(s: &Snapshot) -> Result<()> {
    open(None)?;
    unsafe {
        let r = EmptyClipboard().map_err(os("EmptyClipboard"));
        for (f, bytes) in &s.0 {
            // One odd format must not lose the rest.
            if let Ok(h) = hglobal_from(bytes) {
                let _ = SetClipboardData(*f, Some(h));
            }
        }
        if !s.0.is_empty() {
            let _ = set_exclusion_formats();
        }
        close();
        r
    }
}

pub(super) fn clear() -> Result<()> {
    open(None)?;
    let r = unsafe { EmptyClipboard() }.map_err(os("EmptyClipboard"));
    close();
    r
}

pub(super) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub(super) fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// True if any (format, marker) says Ctrl+C copied a whole line because nothing was selected.
/// An empty marker means the format's presence is enough. Clipboard must be open.
fn is_line_copy(markers: &[(String, String)]) -> bool {
    markers.iter().any(|(format, marker)| unsafe {
        let f = RegisterClipboardFormatW(&HSTRING::from(format.as_str()));
        GetClipboardData(f).ok().is_some_and(|h| {
            if marker.is_empty() {
                return true;
            }
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u8;
            let hit =
                !p.is_null() && has_marker(std::slice::from_raw_parts(p, GlobalSize(g)), marker);
            let _ = GlobalUnlock(g);
            hit
        })
    })
}

/// Matches the marker as UTF-8 or UTF-16LE (Chromium's custom MIME format holds UTF-16).
fn has_marker(data: &[u8], marker: &str) -> bool {
    let utf16: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [marker.as_bytes(), &utf16]
        .iter()
        .any(|m| data.windows(m.len()).any(|w| w == *m))
}

/// Reads CF_UNICODETEXT. Returns None for an app's "copy line" on an empty selection.
pub(super) fn read_text(line_copy_markers: &[(String, String)]) -> Result<Option<String>> {
    open(None)?;
    let r = unsafe {
        let empty_sel = is_line_copy(line_copy_markers);
        if empty_sel {
            plog!("copy: a line-copy marker matched, treating it as no selection");
        }
        match (empty_sel, GetClipboardData(CF_TEXT_U)) {
            (false, Ok(h)) => {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u16;
                if p.is_null() {
                    None
                } else {
                    let n = GlobalSize(g) / 2;
                    let v = std::slice::from_raw_parts(p, n);
                    let end = v.iter().position(|&c| c == 0).unwrap_or(n);
                    let s = String::from_utf16_lossy(&v[..end]);
                    let _ = GlobalUnlock(g);
                    Some(s)
                }
            }
            _ => None,
        }
    };
    close();
    Ok(r)
}

/// Offers `text` with delayed rendering, so WM_RENDERFORMAT tells us when the target reads it.
pub(super) fn offer_delayed(owner: HWND, text: &str) -> Result<()> {
    *PENDING.lock().unwrap() = Some(utf16z(text));
    *RENDER_REQUESTER.lock().unwrap() = None;
    RENDERED.store(false, Ordering::SeqCst);
    open(Some(owner))?;
    let r = unsafe {
        EmptyClipboard()
            .map_err(os("EmptyClipboard"))
            .and_then(|_| {
                // NULL handle = delayed rendering; the call reports "failure" with no error set.
                let _ = SetClipboardData(CF_TEXT_U, None);
                set_exclusion_formats()
            })
    };
    close();
    r
}

/// WM_RENDERFORMAT handler body (clipboard is already open by the requesting app).
/// Write the user is meant to keep (terminal result, Convert clipboard): in history, not in the cloud clipboard.
pub(super) fn write_text(text: &str) -> Result<()> {
    let data = hglobal_from(&utf16z(text))?;
    let no_cloud = hglobal_from(&0u32.to_le_bytes())?;
    open(None)?;
    let r = unsafe {
        EmptyClipboard()
            .and_then(|_| SetClipboardData(CF_TEXT_U, Some(data)))
            .and_then(|_| {
                // Stays in Win+V history (the user wants it), but never goes to the cloud clipboard.
                SetClipboardData(
                    RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
                    Some(no_cloud),
                )
            })
    };
    close();
    r.map(|_| ()).map_err(os("SetClipboardData"))
}

/// WM_RENDERALLFORMATS / shutdown: if we still own a delayed format, render it now so the
/// clipboard never ends up with a dangling placeholder.
pub(super) fn render_all(owner: HWND) {
    if PENDING.lock().unwrap().is_none() || open(Some(owner)).is_err() {
        return;
    }
    if unsafe { GetClipboardOwner() }.ok() == Some(owner) {
        render_pending();
    }
    close();
}

pub(super) fn render_pending() {
    // The requester has the clipboard open right now.
    let who = unsafe { GetOpenClipboardWindow() }
        .ok()
        .filter(|h| !h.is_invalid())
        .map(|h| (super::pid_of(h), super::app_of(h).process));
    *RENDER_REQUESTER.lock().unwrap() = who;
    if let Some(bytes) = PENDING.lock().unwrap().as_ref() {
        if let Ok(h) = hglobal_from(bytes) {
            let _ = unsafe { SetClipboardData(CF_TEXT_U, Some(h)) };
        }
    }
    RENDERED.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_default_line_copy(format: &str, data: &[u8]) -> bool {
        crate::Config::default()
            .line_copy_markers
            .iter()
            .any(|(f, m)| f == format && has_marker(data, m))
    }

    #[test]
    fn vscode_line_copy_is_recognized() {
        let json = |empty: bool| {
            format!(r#"{{"version":1,"isFromEmptySelection":{empty},"multicursorText":null}}"#)
        };
        // VS Code 1.151 (observed): Chromium's pickled custom-MIME format, strings in UTF-16.
        let chromium = |empty: bool| -> Vec<u8> {
            let text = format!("vscode-editor-data{}", json(empty));
            let utf16 = text.encode_utf16().flat_map(u16::to_le_bytes);
            [0x38, 3, 0, 0, 1, 0, 0, 0]
                .into_iter()
                .chain(utf16)
                .collect()
        };
        let custom = "Chromium Web Custom MIME Data Format";
        assert!(is_default_line_copy(custom, &chromium(true)));
        assert!(!is_default_line_copy(custom, &chromium(false)));
        // The registered format, UTF-8.
        let own = "vscode-editor-data";
        assert!(is_default_line_copy(own, json(true).as_bytes()));
        assert!(!is_default_line_copy(own, json(false).as_bytes()));
    }
}
