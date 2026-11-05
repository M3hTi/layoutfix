//! Keyboard layouts as data: physical key (xkb key name) → output string per shift level,
//! and layout pairs that convert text typed on one layout into what the same keys give on the other.

use std::collections::{HashMap, HashSet};

/// Max readings generated for one string; the scorer picks among them.
pub const MAX_READINGS: usize = 8;

/// Windows set-1 scan code → xkb key name, for building layouts from `ToUnicodeEx` at runtime.
#[rustfmt::skip]
pub const WIN_SCANCODES: &[(u16, &str)] = &[
    (0x39, "SPCE"), (0x29, "TLDE"),
    (0x02, "AE01"), (0x03, "AE02"), (0x04, "AE03"), (0x05, "AE04"), (0x06, "AE05"), (0x07, "AE06"),
    (0x08, "AE07"), (0x09, "AE08"), (0x0A, "AE09"), (0x0B, "AE10"), (0x0C, "AE11"), (0x0D, "AE12"),
    (0x10, "AD01"), (0x11, "AD02"), (0x12, "AD03"), (0x13, "AD04"), (0x14, "AD05"), (0x15, "AD06"),
    (0x16, "AD07"), (0x17, "AD08"), (0x18, "AD09"), (0x19, "AD10"), (0x1A, "AD11"), (0x1B, "AD12"),
    (0x2B, "BKSL"),
    (0x1E, "AC01"), (0x1F, "AC02"), (0x20, "AC03"), (0x21, "AC04"), (0x22, "AC05"), (0x23, "AC06"),
    (0x24, "AC07"), (0x25, "AC08"), (0x26, "AC09"), (0x27, "AC10"), (0x28, "AC11"),
    (0x2C, "AB01"), (0x2D, "AB02"), (0x2E, "AB03"), (0x2F, "AB04"), (0x30, "AB05"), (0x31, "AB06"),
    (0x32, "AB07"), (0x33, "AB08"), (0x34, "AB09"), (0x35, "AB10"),
    (0x56, "LSGT"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct KeyEntry {
    /// xkb key name, e.g. `AD01`.
    pub pos: String,
    /// Output for [base, shift]; `None` if the key produces nothing (or a dead key).
    pub levels: [Option<String>; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub id: String,
    /// In priority order: when two keys produce the same output, the earlier one wins.
    pub keys: Vec<KeyEntry>,
}

impl Layout {
    /// Parses the bundled TSV format: `KEY<TAB>base<TAB>shift[<TAB># comment]`, levels as
    /// `U+XXXX` codepoints joined by `+`, or `-` for none.
    pub fn parse(id: &str, tsv: &str) -> Result<Layout, String> {
        let mut keys = Vec::new();
        for (n, line) in tsv.lines().enumerate() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 3 {
                return Err(format!("{id}:{}: expected KEY, base, shift", n + 1));
            }
            let level = |s: &str| -> Result<Option<String>, String> {
                if s == "-" {
                    return Ok(None);
                }
                s.split('+')
                    .filter(|p| *p != "U")
                    .map(|h| {
                        u32::from_str_radix(h, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or_else(|| format!("{id}:{}: bad codepoint {h}", n + 1))
                    })
                    .collect::<Result<String, _>>()
                    .map(Some)
            };
            keys.push(KeyEntry {
                pos: f[0].to_string(),
                levels: [level(f[1])?, level(f[2])?],
            });
        }
        Ok(Layout {
            id: id.to_string(),
            keys,
        })
    }
}

/// Which layout of a pair a piece of text was typed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    A,
    B,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::A => Side::B,
            Side::B => Side::A,
        }
    }
    fn i(self) -> usize {
        self as usize
    }
}

/// Two layouts joined on physical key position. Side A and B are symmetric; nothing here is fa/en specific.
#[derive(Debug, Clone)]
pub struct LayoutPair {
    pub ids: [String; 2],
    /// maps[side]: output on `side` → outputs of the same key on the other side, in priority order.
    maps: [HashMap<String, Vec<String>>; 2],
    max_len: [usize; 2],
    /// Letters produced only by this side's layout (script detection).
    letters: [HashSet<char>; 2],
    /// Per side: text char → equivalent char to also try (e.g. Arabic ي → Persian ی).
    equivalents: [HashMap<char, char>; 2],
}

