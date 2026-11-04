//! Per-language scoring: frequency dictionary (behind the `Dictionary` trait), character trigram
//! model for out-of-dictionary words, normalization and light Persian morphology.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Word lookup. `word` is already normalized by the owning `LangModel`.
pub trait Dictionary: Send + Sync {
    /// Log-scaled frequency in `[0, 1]` (1 = most frequent), `None` if absent.
    fn lookup(&self, word: &str) -> Option<f32>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `HashMap` dictionary built from a FrequencyWords-style list (`word count` per line).
pub struct FreqDict {
    map: HashMap<Box<str>, f32>,
}

impl FreqDict {
    /// Normalizes each entry, drops those `accept` rejects, sums counts of entries that normalize alike.
    pub fn from_list(
        list: &str,
        normalize: fn(&str) -> (String, usize),
        accept: fn(&str) -> bool,
    ) -> FreqDict {
        let mut counts: HashMap<Box<str>, u64> = HashMap::new();
        for line in list.lines() {
            let Some((w, c)) = line.rsplit_once(' ') else {
                continue;
            };
            let Ok(c) = c.trim().parse::<u64>() else {
                continue;
            };
            let (w, _) = normalize(w);
            if !w.is_empty() && accept(&w) {
                *counts.entry(w.into_boxed_str()).or_default() += c;
            }
        }
        let (lo, hi) = counts
            .values()
            .fold((u64::MAX, 1), |(lo, hi), &c| (lo.min(c), hi.max(c)));
        let (llo, lhi) = ((lo.max(1) as f32).ln(), (hi as f32).ln());
        let span = (lhi - llo).max(1e-6);
        let map = counts
            .into_iter()
            .map(|(w, c)| (w, ((c as f32).ln() - llo) / span))
            .collect();
        FreqDict { map }
    }

    /// Iterates entries for training other models.
    fn entries(&self) -> impl Iterator<Item = (&str, f32)> {
        self.map.iter().map(|(k, v)| (&**k, *v))
    }
}

impl Dictionary for FreqDict {
    fn lookup(&self, word: &str) -> Option<f32> {
        self.map.get(word).copied()
    }
    fn len(&self) -> usize {
        self.map.len()
    }
}

/// Character trigram model with add-k smoothing over `^^word$`.
pub struct Trigrams {
    tri: HashMap<[char; 3], f32>,
    bi: HashMap<[char; 2], f32>,
    vocab: f32,
}

const K: f32 = 0.1;

impl Trigrams {
    /// Trains on dictionary words, each weighted by (1 + its log-frequency).
    fn train<'a>(words: impl Iterator<Item = (&'a str, f32)>) -> Trigrams {
        let (mut tri, mut bi) = (HashMap::new(), HashMap::new());
        let mut chars = std::collections::HashSet::new();
        for (w, f) in words {
            let p = padded(w);
            chars.extend(p.iter().copied());
            for t in p.windows(3) {
                *tri.entry([t[0], t[1], t[2]]).or_insert(0.0) += 1.0 + f;
                *bi.entry([t[0], t[1]]).or_insert(0.0) += 1.0 + f;
            }
        }
        Trigrams {
            tri,
            bi,
            vocab: chars.len() as f32,
        }
    }

    /// Mean natural-log probability per trigram (≈ -2 for typical words, ≲ -6 for gibberish).
    pub fn avg_logp(&self, w: &str) -> f32 {
        let p = padded(w);
        let n = p.len().saturating_sub(2).max(1) as f32;
        p.windows(3)
            .map(|t| {
                let c3 = self.tri.get(&[t[0], t[1], t[2]]).copied().unwrap_or(0.0);
                let c2 = self.bi.get(&[t[0], t[1]]).copied().unwrap_or(0.0);
                ((c3 + K) / (c2 + K * self.vocab)).ln()
            })
            .sum::<f32>()
            / n
    }
}

fn padded(w: &str) -> Vec<char> {
    let mut v = vec!['^', '^'];
    v.extend(w.chars());
    v.push('$');
    v
}

/// Where a score came from (for `--explain`).
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Dict,
    Morph(String),
    Trigram,
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub value: f32,
    pub source: Source,
}

/// Scale: dictionary words 5..10, morphological matches 4.5..7.5, trigram-only 0..5,
/// minus `MARK_PENALTY` per stripped mark (harakat/tatweel from typing Shift on a Persian layout).
const MARK_PENALTY: f32 = 1.5;
// Trigram mapping: avg log-prob → 0..5. Calibrated on the golden tests (see ADR 0003).
const TRI_FLOOR: f32 = -6.0;
const TRI_SCALE: f32 = 1.6;

pub struct LangModel {
    pub id: &'static str,
    dict: Box<dyn Dictionary>,
    tri: Trigrams,
    /// Returns (normalized word for lookup, number of stripped marks).
    pub normalize: fn(&str) -> (String, usize),
    prefixes: &'static [&'static str],
    suffixes: &'static [&'static str],
    /// ZWNJ-join rules applied to converted output: (left words, right words).
    pub zwnj_left: &'static [&'static str],
    pub zwnj_right: &'static [&'static str],
}

impl LangModel {
    pub fn score(&self, word: &str) -> Score {
        let (w, marks) = (self.normalize)(word);
        let penalty = marks as f32 * MARK_PENALTY;
        if w.is_empty() {
            return Score {
                value: 0.0,
                source: Source::Empty,
            };
        }
        if let Some(f) = self.dict.lookup(&w) {
            return Score {
                value: 5.0 + 5.0 * f - penalty,
                source: Source::Dict,
            };
        }
        let tri = ((self.tri.avg_logp(&w) - TRI_FLOOR) * TRI_SCALE).clamp(0.0, 5.0);
        if let Some((stem, f)) = self.morph(&w) {
            let v = 4.5 + 3.0 * f;
            if v > tri {
                return Score {
                    value: v - penalty,
                    source: Source::Morph(stem),
                };
            }
        }
        Score {
            value: tri - penalty,
            source: Source::Trigram,
        }
    }

