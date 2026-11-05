//! Spec §3 property: every printable char with a mapping round-trips en→fa→en and fa→en→fa.
//! The mapped set is finite (~100 chars per side), so this checks all of them instead of sampling.
//!
//! Exception: when the target layout types the same output on two keys/levels, the way back is
//! ambiguous and information is lost. Then the original must be among the alternative readings,
//! and the collision must be one of the known ones below.

use layoutfix_core::{bundled_pair, PersianVariant, Side};

/// (variant, en char) whose Persian output is also typed by another key on that layout.
const KNOWN_COLLISIONS: &[(PersianVariant, char)] = &[
    (PersianVariant::Standard, 'B'), // Shift+B and Shift+Space both type ZWNJ (reads back as space)
    (PersianVariant::Standard, 'X'), // x and Shift+X both type ط
    (PersianVariant::Standard, '~'), // ` and Shift+` both type ZWJ
];

// `"` converts by key in the tables (Standard Shift+' ↔ ؛), so it round-trips. Keeping a
// paired `"` as a quote is a detection rule (detect.rs `PAIRED`), not a table exception.

#[test]
fn every_mapped_char_round_trips() {
    let mut failures = Vec::new();
    let mut collisions = Vec::new();
    for v in [PersianVariant::Standard, PersianVariant::Legacy] {
        let pair = bundled_pair(v);
        for from in [Side::A, Side::B] {
            for (c, out) in pair.single_char_mappings(from) {
                // ZWNJ types as a plain space on English keys and can't be recovered (spec §3).
                if out.chars().all(char::is_whitespace) {
                    continue;
                }
                let back = pair.readings(&out, from.other(), 8);
                if back[0] == c.to_string() {
                    continue;
                }
                if back.len() > 1 && back.contains(&c.to_string()) {
                    collisions.push((v, c));
                } else {
                    failures.push(format!(
                        "{v:?} {from:?}: {c:?} (U+{:04X}) → {out:?} → {back:?}",
                        c as u32
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} round-trip failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(collisions, KNOWN_COLLISIONS, "collision set changed");
}

#[test]
fn mapped_set_is_not_trivially_small() {
    for v in [PersianVariant::Standard, PersianVariant::Legacy] {
        let pair = bundled_pair(v);
        assert!(pair.single_char_mappings(Side::A).len() >= 90, "{v:?}");
        assert!(pair.single_char_mappings(Side::B).len() >= 70, "{v:?}");
    }
}