impl LayoutPair {
    /// `equivalents_b`: chars that may appear in side-B text but should also be read as another
    /// char of layout B (normalization variants); tried after exact readings.
    pub fn new(a: &Layout, b: &Layout, equivalents_b: &[(char, char)]) -> LayoutPair {
        let mut maps: [HashMap<String, Vec<String>>; 2] = Default::default();
        let mut outputs: [HashSet<char>; 2] = Default::default();
        let b_keys: HashMap<&str, &KeyEntry> = b.keys.iter().map(|k| (k.pos.as_str(), k)).collect();
        for (side, layout) in [(Side::A, a), (Side::B, b)] {
            for k in &layout.keys {
                for s in k.levels.iter().flatten() {
                    outputs[side.i()].extend(s.chars());
                }
            }
        }
        for ka in &a.keys {
            let Some(kb) = b_keys.get(ka.pos.as_str()) else {
                continue;
            };
            for lvl in 0..2 {
                let (Some(oa), Some(ob)) = (&ka.levels[lvl], &kb.levels[lvl]) else {
                    continue;
                };
                for (src, dst, side) in [(oa, ob, Side::A), (ob, oa, Side::B)] {
                    // Whitespace never converts (but ZWNJ → space is fine).
                    if src.chars().all(char::is_whitespace) {
                        continue;
                    }
                    // Brackets convert by meaning: RTL layouts put the mirrored glyph on the key
                    // (Shift+9 types `)`), but logical `(سلام)` is what renders right (UBA pairs).
                    let dst = if is_mirror_pair(src, dst) || KEPT.contains(&src.as_str()) {
                        src
                    } else {
                        dst
                    };
                    let alts = maps[side.i()].entry(src.clone()).or_default();
                    if !alts.contains(dst) {
                        alts.push(dst.clone());
                    }
                }
            }
        }
        let max_len = [0, 1].map(|i| maps[i].keys().map(|k| k.chars().count()).max().unwrap_or(1));
        let letters = [0, 1].map(|i| {
            outputs[i]
                .iter()
                .filter(|c| c.is_alphabetic() && !outputs[1 - i].contains(c))
                .copied()
                .collect::<HashSet<char>>()
        });
        let mut equivalents: [HashMap<char, char>; 2] = Default::default();
        equivalents[1] = equivalents_b.iter().copied().collect();
        let mut pair = LayoutPair {
            ids: [a.id.clone(), b.id.clone()],
            maps,
            max_len,
            letters,
            equivalents,
        };
        // Equivalent chars count as letters of their side too.
        for &(from, _) in equivalents_b {
            pair.letters[1].insert(from);
        }
        pair
    }

    /// The side whose layout exclusively produces this letter, if any.
    pub fn side_of_letter(&self, c: char) -> Option<Side> {
        if self.letters[0].contains(&c) {
            Some(Side::A)
        } else if self.letters[1].contains(&c) {
            Some(Side::B)
        } else {
            None
        }
    }

    /// The first (most likely) reading of a single char typed on `from`, if it has one.
    pub fn convert_char(&self, c: char, from: Side) -> Option<&str> {
        let mut buf = [0u8; 4];
        let key: &str = c.encode_utf8(&mut buf);
        self.maps[from.i()]
            .get(key)
            .map(|v| v[0].as_str())
            .or_else(|| {
                let e = self.equivalents[from.i()].get(&c)?;
                let key: &str = e.encode_utf8(&mut buf);
                self.maps[from.i()].get(key).map(|v| v[0].as_str())
            })
    }

    /// True if `c` typed on `from` corresponds to a letter on the other layout.
    pub fn converts_to_letter(&self, c: char, from: Side) -> bool {
        self.convert_char(c, from)
            .is_some_and(|s| s.chars().all(char::is_alphabetic))
    }

    /// Most likely conversion of `s` typed on `from`: longest key match first, first alternative.
    pub fn convert(&self, s: &str, from: Side) -> String {
        self.readings(s, from, 1)
            .pop()
            .unwrap_or_else(|| s.to_string())
    }

    /// Up to `limit` distinct readings of `s` typed on `from`, most likely first.
    /// Exact readings come first, then readings of the equivalence-folded text.
    pub fn readings(&self, s: &str, from: Side, limit: usize) -> Vec<String> {
        let chars: Vec<char> = s.chars().collect();
        let mut out = Vec::new();
        self.dfs(&chars, 0, from, &mut String::new(), &mut out, limit);
        let eq = &self.equivalents[from.i()];
        if chars.iter().any(|c| eq.contains_key(c)) {
            let folded: Vec<char> = chars.iter().map(|c| *eq.get(c).unwrap_or(c)).collect();
            let mut more = Vec::new();
            self.dfs(&folded, 0, from, &mut String::new(), &mut more, limit);
            for r in more {
                if out.len() < limit && !out.contains(&r) {
                    out.push(r);
                }
            }
        }
        out
    }

    // shortcut: plain DFS truncated at `limit`, so with many ambiguous spots the later readings vary
    // first; fine while alternatives are rare (multi-char keys, duplicate outputs). Upgrade to a
    // best-first search if a layout pair ever has many ambiguous outputs.
    fn dfs(
        &self,
        s: &[char],
        i: usize,
        from: Side,
        acc: &mut String,
        out: &mut Vec<String>,
        limit: usize,
    ) {
        if out.len() >= limit {
            return;
        }
        if i == s.len() {
            if !out.contains(acc) {
                out.push(acc.clone());
            }
            return;
        }
        let map = &self.maps[from.i()];
        let mut matched = false;
        for len in (1..=self.max_len[from.i()].min(s.len() - i)).rev() {
            let key: String = s[i..i + len].iter().collect();
            if let Some(alts) = map.get(&key) {
                matched = true;
                for alt in alts {
                    let n = acc.len();
                    acc.push_str(alt);
                    self.dfs(s, i + len, from, acc, out, limit);
                    acc.truncate(n);
                }
            }
        }
        if !matched {
            acc.push(s[i]);
            self.dfs(s, i + 1, from, acc, out, limit);
            acc.pop();
        }
    }

