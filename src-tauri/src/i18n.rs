//! Strings for the tray, notifications and window title. The settings window uses the same files.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::settings::Language;

type Strings = HashMap<String, String>;

fn strings(lang: Language) -> &'static Strings {
    static EN: OnceLock<Strings> = OnceLock::new();
    static FA: OnceLock<Strings> = OnceLock::new();
    let (cell, json) = match lang {
        Language::En => (&EN, include_str!("../../ui/src/locales/en.json")),
        Language::Fa => (&FA, include_str!("../../ui/src/locales/fa.json")),
    };
    cell.get_or_init(|| serde_json::from_str(json).expect("bundled locale"))
}

/// The string for `key`, with `{name}` replaced by its value.
pub fn tr(lang: Language, key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = strings(lang).get(key).cloned().unwrap_or_default();
    for (name, value) in vars {
        s = s.replace(&format!("{{{name}}}"), value);
    }
    s
}

/// Translates the messages the platform crate writes itself. OS error text is passed through.
pub fn platform_error(lang: Language, e: &layoutfix_platform::Error) -> String {
    let text = e.to_string();
    strings(Language::En)
        .iter()
        .find(|(k, v)| k.starts_with("platform.") && **v == text)
        .map_or(text, |(k, _)| tr(lang, k, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use layoutfix_platform::Error;

    fn placeholders(s: &str) -> Vec<&str> {
        let mut v: Vec<_> = s
            .split('{')
            .skip(1)
            .filter_map(|p| p.split('}').next())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn languages_have_the_same_keys_and_placeholders() {
        let (en, fa) = (strings(Language::En), strings(Language::Fa));
        for (k, v) in en {
            let other = fa.get(k).unwrap_or_else(|| panic!("fa.json lacks {k}"));
            // The Persian text leaves out the Force flip hint on purpose.
            if k != "notice.nothing" {
                assert_eq!(placeholders(v), placeholders(other), "{k}");
            }
        }
        for k in fa.keys() {
            assert!(en.contains_key(k), "en.json lacks {k}");
        }
    }

    /// An unknown key would leave the settings window blank.
    #[test]
    fn keys_used_in_rust_exist() {
        let sources = [
            include_str!("fix.rs"),
            include_str!("hotkeys.rs"),
            include_str!("main.rs"),
            include_str!("settings.rs"),
            include_str!("tray.rs"),
            include_str!("ui.rs"),
        ];
        let mut found = 0;
        for text in sources.iter().flat_map(|s| s.split('"')) {
            let group = text.split('.').next().unwrap_or_default();
            if ["error", "notice", "reason", "tray", "window"].contains(&group)
                && text.contains('.')
                && text.chars().all(|c| c.is_ascii_alphabetic() || c == '.')
            {
                assert!(
                    strings(Language::En).contains_key(text),
                    "unknown key {text}"
                );
                found += 1;
            }
        }
        assert!(found > 30, "found only {found}");
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(
            tr(Language::En, "notice.excluded", &[("app", "code.exe")]),
            "code.exe is on your excluded apps list."
        );
    }

    #[test]
    fn platform_messages_are_translated_and_os_text_is_kept() {
        let e = Error::Os("The clipboard has no text.".into());
        assert_eq!(platform_error(Language::Fa, &e), "کلیپ‌بورد متنی ندارد.");
        let e = Error::Os("Access is denied. (0x80070005)".into());
        assert_eq!(
            platform_error(Language::Fa, &e),
            "Access is denied. (0x80070005)"
        );
    }
}
