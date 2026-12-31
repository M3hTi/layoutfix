//! OS integration for layoutfix (spec §5). One `Platform` trait, one implementation per OS.
//!
//! Rules every implementation follows: wait for the hotkey's modifiers to be released before
//! synthesizing keys; never leave the user's clipboard modified; never log selected text.

use std::time::Duration;

pub use layoutfix_core::Layout;

/// Diagnostics on stderr when `LAYOUTFIX_LOG` is set (tests, debug and release alike).
/// Never user text: only paths taken, lengths, counts, window handles and timings.
macro_rules! plog {
    ($($t:tt)*) => {
        if $crate::log_enabled() {
            eprintln!("[layoutfix-platform] {}", format!($($t)*));
        }
    };
}

pub(crate) fn log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LAYOUTFIX_LOG").is_some())
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use crate::windows::WindowsPlatform;

#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub use crate::x11::{HotkeyError, X11Hotkeys, X11Platform};

pub type Result<T> = std::result::Result<T, Error>;

/// Convert clipboard skips text larger than this (UTF-8 bytes).
pub const MAX_CLIPBOARD_TEXT: usize = 100 * 1024;

#[derive(Debug)]
pub enum Error {
    /// The OS refused (UIPI/elevated target, clipboard held, injection blocked...).
    Os(String),
    /// Not supported on this platform/session.
    Unsupported(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Os(s) => write!(f, "{s}"),
            Error::Unsupported(s) => write!(f, "not supported: {s}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InjectMethod {
    /// Clipboard + Ctrl+V (Ctrl+Shift+V in terminals). Default.
    #[default]
    Paste,
    /// Synthesize Unicode keystrokes. Slower, works where paste is blocked.
    Type,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutInfo {
    /// Windows KLID (`00050429`) or xkb `layout(variant)`.
    pub id: String,
    /// Language tag of the layout (`en`, `fa`), matching `LangModel::id`.
    pub lang: String,
    /// OS handle (HKL on Windows, xkb group index on Linux).
    pub handle: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppId {
    /// Lower-case executable name, e.g. `windowsterminal.exe`.
    pub process: String,
    /// Window class (Windows) / WM_CLASS (X11).
    pub class: String,
    /// The target runs with higher integrity than us: we can't inject into it (UIPI).
    pub elevated: bool,
}

impl AppId {
    /// Is this app in a list of lower-case process names and window classes?
    pub fn is_in(&self, names: &[String]) -> bool {
        let class = self.class.to_lowercase();
        names
            .iter()
            .any(|n| !n.is_empty() && (*n == self.process || *n == class))
    }
}

/// Matches the focused UI Automation element of an embedded terminal (VS Code's xterm.js
/// input, ...). Empty fields match anything; all non-empty fields must match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementRule {
    /// Lower-case executable name.
    pub process: String,
    /// Substring of the element's UIA ClassName (HTML class in Chromium/Electron apps).
    pub class_contains: String,
    /// Prefix of the element's UIA Name (aria-label).
    pub name_prefix: String,
}

impl ElementRule {
    pub fn matches(&self, process: &str, class: &str, name: &str) -> bool {
        (self.process.is_empty() || self.process == process)
            && (self.class_contains.is_empty() || class.contains(&self.class_contains))
            && (self.name_prefix.is_empty() || name.starts_with(&self.name_prefix))
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// How long to wait for the target app to answer Ctrl+C.
    pub copy_timeout: Duration,
    /// Restore the user's clipboard after a fix (spec: always; kept as a setting).
    pub restore_clipboard: bool,
    /// Process names / window classes (lower-case) of terminals. Terminals get no synthesized
    /// keystrokes at all: Ctrl+C can send SIGINT, and a multi-line paste can run commands.
    pub terminals: Vec<String>,
    /// Embedded terminals, recognized by the focused UIA element (same treatment as `terminals`).
    pub terminal_elements: Vec<ElementRule>,
    /// Clipboard markers an app sets when Ctrl+C with no selection copied the whole line:
    /// (registered format or X11 target name, text its data must contain as UTF-8 or UTF-16LE; empty = format
    /// presence is enough).
    /// Such a copy counts as "nothing selected".
    pub line_copy_markers: Vec<(String, String)>,
    /// Try UI Automation before the copy fallback (non-terminals). Off forces the clipboard
    /// path (tests, apps whose UIA selection is wrong). Terminals always use UIA only. Windows only.
    pub uia: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            copy_timeout: Duration::from_millis(300),
            restore_clipboard: true,
            terminals: [
                // Windows: Windows Terminal, conhost, mintty, Alacritty, WezTerm, ConEmu, Tabby, Hyper.
                "windowsterminal.exe",
                "openconsole.exe",
                "conhost.exe",
                "consolewindowclass",
                "mintty.exe",
                "alacritty.exe",
                "wezterm-gui.exe",
                "conemu.exe",
                "conemu64.exe",
                "virtualconsoleclass",
                "tabby.exe",
                "hyper.exe",
                // Linux: executable or WM_CLASS (Terminator, Guake and others run as python3).
                "gnome-terminal-server",
                "gnome-terminal",
                "ptyxis",
                "kgx",
                "org.gnome.console",
                "konsole",
                "yakuake",
                "xfce4-terminal",
                "mate-terminal",
                "lxterminal",
                "qterminal",
                "deepin-terminal",
                "terminology",
                "terminator",
                "tilix",
                "guake",
                "tilda",
                "xterm",
                "uxterm",
                "urxvt",
                "st",
                "st-256color",
                "kitty",
                "alacritty",
                "wezterm-gui",
                "ghostty",
                "com.mitchellh.ghostty",
            ]
            .map(String::from)
            .to_vec(),
            // xterm.js input (VS Code, verified via UIA; also Cursor, Tabby, Hyper). Keyed on the
            // class, not the "Terminal…" aria-label: VS Code's menu-bar button is also named
            // "Terminal", and labels are localized.
            terminal_elements: vec![ElementRule {
                process: String::new(),
                class_contains: "xterm-helper-textarea".into(),
                name_prefix: String::new(),
            }],
            // VS Code: 1.151 puts its data in Chromium's custom MIME format, not a format of its own.
            // Visual Studio / JetBrains: pending an empirical check (ADR 0004).
            // The last one is the Linux name of Chromium's format.
            line_copy_markers: [
                "vscode-editor-data",
                "Chromium Web Custom MIME Data Format",
                "chromium/x-web-custom-data",
            ]
            .map(|f| (f.into(), "\"isFromEmptySelection\":true".into()))
            .to_vec(),
            uia: true,
        }
    }
}

impl Config {
    pub fn is_terminal(&self, app: &AppId) -> bool {
        app.is_in(&self.terminals)
    }

    pub fn is_terminal_element(&self, process: &str, class: &str, name: &str) -> bool {
        self.terminal_elements
            .iter()
            .any(|r| r.matches(process, class, name))
    }
}

/// Does a line-copy format's data contain the marker, as UTF-8 or UTF-16LE (Chromium's custom
/// MIME format holds UTF-16)?
#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn has_marker(data: &[u8], marker: &str) -> bool {
    let utf16: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [marker.as_bytes(), &utf16]
        .iter()
        .any(|m| data.windows(m.len()).any(|w| w == *m))
}

/// What `SelectionSession::replace` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replaced {
    /// The selection was replaced in place and the user's clipboard restored.
    InPlace,
    /// Target is a terminal: the result was put on the clipboard (and left there) for the user
    /// to paste. Documented exception to restoring the clipboard.
    CopiedForTerminal,
}