    /// All (source char, first reading) pairs of single-char outputs on `from`, for tests.
    pub fn single_char_mappings(&self, from: Side) -> Vec<(char, String)> {
        let mut v: Vec<(char, String)> = self.maps[from.i()]
            .iter()
            .filter(|(k, _)| k.chars().count() == 1)
            .map(|(k, alts)| (k.chars().next().unwrap(), alts[0].clone()))
            .collect();
        v.sort();
        v
    }
}

/// Which Persian layout the user types on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersianVariant {
    /// ISIRI 9147, Windows KLID 00050429.
    Standard,
    /// Windows KLID 00000429.
    Legacy,
}

pub const US: &str = include_str!("../layouts/us.tsv");
pub const FA_STANDARD: &str = include_str!("../layouts/fa-standard.tsv");
pub const FA_LEGACY: &str = include_str!("../layouts/fa-legacy.tsv");

/// Bidi-mirrored bracket pairs (Unicode Bidi_Mirroring_Glyph).
/// Chars that keep their meaning instead of converting by key. Standard's Shift+' types `؛`,
/// but a `"` in mixed text (`git commit -m "..."`) is a quote.
const KEPT: &[&str] = &["\""];

const MIRRORS: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»')];

fn is_mirror_pair(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (a.chars(), b.chars());
    match (x.next(), x.next(), y.next(), y.next()) {
        (Some(p), None, Some(q), None) => MIRRORS
            .iter()
            .any(|&(o, c)| (p, q) == (o, c) || (p, q) == (c, o)),
        _ => false,
    }
}

/// Arabic code points that appear in Persian text but map to Persian layout keys.
pub const PERSIAN_EQUIVALENTS: &[(char, char)] = &[('ي', 'ی'), ('ك', 'ک'), ('ى', 'ی')];

/// The bundled en-US ↔ Persian pair (side A = English, side B = Persian).
pub fn bundled_pair(variant: PersianVariant) -> LayoutPair {
    let us = Layout::parse("us", US).expect("bundled us layout");
    let fa = match variant {
        PersianVariant::Standard => Layout::parse("fa-standard", FA_STANDARD),
        PersianVariant::Legacy => Layout::parse("fa-legacy", FA_LEGACY),
    }
    .expect("bundled fa layout");
    LayoutPair::new(&us, &fa, PERSIAN_EQUIVALENTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_char_key_yields_both_readings() {
        let pair = bundled_pair(PersianVariant::Standard);
        // Shift+4 on Standard is "ریال"; the same text is also v d h g key by key.
        let r = pair.readings("ریال", Side::B, MAX_READINGS);
        assert_eq!(r[0], "$");
        assert!(r.contains(&"vdhg".to_string()), "{r:?}");
    }

    #[test]
    fn synthetic_lam_alef_key() {
        // xkb-style layout where one key types "لا" (lam-alef), as some Persian layouts do.
        let a = Layout::parse(
            "a",
            "AC05\tU+0067\tU+0047\nAC06\tU+0068\tU+0048\nAB05\tU+0062\tU+0042",
        )
        .unwrap();
        let b = Layout::parse(
            "b",
            "AC05\tU+0644\t-\nAC06\tU+0627\t-\nAB05\tU+0630\tU+0644+U+0627",
        )
        .unwrap();
        let pair = LayoutPair::new(&a, &b, &[]);
        let r = pair.readings("لا", Side::B, MAX_READINGS);
        assert_eq!(r, vec!["B".to_string(), "gh".to_string()]);
    }

    #[test]
    fn arabic_yeh_folds_to_persian_key() {
        // Standard has ي on Shift+D: exact key first, folded ی (d) second.
        let pair = bundled_pair(PersianVariant::Standard);
        assert_eq!(
            pair.readings("علي", Side::B, MAX_READINGS),
            vec!["ugD".to_string(), "ugd".to_string()]
        );
        // Standard has ك on Shift+Z; folded it reads as ک (;).
        assert_eq!(
            pair.readings("ك", Side::B, MAX_READINGS),
            vec!["Z".to_string(), ";".to_string()]
        );
        // Legacy has ي on Shift+X: exact first, folded second.
        let legacy = bundled_pair(PersianVariant::Legacy);
        assert_eq!(
            legacy.readings("ي", Side::B, MAX_READINGS),
            vec!["X".to_string(), "d".to_string()]
        );
    }

    #[test]
    fn scancode_table_covers_bundled_keys() {
        let us = Layout::parse("us", US).unwrap();
        for k in &us.keys {
            assert!(WIN_SCANCODES.iter().any(|(_, n)| *n == k.pos), "{}", k.pos);
        }
    }
}
