//! Smart fix and force flip over a selection (spec §4).

use crate::lang::{LangModel, Score, Source};
use crate::layout::{LayoutPair, Side, MAX_READINGS};

/// Score cost per space a reading introduces inside one typed word (ZWNJ → space).
const SPLIT_PENALTY: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Detect and convert only the wrongly typed segments.
    Smart,
    /// Convert every character to the other layout.
    Flip,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Flip when score(converted) − score(original) exceeds this.
    pub threshold: f32,
    /// Convert digits that sit inside a converted segment.
    pub convert_digits: bool,
    /// Words smart mode never converts, matched as typed and ignoring case.
    pub ignored: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            threshold: 2.0,
            convert_digits: true,
            ignored: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// Smart mode found nothing to fix (suggest Force flip).
    NothingToFix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Space,
    Sep,
    Word,
    Number,
    /// Chars that are letters on the other layout but no letters here (e.g. a lone `]`).
    Punct,
    /// URL, e-mail or ignored word: never converted in smart mode.
    Protected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Score says it was typed on the wrong layout.
    Flip,
    /// Short/ambiguous token flipped because a neighbour flipped the same way.
    Context,
    /// Separator/number converted as part of a flipped segment.
    Segment,
    /// Score says it's right as typed.
    Keep,
    /// Score difference within the threshold, or ambiguous with no flipped neighbour.
    Unsure,
    /// Not convertible (whitespace, protected, foreign script, mixed script).
    Neutral,
    /// Converted by explicit-intent fallback or force flip.
    Forced,
}

#[derive(Debug, Clone)]
pub struct TokenReport {
    pub text: String,
    pub kind: Kind,
    /// Layout the token's letters belong to (`None` for neutral tokens).
    pub from: Option<Side>,
    pub original: Option<Score>,
    pub candidate: String,
    pub converted: Option<Score>,
    pub decision: Decision,
}

impl TokenReport {
    pub fn diff(&self) -> Option<f32> {
        Some(self.converted.as_ref()?.value - self.original.as_ref()?.value)
    }
}

#[derive(Debug, Clone)]
pub struct Fix {
    pub output: String,
    pub changed: bool,
    pub notice: Option<Notice>,
    /// Smart mode found nothing but the selection was single-script, so it was flipped whole.
    pub fallback: bool,
    /// Side of the layout the user evidently meant (the output's language), if anything changed.
    pub target: Option<Side>,
    pub tokens: Vec<TokenReport>,
}

pub struct Engine {
    pub pair: LayoutPair,
    /// Language model per side: [A, B].
    pub models: [&'static LangModel; 2],
    pub options: Options,
}

struct Tok {
    start: usize,
    end: usize,
    kind: Kind,
    /// Word only: byte range without optional leading/trailing "letter-on-the-other-layout" punctuation.
    core: (usize, usize),
}

/// Per-token working state.
struct St {
    from: Option<Side>,
    decision: Decision,
    /// Byte range actually converted, and its replacement.
    range: (usize, usize),
    out: String,
    original: Option<Score>,
    converted: Option<Score>,
    letters: usize,
}

impl Engine {
    pub fn new(pair: LayoutPair, models: [&'static LangModel; 2], options: Options) -> Engine {
        Engine {
            pair,
            models,
            options,
        }
    }

    /// Language id (`en`, `fa`) of a side.
    pub fn lang(&self, s: Side) -> &'static str {
        self.models[s as usize].id
    }

    fn model(&self, s: Side) -> &'static LangModel {
        self.models[s as usize]
    }

    pub fn fix(&self, text: &str, mode: Mode) -> Fix {
        match mode {
            Mode::Flip => self.force_flip(text),
            Mode::Smart => self.smart(text),
        }
    }

    // ------------------------------------------------------------------ tokenizer

