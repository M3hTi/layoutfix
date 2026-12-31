//! Keyboard layouts from the X server's live XKB keymap: whatever the user configured, including
//! variants and custom symbols files, without linking libxkbcommon.

use layoutfix_core::layout::{KeyEntry, WIN_SCANCODES};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;
use xkeysym::Keysym;

use super::os;
use crate::{Layout, LayoutInfo, Result};

const CORE_KBD: xkb::DeviceSpec = 256; // XkbUseCoreKbd

pub(super) fn init(conn: &RustConnection) -> Result<()> {
    conn.xkb_use_extension(1, 0)
        .map_err(os)?
        .reply()
        .map_err(os)?;
    Ok(())
}

/// Configured layouts in group order, from the root window's `_XKB_RULES_NAMES`.
pub(super) fn installed(conn: &RustConnection, root: Window) -> Result<Vec<LayoutInfo>> {
    let atom = conn
        .intern_atom(false, b"_XKB_RULES_NAMES")
        .map_err(os)?
        .reply()
        .map_err(os)?
        .atom;
    let r = conn
        .get_property(false, root, atom, AtomEnum::STRING, 0, 1024)
        .map_err(os)?
        .reply()
        .map_err(os)?;
    Ok(parse_rules_names(&r.value))
}

/// `rules \0 model \0 layouts \0 variants \0 options \0`, layouts and variants comma-separated.
fn parse_rules_names(value: &[u8]) -> Vec<LayoutInfo> {
    let text = String::from_utf8_lossy(value);
    let fields: Vec<&str> = text.split('\0').collect();
    let list = |i: usize| fields.get(i).copied().unwrap_or("").split(',');
    let mut variants = list(3);
    list(2)
        .enumerate()
        .map(|(group, layout)| (group, layout, variants.next().unwrap_or("")))
        .filter(|(_, layout, _)| !layout.is_empty())
        .map(|(group, layout, variant)| LayoutInfo {
            id: if variant.is_empty() {
                layout.to_string()
            } else {
                format!("{layout}({variant})")
            },
            lang: lang_of(layout, variant),
            handle: group as u64,
        })
        .collect()
}

fn lang_of(layout: &str, variant: &str) -> String {
    match (layout, variant) {
        // xkb files Kurdish, Azerbaijani and Avestan layouts under `ir` too.
        ("ir", "" | "pes" | "pes_keypad" | "winkeys") => "fa".into(),
        ("us" | "gb" | "au" | "nz" | "za" | "ie", _) => "en".into(),
        _ => format!("x-{layout}"),
    }
}

pub(super) fn current_group(conn: &RustConnection) -> Result<u64> {
    let s = conn
        .xkb_get_state(CORE_KBD)
        .map_err(os)?
        .reply()
        .map_err(os)?;
    Ok(u8::from(s.group) as u64)
}

pub(super) fn lock_group(conn: &RustConnection, group: u64) -> Result<()> {
    let none = Default::default();
    conn.xkb_latch_lock_state(
        CORE_KBD,
        none,
        none,
        true,
        xkb::Group::from(group as u8),
        none,
        false,
        0,
    )
    .map_err(os)?
    .check()
    .map_err(os)
}

/// Base and Shift outputs of one group, by xkb key name.
pub(super) fn table(conn: &RustConnection, info: &LayoutInfo) -> Result<Layout> {
    let map = conn
        .xkb_get_map(
            CORE_KBD,
            xkb::MapPart::KEY_TYPES | xkb::MapPart::KEY_SYMS,
            xkb::MapPart::from(0u16),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            xkb::VMod::from(0u16),
            0,
            0,
            0,
            0,
            0,
            0,
        )
        .map_err(os)?
        .reply()
        .map_err(os)?;
    let names = conn
        .xkb_get_names(CORE_KBD, xkb::NameDetail::KEY_NAMES)
        .map_err(os)?
        .reply()
        .map_err(os)?;
    let syms = map.map.syms_rtrn.unwrap_or_default();
    let types = map.map.types_rtrn.unwrap_or_default();
    let key_names = names.value_list.key_names.unwrap_or_default();
    let keys = WIN_SCANCODES
        .iter()
        .filter_map(|&(_, pos)| {
            let i = key_names
                .iter()
                .position(|n| n.name.split(|b| *b == 0).next() == Some(pos.as_bytes()))?;
            let keycode = names.first_key as usize + i;
            let key = syms.get(keycode.checked_sub(map.first_key_sym as usize)?)?;
            // Keys with fewer groups than the keymap (Space on many layouts) repeat theirs.
            let groups = (key.group_info & 0x0F) as usize;
            if groups == 0 {
                return None;
            }
            let group = info.handle as usize % groups;
            // A one-level key (Space on `us`) gives the same output with Shift. `width` isn't its
            // level count: it's the widest of the key's groups.
            let kind =
                types.get((key.kt_index[group] as usize).checked_sub(map.first_type as usize)?)?;
            let level = |l: usize| {
                let l = l.min((kind.num_levels as usize).saturating_sub(1));
                let sym = *key.syms.get(group * key.width as usize + l)?;
                Keysym::new(sym).key_char().map(String::from)
            };
            Some(KeyEntry {
                pos: pos.to_string(),
                levels: [level(0), level(1)],
            })
        })
        .collect();
    Ok(Layout {
        id: info.id.clone(),
        keys,
    })
}

#[cfg(test)]
mod tests {
    use super::parse_rules_names;

    #[test]
    fn rules_names_give_layouts_in_group_order() {
        let v =
            parse_rules_names(b"evdev\0pc105\0us,ir,ir,de\0,winkeys,ku\0grp:alt_shift_toggle\0");
        let got: Vec<_> = v
            .iter()
            .map(|l| (l.id.as_str(), l.lang.as_str(), l.handle))
            .collect();
        assert_eq!(
            got,
            [
                ("us", "en", 0),
                ("ir(winkeys)", "fa", 1),
                ("ir(ku)", "x-ir", 2),
                ("de", "x-de", 3)
            ]
        );
        assert!(parse_rules_names(b"").is_empty());
    }
}