/// A selection read from the foreground app. Dropping it without `replace` ends the session and
/// restores the user's clipboard, so no early return or panic can leave it emptied.
pub trait SelectionSession {
    fn text(&self) -> &str;
    /// Replaces the selection with `text` (Type mode falls back to Paste for multi-line text).
    fn replace(self: Box<Self>, text: &str, method: InjectMethod) -> Result<Replaced>;
}

pub trait Platform: Send + Sync {
    /// Waits for modifiers to be released, then reads the selection (None if nothing is selected).
    fn read_selection(&self) -> Result<Option<Box<dyn SelectionSession + '_>>>;
    /// Best effort: switch the foreground window's input language to `lang` (`en`, `fa`).
    fn switch_input_layout(&self, lang: &str) -> Result<()>;
    /// Installed layouts in the OS's order.
    fn installed_layouts(&self) -> Result<Vec<LayoutInfo>>;
    /// The layout active in the foreground window, if known.
    fn current_layout(&self) -> Option<LayoutInfo>;
    /// Key table of an installed layout, read from the OS (None if unavailable).
    fn layout_table(&self, info: &LayoutInfo) -> Result<Option<Layout>>;
    /// For exclusions, terminal detection and the elevation check.
    fn foreground_app(&self) -> Option<AppId>;
    /// "Convert clipboard": replaces the clipboard text with `convert(text)` (kept in history,
    /// not uploaded to the cloud clipboard). No keystrokes and no restore: replacing the
    /// clipboard is the intended result. Ok(false) if `convert` changed nothing.
    fn convert_clipboard(&self, convert: &dyn Fn(&str) -> String) -> Result<bool>;
    /// The app `restore_focus` would return to.
    fn last_app(&self) -> Option<AppId> {
        None
    }
    /// Applies new settings, starting with the next call.
    fn configure(&self, cfg: Config);
    /// Re-activate the window that was in front before our tray menu took focus.
    fn restore_focus(&self) -> Result<()> {
        Ok(())
    }
    /// Call before exiting: puts back the user's clipboard if a session is still in flight.
    fn shutdown(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_rules() {
        let c = Config::default();
        assert!(c.is_terminal_element("code.exe", "xterm-helper-textarea", "Terminal 1, pwsh"));
        assert!(c.is_terminal_element("code.exe", "xterm-helper-textarea", "ترمینال ۱"));
        // VS Code's "Terminal" menu-bar button is not a terminal.
        assert!(!c.is_terminal_element("code.exe", "menubar-menu-button", "Terminal"));
        let conhost = AppId {
            process: "cmd.exe".into(),
            class: "ConsoleWindowClass".into(),
            elevated: false,
        };
        assert!(c.is_terminal(&conhost));
        // A window without a readable process or class is in no list, not even one with a blank entry.
        assert!(!AppId::default().is_in(&[String::new()]));
        let notepad = AppId {
            process: "notepad.exe".into(),
            class: "Notepad".into(),
            elevated: false,
        };
        assert!(!c.is_terminal(&notepad));
    }
}