    fn tokenize(&self, text: &str) -> Vec<Tok> {
        let mut toks = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let c = text[i..].chars().next().unwrap();
            let ws = c.is_whitespace();
            let end = text[i..]
                .char_indices()
                .find(|(_, d)| d.is_whitespace() != ws)
                .map_or(text.len(), |(j, _)| i + j);
            if ws {
                toks.push(Tok {
                    start: i,
                    end,
                    kind: Kind::Space,
                    core: (i, end),
                });
            } else if is_url_or_email(&text[i..end]) || self.is_ignored(&text[i..end]) {
                toks.push(Tok {
                    start: i,
                    end,
                    kind: Kind::Protected,
                    core: (i, end),
                });
            } else {
                self.split_chunk(text, i, end, &mut toks);
            }
            i = end;
        }
        toks
    }

    /// Is this chunk an ignored word, with or without punctuation around it?
    fn is_ignored(&self, chunk: &str) -> bool {
        if self.options.ignored.is_empty() {
            return false;
        }
        let whole = chunk.to_lowercase();
        let bare = whole.trim_matches(|c: char| !c.is_alphanumeric());
        self.options
            .ignored
            .iter()
            .map(|w| w.to_lowercase())
            .any(|w| w == whole || w == bare)
    }

    fn is_letter(&self, c: char) -> bool {
        c.is_alphabetic() || c == '\u{200C}'
    }

    /// Not a letter here, but a letter when read on either layout (`,` `;` `'` `[` `،` `«` …).
    fn is_convertible_punct(&self, c: char) -> bool {
        !c.is_alphabetic()
            && !c.is_whitespace()
            && (self.pair.converts_to_letter(c, Side::A)
                || self.pair.converts_to_letter(c, Side::B))
    }

    fn split_chunk(&self, text: &str, start: usize, end: usize, toks: &mut Vec<Tok>) {
        let wordish = |c: char| self.is_letter(c) || c.is_numeric() || self.is_convertible_punct(c);
        let mut i = start;
        while i < end {
            let c = text[i..].chars().next().unwrap();
            let run_end = if wordish(c) {
                text[i..end]
                    .char_indices()
                    .find(|(_, d)| !wordish(*d))
                    .map_or(end, |(j, _)| i + j)
            } else {
                text[i..end]
                    .char_indices()
                    .find(|(_, d)| wordish(*d))
                    .map_or(end, |(j, _)| i + j)
            };
            let run = &text[i..run_end];
            if !wordish(c) {
                toks.push(Tok {
                    start: i,
                    end: run_end,
                    kind: Kind::Sep,
                    core: (i, run_end),
                });
            } else if run.chars().any(|d| d.is_alphabetic()) {
                let is_edge = |d: char| self.is_convertible_punct(d);
                let lead = run.len() - run.trim_start_matches(is_edge).len();
                let trail = run.len() - run.trim_end_matches(is_edge).len();
                toks.push(Tok {
                    start: i,
                    end: run_end,
                    kind: Kind::Word,
                    core: (i + lead, run_end - trail),
                });
            } else if run.chars().all(char::is_numeric) {
                toks.push(Tok {
                    start: i,
                    end: run_end,
                    kind: Kind::Number,
                    core: (i, run_end),
                });
            } else if run.chars().all(|d| self.is_convertible_punct(d)) {
                toks.push(Tok {
                    start: i,
                    end: run_end,
                    kind: Kind::Punct,
                    core: (i, run_end),
                });
            } else {
                // Digits mixed with punctuation, e.g. "12," — split at the digit/punct border.
                let mut j = i;
                while j < run_end {
                    let d = text[j..].chars().next().unwrap();
                    let num = d.is_numeric();
                    let e = text[j..run_end]
                        .char_indices()
                        .find(|(_, x)| x.is_numeric() != num)
                        .map_or(run_end, |(k, _)| j + k);
                    let kind = if num { Kind::Number } else { Kind::Punct };
                    toks.push(Tok {
                        start: j,
                        end: e,
                        kind,
                        core: (j, e),
                    });
                    j = e;
                }
            }
            i = run_end;
        }
    }

    // ------------------------------------------------------------------ smart

    /// Side of a token's letters; `None` if it has none, foreign letters or mixed scripts.
    fn side_of(&self, s: &str) -> Option<Side> {
        let mut side = None;
        for c in s.chars().filter(|c| c.is_alphabetic()) {
            let sc = self.pair.side_of_letter(c)?;
            if side.is_some_and(|x| x != sc) {
                return None;
            }
            side = Some(sc);
        }
        side
    }

    /// Best conversion of `s` typed on `from`: (reading, its score).
    fn best_reading(&self, s: &str, from: Side) -> (String, Score) {
        let to = self.model(from.other());
        self.pair
            .readings(s, from, MAX_READINGS)
            .into_iter()
            .map(|r| {
                // ZWNJ reads as a space: score such a reading as the words it splits into
                // (empty parts score 0), so "  C" doesn't pass for the word "c". Each split
                // costs SPLIT_PENALTY: it means Shift+Space was typed mid-word, which is rare.
                let sc = if r.contains(' ') {
                    let parts: Vec<Score> = r.split(' ').map(|p| to.score(p)).collect();
                    let value = parts.iter().map(|s| s.value).sum::<f32>() / parts.len() as f32
                        - SPLIT_PENALTY * (parts.len() - 1) as f32;
                    Score {
                        value,
                        source: parts
                            .into_iter()
                            .max_by(|a, b| a.value.total_cmp(&b.value))
                            .unwrap()
                            .source,
                    }
                } else {
                    to.score(&r)
                };
                (r, sc)
            })
            .max_by(|a, b| a.1.value.total_cmp(&b.1.value))
            .expect("at least one reading")
    }

    fn evaluate_word(&self, text: &str, t: &Tok) -> St {
        let full = &text[t.start..t.end];
        // Length in keys: `v,l` is a 3-letter word typed on the other layout.
        let letters = text[t.core.0..t.core.1].chars().count();
        let Some(from) = self.side_of(full) else {
            return St::neutral(t, letters);
        };
        let mut variants = vec![(t.start, t.end)];
        if t.core != (t.start, t.end) {
            variants.push(t.core);
        }
        let mut best: Option<St> = None;
        for (a, b) in variants {
            let s = &text[a..b];
            let orig = self.model(from).score(s);
            let (out, conv) = self.best_reading(s, from);
            let diff = conv.value - orig.value;
            if best.as_ref().is_none_or(|x| {
                diff > x.converted.as_ref().unwrap().value - x.original.as_ref().unwrap().value
            }) {
                best = Some(St {
                    from: Some(from),
                    decision: Decision::Unsure,
                    range: (a, b),
                    out,
                    original: Some(orig),
                    converted: Some(conv),
                    letters,
                });
            }
        }
        let mut st = best.unwrap();
        let diff = st.converted.as_ref().unwrap().value - st.original.as_ref().unwrap().value;
        let th = self.options.threshold;
        st.decision = if letters <= 2 {
            Decision::Unsure
        } else if diff > th {
            Decision::Flip
        } else if diff < -th {
            Decision::Keep
        } else {
            Decision::Unsure
        };
        st
    }

    fn smart(&self, text: &str) -> Fix {
        let toks = self.tokenize(text);
        let mut st: Vec<St> = toks
            .iter()
            .map(|t| match t.kind {
                Kind::Word => self.evaluate_word(text, t),
                Kind::Punct => St {
                    decision: Decision::Unsure,
                    ..St::neutral(t, 0)
                },
                _ => St::neutral(t, 0),
            })
            .collect();

        self.propagate_context(text, &toks, &mut st);

        let flipped = |s: &St| matches!(s.decision, Decision::Flip | Decision::Context);
        if !st.iter().any(flipped) {
            let convertible: String = toks
                .iter()
                .filter(|t| t.kind != Kind::Protected)
                .map(|t| &text[t.start..t.end])
                .collect();
            let single_script = self.side_of(&convertible).is_some();
            let confident = st.iter().any(|s| s.decision == Decision::Keep);
            if single_script && !confident {
                // Explicit intent: flip everything except URLs/e-mails. Words use the best-scoring
                // reading already found; everything else converts char by char.
                let maj = self.majority(text);
                let output: String = toks
                    .iter()
                    .zip(&st)
                    .map(|(t, s)| match t.kind {
                        Kind::Protected | Kind::Space => text[t.start..t.end].to_string(),
                        Kind::Word if s.from.is_some() => format!(
                            "{}{}{}",
                            self.flip_text(&text[t.start..s.range.0], maj),
                            s.out,
                            self.flip_text(&text[s.range.1..t.end], maj)
                        ),
                        _ => self.flip_text(&text[t.start..t.end], maj),
                    })
                    .collect();
                for s in st
                    .iter_mut()
                    .filter(|s| s.decision != Decision::Neutral || s.from.is_some())
                {
                    s.decision = Decision::Forced;
                }
                return Fix {
                    changed: output != text,
                    output,
                    notice: None,
                    fallback: true,
                    target: Some(maj.other()),
                    tokens: report(text, &toks, &st),
                };
            }
            return Fix {
                output: text.to_string(),
                changed: false,
                notice: Some(Notice::NothingToFix),
                fallback: false,
                target: None,
                tokens: report(text, &toks, &st),
            };
        }

        self.convert_segments(text, &toks, &mut st);
        let output = self.assemble(text, &toks, &st);
        // The meant layout is the target of the majority of flipped words.
        let a_flips = st
            .iter()
            .filter(|s| flipped(s) && s.from == Some(Side::A))
            .count();
        let b_flips = st
            .iter()
            .filter(|s| flipped(s) && s.from == Some(Side::B))
            .count();
        let target = Some(if a_flips >= b_flips { Side::B } else { Side::A });
        Fix {
            changed: output != text,
            output,
            notice: None,
            fallback: false,
            target,
            tokens: report(text, &toks, &st),
        }
    }

    /// Indices of the nearest Word/Punct tokens before and after `i`.
    fn neighbours(toks: &[Tok], i: usize) -> [Option<usize>; 2] {
        let lexical = |j: &usize| matches!(toks[*j].kind, Kind::Word | Kind::Punct);
        [
            (0..i).rev().find(lexical),
            (i + 1..toks.len()).find(lexical),
        ]
    }

    /// Short words and lone convertible punctuation flip only next to a token flipped the same way.
    fn propagate_context(&self, text: &str, toks: &[Tok], st: &mut [St]) {
        loop {
            let mut changed = false;
            for i in 0..toks.len() {
                if st[i].decision != Decision::Unsure
                    || !(st[i].letters <= 2 || toks[i].kind == Kind::Punct)
                    || has_code_prefix(text, toks, i)
                {
                    continue;
                }
                for n in Self::neighbours(toks, i).into_iter().flatten() {
                    if !matches!(st[n].decision, Decision::Flip | Decision::Context) {
                        continue;
                    }
                    let dir = st[n].from.unwrap();
                    let t = &toks[i];
                    let s = &text[t.start..t.end];
                    let ok = match t.kind {
                        Kind::Word => st[i].from == Some(dir),
                        _ => s.chars().all(|c| self.pair.converts_to_letter(c, dir)),
                    };
                    if ok {
                        if t.kind == Kind::Punct {
                            st[i].from = Some(dir);
                            st[i].range = (t.start, t.end);
                            st[i].out = self.pair.convert(s, dir);
                        }
                        st[i].decision = Decision::Context;
                        changed = true;
                        break;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Separators and numbers convert when they belong to a flipped segment: same whitespace-free
    /// chunk as a flipped word, or between two tokens flipped the same way.
    fn convert_segments(&self, text: &str, toks: &[Tok], st: &mut [St]) {
        let flipped_dir = |s: &St| {
            matches!(s.decision, Decision::Flip | Decision::Context)
                .then_some(s.from)
                .flatten()
        };
        for i in 0..toks.len() {
            if !matches!(toks[i].kind, Kind::Sep | Kind::Number) {
                continue;
            }
            // Same chunk: walk left/right until whitespace.
            let mut chunk_dirs = Vec::new();
            for j in (0..i)
                .rev()
                .take_while(|&j| toks[j].kind != Kind::Space)
                .chain((i + 1..toks.len()).take_while(|&j| toks[j].kind != Kind::Space))
            {
                if toks[j].kind == Kind::Word || toks[j].kind == Kind::Punct {
                    chunk_dirs.push(flipped_dir(&st[j]));
                }
            }
            let chunk_dir = match chunk_dirs.first() {
                Some(Some(d)) if chunk_dirs.iter().all(|x| *x == Some(*d)) => Some(*d),
                _ => None,
            };
            let [l, r] = Self::neighbours(toks, i);
            let between = match (
                l.and_then(|l| flipped_dir(&st[l])),
                r.and_then(|r| flipped_dir(&st[r])),
            ) {
                (Some(a), Some(b)) if a == b => Some(a),
                _ => None,
            };
            let Some(dir) = chunk_dir.or(between) else {
                continue;
            };
            if toks[i].kind == Kind::Number && !self.options.convert_digits {
                continue;
            }
            let s = &text[toks[i].start..toks[i].end];
            let out: String = s
                .char_indices()
                .map(|(k, c)| {
                    (
                        k,
                        c,
                        PAIRED.contains(&c) && !lone_after_flipped_word(text, toks, st, i, k, c),
                    )
                })
                .map(|(_, c, keep)| match self.pair.convert_char(c, dir) {
                    _ if keep => c.to_string(),
                    Some(o)
                        if !o.chars().any(char::is_alphabetic)
                            && !o.chars().all(char::is_whitespace) =>
                    {
                        o.to_string()
                    }
                    _ => c.to_string(),
                })
                .collect();
            if out != s {
                st[i] = St {
                    from: Some(dir),
                    decision: Decision::Segment,
                    range: (toks[i].start, toks[i].end),
                    out,
                    ..St::neutral(&toks[i], 0)
                };
            }
        }
    }

    fn assemble(&self, text: &str, toks: &[Tok], st: &[St]) -> String {
        let converted = |s: &St| {
            matches!(
                s.decision,
                Decision::Flip | Decision::Context | Decision::Segment
            )
        };
        let whole = |i: usize| {
            toks[i].kind == Kind::Word
                && converted(&st[i])
                && st[i].range == (toks[i].start, toks[i].end)
        };
        // ZWNJ heuristic: a single space between "می"/"نمی" + verb, or stem + "ها"/"های", both
        // converted the same way, becomes ZWNJ when the joined form is a dictionary word.
        let mut zwnj = vec![false; toks.len()];
        for i in 1..toks.len().saturating_sub(1) {
            let (l, r) = (i - 1, i + 1);
            if &text[toks[i].start..toks[i].end] != " "
                || !whole(l)
                || !whole(r)
                || st[l].from != st[r].from
            {
                continue;
            }
            let to = self.model(st[l].from.unwrap().other());
            let (lo, ro) = (st[l].out.as_str(), st[r].out.as_str());
            if (to.zwnj_left.contains(&lo) || to.zwnj_right.contains(&ro))
                && to.contains(&format!("{lo}{ro}"))
            {
                zwnj[i] = true;
            }
        }
        let mut out = String::with_capacity(text.len() * 2);
        for (i, t) in toks.iter().enumerate() {
            let s = &st[i];
            if zwnj[i] {
                out.push('\u{200C}');
            } else if converted(s) {
                out.push_str(&text[t.start..s.range.0]);
                out.push_str(&s.out);
                out.push_str(&text[s.range.1..t.end]);
            } else {
                out.push_str(&text[t.start..t.end]);
            }
        }
        out
    }

    // ------------------------------------------------------------------ force flip

    /// Majority side of the letters (A if there are none).
    fn majority(&self, text: &str) -> Side {
        let (mut a, mut b) = (0, 0);
        for c in text.chars() {
            match self.pair.side_of_letter(c) {
                Some(Side::A) => a += 1,
                Some(Side::B) => b += 1,
                None => {}
            }
        }
        if b > a {
            Side::B
        } else {
            Side::A
        }
    }

    /// Every char to the other layout: letters by their own side, the rest by the majority side.
    fn force_flip(&self, text: &str) -> Fix {
        let maj = self.majority(text);
        let out = self.flip_text(text, maj);
        Fix {
            changed: out != text,
            output: out,
            notice: None,
            fallback: false,
            target: Some(maj.other()),
            tokens: Vec::new(),
        }
    }

    fn flip_text(&self, text: &str, majority: Side) -> String {
        let mut out = String::with_capacity(text.len() * 2);
        // Convert runs of same-side chars together so multi-char keys (ریال) read as one key.
        let mut run = String::new();
        let mut run_side = majority;
        for c in text.chars() {
            let side = if c.is_whitespace() {
                None
            } else {
                Some(self.pair.side_of_letter(c).unwrap_or(majority))
            };
            match side {
                Some(s) if s == run_side => run.push(c),
                _ => {
                    out.push_str(&self.convert_run(&run, run_side));
                    run.clear();
                    match side {
                        Some(s) => {
                            run_side = s;
                            run.push(c);
                        }
                        None => out.push(c),
                    }
                }
            }
        }
        out.push_str(&self.convert_run(&run, run_side));
        out
    }

    fn convert_run(&self, run: &str, from: Side) -> String {
        if self.options.convert_digits {
            return self.pair.convert(run, from);
        }
        // Keep digits: convert the pieces between them.
        let mut out = String::new();
        let mut piece = String::new();
        for c in run.chars() {
            if c.is_numeric() {
                out.push_str(&self.pair.convert(&piece, from));
                piece.clear();
                out.push(c);
            } else {
                piece.push(c);
            }
        }
        out.push_str(&self.pair.convert(&piece, from));
        out
    }
}

impl St {
    fn neutral(t: &Tok, letters: usize) -> St {
        St {
            from: None,
            decision: Decision::Neutral,
            range: (t.start, t.end),
            out: String::new(),
            original: None,
            converted: None,
            letters,
        }
    }
}

fn report(text: &str, toks: &[Tok], st: &[St]) -> Vec<TokenReport> {
    toks.iter()
        .zip(st)
        .filter(|(t, _)| t.kind != Kind::Space)
        .map(|(t, s)| TokenReport {
            text: text[t.start..t.end].to_string(),
            kind: t.kind,
            from: s.from,
            original: s.original.clone(),
            candidate: s.out.clone(),
            converted: s.converted.clone(),
            decision: s.decision,
        })
        .collect()
}

/// Chars that come in pairs (`"`). In a flipped segment they stay as typed when paired on the
/// same line (`git commit -m "efj nvo,hsj"`), and convert by key only when lone and directly
/// after a converted word (`efj"` → `ثبت؛` on Standard).
const PAIRED: &[char] = &['"'];

/// True if `c` at byte `k` of separator token `i` is the only `c` on its line and token `i`
/// directly follows a flipped word.
fn lone_after_flipped_word(
    text: &str,
    toks: &[Tok],
    st: &[St],
    i: usize,
    k: usize,
    c: char,
) -> bool {
    let pos = toks[i].start + k;
    let line_start = text[..pos].rfind('\n').map_or(0, |p| p + 1);
    let line_end = text[pos..].find('\n').map_or(text.len(), |p| pos + p);
    let lone = text[line_start..line_end].matches(c).count() == 1;
    let after_word = k == 0
        && i > 0
        && toks[i - 1].kind == Kind::Word
        && matches!(st[i - 1].decision, Decision::Flip | Decision::Context);
    lone && after_word
}

/// A separator glued to the front of token `i` that isn't an opening bracket or quote
/// (`-m`, `/x`, `=v`): the token is code, not a short word, so it takes no context.
fn has_code_prefix(text: &str, toks: &[Tok], i: usize) -> bool {
    i > 0
        && toks[i - 1].kind == Kind::Sep
        && !text[toks[i - 1].start..toks[i - 1].end]
            .chars()
            .all(|c| "([{<«\"'“‘".contains(c))
}

const TLDS: &[&str] = &[
    "com", "org", "net", "io", "ir", "dev", "app", "co", "edu", "gov", "info", "me", "ai", "xyz",
    "uk", "de",
];

/// URL or e-mail chunk: never converted in smart mode.
fn is_url_or_email(s: &str) -> bool {
    let s = s.trim_matches(|c: char| {
        matches!(
            c,
            '(' | ')' | '<' | '>' | '"' | '\'' | ',' | '.' | ';' | ':' | '!' | '?'
        )
    });
    let lower = s.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("www.") {
        return true;
    }
    if !s.is_ascii() {
        return false;
    }
    if let Some((user, host)) = s.split_once('@') {
        return !user.is_empty() && host.contains('.') && !host.starts_with('.');
    }
    // bare domain: name.tld[/path]
    let host = lower.split('/').next().unwrap_or("");
    match host.rsplit_once('.') {
        Some((name, tld)) => {
            !name.is_empty()
                && TLDS.contains(&tld)
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        }
        None => false,
    }
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Source::Dict => "dict".into(),
            Source::Morph(stem) => format!("morph:{stem}"),
            Source::Trigram => "trigram".into(),
            Source::Empty => "-".into(),
        }
    }
}
