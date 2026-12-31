//! App settings: what they are, which values are allowed, and the settings file.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use layoutfix_platform::InjectMethod;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    En,
    Fa,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VariantSetting {
    /// Use whichever Persian layout is installed (Standard if both).
    Auto,
    Standard,
    Legacy,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "InjectMethod", rename_all = "camelCase")]
enum InjectDef {
    Paste,
    Type,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub language: Language,
    pub notify_on_fix: bool,
    pub hotkey_smart: String,
    pub hotkey_flip: String,
    /// "Convert clipboard" hotkey; unset by default.
    pub hotkey_clipboard: Option<String>,
    #[serde(with = "InjectDef")]
    pub inject: InjectMethod,
    pub restore_clipboard: bool,
    pub copy_timeout_ms: u32,
    /// Switch the OS input language to the layout the user evidently meant.
    pub switch_layout_after_fix: bool,
    pub persian_variant: VariantSetting,
    pub convert_digits: bool,
    pub ignored_words: Vec<String>,
    /// Lower-case process names or window classes.
    pub excluded_apps: Vec<String>,
    /// Added to the built-in terminal list, which always applies.
    pub extra_terminals: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Language::En,
            notify_on_fix: false,
            hotkey_smart: "ctrl+alt+space".into(),
            hotkey_flip: "ctrl+alt+shift+space".into(),
            hotkey_clipboard: None,
            inject: InjectMethod::Paste,
            restore_clipboard: true,
            copy_timeout_ms: 300,
            switch_layout_after_fix: false,
            persian_variant: VariantSetting::Auto,
            convert_digits: true,
            ignored_words: Vec::new(),
            excluded_apps: Vec::new(),
            extra_terminals: Vec::new(),
        }
    }
}

/// Setting name (as in the file) → locale key of what's wrong with it.
pub type Errors = BTreeMap<String, String>;

impl Settings {
    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => unreachable!("settings are a JSON object"),
        }
    }

    /// Reads each entry on its own: a missing, unknown or invalid one keeps its default.
    pub fn from_map(stored: &Map<String, Value>) -> Settings {
        let mut good = Settings::default();
        for (name, value) in stored {
            let mut m = good.to_map();
            m.insert(name.clone(), value.clone());
            if let Ok(s) = serde_json::from_value(Value::Object(m)) {
                good = s;
            }
        }
        good.checked(&Settings::default()).0
    }

    /// `self` with every value that isn't allowed put back to `old`, and why.
    /// `old` must be valid.
    pub fn checked(mut self, old: &Settings) -> (Settings, Errors) {
        let mut errors = Errors::new();
        if !(100..=2000).contains(&self.copy_timeout_ms) {
            self.copy_timeout_ms = old.copy_timeout_ms;
            errors.insert("copyTimeoutMs".into(), "error.timeout".into());
        }

        let before = old.hotkeys();
        let mut keys = self.hotkeys();
        for (i, name) in ["hotkeySmart", "hotkeyFlip", "hotkeyClipboard"]
            .into_iter()
            .enumerate()
        {
            if keys[i] == before[i] {
                continue;
            }
            let error = match &keys[i] {
                Some(k) => shortcut_error(k)
                    .or_else(|| clashes(&keys, i).then_some("error.shortcutDuplicate")),
                None => None,
            };
            if let Some(e) = error {
                keys[i] = before[i].clone();
                errors.insert(name.into(), e.into());
            }
        }
        // Only a hand-edited file gets here: going back to one old value hit another new one.
        if (0..3).any(|i| clashes(&keys, i)) {
            keys = before;
        }
        let [smart, flip, clipboard] = keys;
        self.hotkey_smart = smart.unwrap_or_default();
        self.hotkey_flip = flip.unwrap_or_default();
        self.hotkey_clipboard = clipboard;

        let words = self.ignored_words.iter().flat_map(|w| w.split_whitespace());
        self.ignored_words = tidy(words.map(String::from));
        let lower = |v: &[String]| tidy(v.iter().map(|a| a.trim().to_lowercase()));
        self.excluded_apps = lower(&self.excluded_apps);
        self.extra_terminals = lower(&self.extra_terminals);
        (self, errors)
    }

    fn hotkeys(&self) -> [Option<String>; 3] {
        [
            Some(self.hotkey_smart.clone()),
            Some(self.hotkey_flip.clone()),
            self.hotkey_clipboard.clone(),
        ]
    }

    pub fn platform_config(&self) -> layoutfix_platform::Config {
        let mut c = layoutfix_platform::Config {
            copy_timeout: Duration::from_millis(self.copy_timeout_ms.into()),
            restore_clipboard: self.restore_clipboard,
            ..Default::default()
        };
        c.terminals.extend(self.extra_terminals.iter().cloned());
        c
    }
}