    /// Is the (normalized) word in the dictionary?
    pub fn contains(&self, word: &str) -> bool {
        self.dict.lookup(&(self.normalize)(word).0).is_some()
    }

    /// Strip one prefix and/or one suffix; the stem must be ≥ 2 chars and in the dictionary.
    fn morph(&self, w: &str) -> Option<(String, f32)> {
        let mut best: Option<(String, f32)> = None;
        let pres = std::iter::once("").chain(self.prefixes.iter().copied());
        for p in pres {
            let Some(rest) = w.strip_prefix(p) else {
                continue;
            };
            for s in std::iter::once("").chain(self.suffixes.iter().copied()) {
                if p.is_empty() && s.is_empty() {
                    continue;
                }
                let Some(stem) = rest.strip_suffix(s) else {
                    continue;
                };
                if stem.chars().count() < 2 {
                    continue;
                }
                if let Some(f) = self.dict.lookup(stem) {
                    if best.as_ref().is_none_or(|b| f > b.1) {
                        best = Some((stem.to_string(), f));
                    }
                }
            }
        }
        best
    }

    pub fn dict_len(&self) -> usize {
        self.dict.len()
    }
}

/// Trim chars that aren't letters/marks from both ends (keeps interior apostrophes etc).
fn trim_edges(s: &str) -> &str {
    s.trim_matches(|c: char| !c.is_alphabetic())
}

pub fn normalize_en(w: &str) -> (String, usize) {
    (trim_edges(w).to_lowercase(), 0)
}

fn is_persian_mark(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}')
}

/// Arabic ي/ك/ى → Persian ی/ک, strip harakat and tatweel (counted), drop ZWNJ.
/// Tanvin after alef (`اً` in لطفاً، حتماً) is normal Persian spelling, so it isn't counted.
pub fn normalize_fa(w: &str) -> (String, usize) {
    let mut marks = 0;
    let mut prev = '\0';
    let s: String = trim_edges(w)
        .chars()
        .filter_map(|c| {
            let after_alef = prev == 'ا';
            prev = c;
            match c {
                'ي' | 'ى' => Some('ی'),
                'ك' => Some('ک'),
                '\u{200C}' => None,
                '\u{064B}' if after_alef => None,
                c if is_persian_mark(c) => {
                    marks += 1;
                    None
                }
                c => Some(c),
            }
        })
        .collect();
    (s, marks)
}

fn accept_en(w: &str) -> bool {
    w.chars().all(|c| c.is_ascii_lowercase() || c == '\'')
}

fn accept_fa(w: &str) -> bool {
    w.chars()
        .all(|c| ('\u{0600}'..='\u{06FF}').contains(&c) && c.is_alphabetic())
}

const EN_LIST: &str = include_str!("../data/en_50k.txt");
const FA_LIST: &str = include_str!("../data/fa_50k.txt");

fn build(
    list: &str,
    normalize: fn(&str) -> (String, usize),
    accept: fn(&str) -> bool,
) -> (Box<dyn Dictionary>, Trigrams) {
    let dict = FreqDict::from_list(list, normalize, accept);
    let tri = Trigrams::train(dict.entries());
    (Box::new(dict), tri)
}

/// English model, built on first use.
pub fn english() -> &'static LangModel {
    static M: OnceLock<LangModel> = OnceLock::new();
    M.get_or_init(|| {
        let (dict, tri) = build(EN_LIST, normalize_en, accept_en);
        LangModel {
            id: "en",
            dict,
            tri,
            normalize: normalize_en,
            prefixes: &[],
            // Contractions aren't in the list: "it's" scores via "it", "don't" via "do".
            suffixes: &["n't", "'s", "'re", "'ll", "'ve", "'d", "'m", "'t"],
            zwnj_left: &[],
            zwnj_right: &[],
        }
    })
}

/// Persian model, built on first use.
pub fn persian() -> &'static LangModel {
    static M: OnceLock<LangModel> = OnceLock::new();
    M.get_or_init(|| {
        let (dict, tri) = build(FA_LIST, normalize_fa, accept_fa);
        LangModel {
            id: "fa",
            dict,
            tri,
            normalize: normalize_fa,
            prefixes: &["نمی", "می", "ب", "ن"],
            suffixes: &[
                "ترین", "های", "ها", "مان", "تان", "شان", "تر", "ام", "ات", "اش", "ست", "ی",
            ],
            zwnj_left: &["می", "نمی"],
            zwnj_right: &["ها", "های"],
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization() {
        assert_eq!(normalize_fa("كتابي"), ("کتابی".to_string(), 0));
        assert_eq!(normalize_fa("مَدرسه‌ها"), ("مدرسهها".to_string(), 1));
        assert_eq!(normalize_en("Hello,"), ("hello".to_string(), 0));
        assert_eq!(normalize_fa("لطفاً"), ("لطفا".to_string(), 0));
        assert_eq!(normalize_fa("لًطف"), ("لطف".to_string(), 1));
    }

    #[test]
    fn dictionary_and_morphology() {
        let fa = persian();
        assert_eq!(fa.score("سلام").source, Source::Dict);
        assert_eq!(
            fa.score("مدرسه\u{200C}تان").source,
            Source::Morph("مدرسه".into())
        );
        assert!(english().score("hello").value > 8.0);
    }
}
