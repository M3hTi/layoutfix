//! App settings. Phase 2 uses the defaults; Phase 5 persists them with tauri-plugin-store
//! and edits them in the settings window.

use layoutfix_platform::InjectMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Standard/Legacy are chosen in the settings UI (Phase 5).
pub enum VariantSetting {
    /// Use whichever Persian layout is installed (Standard if both).
    Auto,
    Standard,
    Legacy,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub hotkey_smart: String,
    pub hotkey_flip: String,
    /// "Convert clipboard" hotkey; unset by default (Phase 5 lets the user pick one).
    pub hotkey_clipboard: Option<String>,
    pub inject: InjectMethod,
    pub persian_variant: VariantSetting,
    pub convert_digits: bool,
    pub threshold: f32,
    /// Switch the OS input language to the layout the user evidently meant.
    pub switch_layout_after_fix: bool,
    pub notify_on_fix: bool,
    pub platform: layoutfix_platform::Config,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // shortcut: env overrides until the Phase 5 settings UI can change hotkeys.
            hotkey_smart: std::env::var("LAYOUTFIX_HOTKEY_SMART")
                .unwrap_or_else(|_| "ctrl+alt+space".into()),
            hotkey_flip: std::env::var("LAYOUTFIX_HOTKEY_FLIP")
                .unwrap_or_else(|_| "ctrl+alt+shift+space".into()),
            hotkey_clipboard: std::env::var("LAYOUTFIX_HOTKEY_CLIPBOARD").ok(),
            inject: InjectMethod::Paste,
            persian_variant: VariantSetting::Auto,
            convert_digits: true,
            threshold: layoutfix_core::Options::default().threshold,
            switch_layout_after_fix: false,
            notify_on_fix: false,
            platform: layoutfix_platform::Config::default(),
        }
    }
}