/// Is shortcut `i` the same as another one? They may be written differently.
fn clashes(keys: &[Option<String>; 3], i: usize) -> bool {
    let parsed = |k: &Option<String>| k.as_ref()?.parse::<Shortcut>().ok();
    let this = parsed(&keys[i]);
    this.is_some() && (0..3).any(|j| j != i && parsed(&keys[j]) == this)
}

/// Drops blanks and repeats (ignoring case).
fn tidy(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items.filter(|i| !i.is_empty()) {
        if !out.iter().any(|o| o.to_lowercase() == item.to_lowercase()) {
            out.push(item);
        }
    }
    out
}

/// Locale key of what's wrong with a shortcut on its own.
fn shortcut_error(keys: &str) -> Option<&'static str> {
    let Ok(k) = keys.parse::<Shortcut>() else {
        return Some("error.shortcutInvalid");
    };
    if !k
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
    {
        return Some("error.shortcutModifier");
    }
    // A fix sends these two itself, and would start the next fix.
    if k.mods == Modifiers::CONTROL && matches!(k.key, Code::KeyC | Code::KeyV) {
        return Some("error.shortcutReserved");
    }
    None
}

/// `ctrl+alt+KeyJ` → `Ctrl+Alt+J`.
pub fn pretty_shortcut(keys: &str) -> String {
    keys.split('+')
        .map(|k| {
            let k = k
                .strip_prefix("Key")
                .or_else(|| k.strip_prefix("Digit"))
                .unwrap_or(k);
            let mut c = k.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Moves a settings file that isn't a JSON object out of the way (`settings.json.bad`), because the
/// store plugin would ignore it and later overwrite it. Returns true if it did.
pub fn set_aside_if_damaged(path: &Path) -> bool {
    // Missing: first start. Unreadable: nothing we could move either.
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    serde_json::from_slice::<Map<String, Value>>(&bytes).is_err()
        && std::fs::rename(path, path.with_extension("json.bad")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn survives_a_round_trip() {
        let s = Settings {
            language: Language::Fa,
            hotkey_clipboard: Some("ctrl+alt+KeyV".into()),
            inject: InjectMethod::Type,
            persian_variant: VariantSetting::Legacy,
            ignored_words: vec!["xkcd".into()],
            ..Settings::default()
        };
        assert_eq!(Settings::from_map(&s.to_map()), s);
    }

    #[test]
    fn a_bad_entry_only_loses_itself() {
        let s = Settings::from_map(&map(json!({
            "language": "klingon",
            "copyTimeoutMs": 5,
            "restoreClipboard": "yes",
            "hotkeySmart": "banana",
            "someFutureSetting": 1,
            "notifyOnFix": true,
            "hotkeyFlip": "ctrl+alt+KeyF",
            "excludedApps": ["code.exe"],
        })));
        assert_eq!(
            s,
            Settings {
                notify_on_fix: true,
                hotkey_flip: "ctrl+alt+KeyF".into(),
                excluded_apps: vec!["code.exe".into()],
                ..Settings::default()
            }
        );
    }

    #[test]
    fn a_file_with_clashing_shortcuts_ends_up_without_a_clash() {
        // Smart fix took Force flip's default, and Force flip is invalid.
        let s = Settings::from_map(&map(json!({
            "hotkeySmart": "ctrl+alt+shift+space",
            "hotkeyFlip": "",
        })));
        assert_ne!(
            s.hotkey_smart.parse::<Shortcut>().unwrap(),
            s.hotkey_flip.parse::<Shortcut>().unwrap()
        );
    }

    #[test]
    fn rejected_values_keep_the_old_one() {
        let old = Settings {
            copy_timeout_ms: 500,
            hotkey_smart: "ctrl+alt+KeyJ".into(),
            ..Settings::default()
        };
        for ms in [0, 99, 2001] {
            let new = Settings {
                copy_timeout_ms: ms,
                notify_on_fix: true,
                ..old.clone()
            };
            let (s, e) = new.checked(&old);
            assert_eq!((s.copy_timeout_ms, s.notify_on_fix), (500, true));
            assert_eq!(e["copyTimeoutMs"], "error.timeout");
        }
        for (keys, error) in [
            ("KeyJ", "error.shortcutModifier"),
            ("shift+KeyJ", "error.shortcutModifier"),
            ("F5", "error.shortcutModifier"),
            ("ctrl+KeyC", "error.shortcutReserved"),
            ("ctrl+v", "error.shortcutReserved"),
            ("ctrl+Banana", "error.shortcutInvalid"),
            ("ctrl+alt", "error.shortcutInvalid"),
            ("", "error.shortcutInvalid"),
            // Force flip's shortcut, written differently.
            ("alt+shift+ctrl+Space", "error.shortcutDuplicate"),
        ] {
            let new = Settings {
                hotkey_smart: keys.into(),
                ..old.clone()
            };
            let (s, e) = new.checked(&old);
            assert_eq!(s, old, "{keys}");
            assert_eq!(e["hotkeySmart"], error, "{keys}");
        }
        let new = Settings {
            hotkey_clipboard: Some("ctrl+alt+j".into()),
            ..old.clone()
        };
        let (s, e) = new.checked(&old);
        assert_eq!(s.hotkey_clipboard, None);
        assert_eq!(e["hotkeyClipboard"], "error.shortcutDuplicate");
    }

    #[test]
    fn good_shortcuts_are_accepted() {
        for keys in ["ctrl+alt+KeyJ", "super+KeyJ", "ctrl+shift+KeyC", "alt+F5"] {
            let new = Settings {
                hotkey_smart: keys.into(),
                ..Settings::default()
            };
            let (s, e) = new.checked(&Settings::default());
            assert_eq!((s.hotkey_smart.as_str(), e.len()), (keys, 0));
        }
    }

    #[test]
    fn lists_are_tidied() {
        let new = Settings {
            ignored_words: ["  xkcd ", "foo bar", "", "XKCD"]
                .map(String::from)
                .to_vec(),
            excluded_apps: [" Code.EXE", "code.exe", " "].map(String::from).to_vec(),
            extra_terminals: ["My Term"].map(String::from).to_vec(),
            ..Settings::default()
        };
        let (s, e) = new.checked(&Settings::default());
        assert_eq!(s.ignored_words, ["xkcd", "foo", "bar"]);
        assert_eq!(s.excluded_apps, ["code.exe"]);
        assert_eq!(s.extra_terminals, ["my term"]);
        assert!(e.is_empty());
    }

    #[test]
    fn platform_config_keeps_the_built_in_terminals() {
        let s = Settings {
            copy_timeout_ms: 700,
            restore_clipboard: false,
            extra_terminals: vec!["myterm".into()],
            ..Settings::default()
        };
        let (c, d) = (s.platform_config(), layoutfix_platform::Config::default());
        assert_eq!(c.copy_timeout, Duration::from_millis(700));
        assert!(!c.restore_clipboard);
        assert_eq!(c.terminals[..d.terminals.len()], d.terminals[..]);
        assert_eq!(c.terminals.last().unwrap(), "myterm");
    }

    #[test]
    fn shortcuts_read_well() {
        assert_eq!(pretty_shortcut("ctrl+alt+space"), "Ctrl+Alt+Space");
        assert_eq!(pretty_shortcut("ctrl+shift+KeyJ"), "Ctrl+Shift+J");
        assert_eq!(pretty_shortcut("alt+Digit1"), "Alt+1");
    }

    #[test]
    fn damaged_files_are_kept_aside() {
        let dir = std::env::temp_dir().join(format!("layoutfix-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, bad) = (dir.join("settings.json"), dir.join("settings.json.bad"));
        assert!(!set_aside_if_damaged(&file), "a missing file is normal");
        std::fs::write(&file, r#"{"language":"fa"}"#).unwrap();
        assert!(!set_aside_if_damaged(&file));
        assert!(file.exists());
        for text in ["", "{\"language\":", "[]"] {
            std::fs::write(&file, text).unwrap();
            assert!(set_aside_if_damaged(&file), "{text:?}");
            assert!(!file.exists());
            assert_eq!(std::fs::read_to_string(&bad).unwrap(), text);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
