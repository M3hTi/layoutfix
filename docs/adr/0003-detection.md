# ADR 0003 — Detection and conversion (Phase 1)

- Status: **Accepted** (review 2026-11-04: decisions 1–4 approved, with the fixes listed under "Review fixes")
- Date: 2026-11-04
- Code: `crates/core/src/{layout,lang,detect}.rs`, tests in `crates/core/tests/`

## Conversion

- Layout tables are `KeyPos → [base, shift]` as **strings**. A pair keeps per-direction maps
  `output → [outputs of the same key on the other side]`, in priority order: base before shift,
  then file order. SPCE comes first, so ZWNJ reads back as a space rather than Shift+B.
- `readings(s, from, 8)`: DFS with longest key match first, giving at most 8 distinct readings.
  Readings of the equivalence-folded text (`ي ى→ی`, `ك→ک`) come after the exact ones. Smart mode
  scores all readings; force flip takes the first. So force flip turns `ریال` into `$` on
  Standard (one key). Smart mode picks the per-key reading only when it scores better.
- Whitespace never converts. ZWNJ → space does.
- Round trip (spec §3) is checked exhaustively over every mapped char, both directions, both
  variants. Three outputs are typed by two keys on Standard and cannot round-trip: ZWNJ
  (Shift+B and Shift+Space), `ط` (x and Shift+X), ZWJ (`` ` `` and `~`). The test pins this set.

## Scoring

One scale for both languages:

| Source | Value |
|---|---|
| dictionary hit (normalized) | 5 + 5·f, where f = log-frequency rescaled to [0,1] |
| morphology: one prefix and/or one suffix stripped, stem ≥ 2 chars in dict | 4.5 + 3·f(stem) |
| otherwise: char-trigram mean log-prob p | clamp((p + 6)·1.6, 0, 5) |
| per mark stripped by normalization (harakat/tatweel) | −1.5 |

- English "morphology" only covers contractions (`n't 's 're 'll 've 'd 'm 't`). The list has no
  `it's`, which otherwise scored like gibberish and got flipped.
- Flip when `conv − orig > 2.0` (CLI `--threshold`). Keep (confident) when `< −2.0`. Anything
  in between is Unsure.
- Steady state on Windows (release): en 46,756 and fa 37,510 normalized entries. Built lazily in
  `OnceLock`s in about 140 ms total. RSS goes from 6.3 MB to 13.7 MB. A smart fix takes about
  45 µs. **The tray app should warm the models on a background thread at startup**, so the first
  hotkey press doesn't pay the 140 ms.

## Tokens and decisions

- Whitespace and non-convertible punctuation separate tokens. A word is a run of letters, digits
  and *convertible punctuation* (chars that are letters on the other layout: `, ; ' [ ] ، « »`…)
  containing at least one letter. Convertible punctuation at a word's edge is optional: the
  scorer compares the word with and without it (`lnvsi,` → `مدرسه,`, not `مدرسهو`).
- "1–2 letter" means **1–2 keys** in the word core. `v,l` (روم) is three keys and is scored
  normally.
- **A 1–2 key token can never be a confident Keep.** It is Unsure unless a neighbour flips it.
  That is why `به` or `lk` alone reaches the explicit-intent fallback, while `سلام دنیا`
  (3+ keys, confidently correct) gets "nothing to fix".
- Short words, and lone convertible punctuation (`]` = Shift+I on legacy), flip only next to a
  token flipped in the same direction. This is iterated to a fixpoint.
- Separators and numbers convert when they are in the same whitespace-free chunk as a flipped
  word, or between two tokens flipped the same way. Only chars whose conversion is *not* a letter
  convert there (`?→؟`, `&→،` on Standard). Digits convert when `convert_digits` is on.
- URLs and e-mails (`://`, `www.`, `a@b.c`, bare `name.tld`) are never converted in smart mode,
  including in the fallback.
- ZWNJ heuristic: a single space between two converted words becomes ZWNJ when the left word is
  `می`/`نمی` or the right word is `ها`/`های`, and the joined form (ZWNJ-insensitive) is a
  dictionary word. The fa list contains **no** ZWNJ forms, so `میخواهم` matches `می‌خواهم`.

## Review fixes (2026-11-04)

1. **Brackets convert by meaning, not by key.** When a key types mirrored brackets on the two
   layouts (`(`↔`)`, `[`↔`]`, `{`↔`}`, `<`↔`>`, `«`↔`»`), the char maps to itself in both
   directions. Logical `(سلام)` renders right in RTL and LTR contexts (UBA bracket pairs), while
   `)سلام(` renders wrong in both. `[` and `]` on the US layout are still the letters ج and چ,
   because that key's Persian output is a letter, not a mirrored bracket.
2. **Tanvin.** Fathatan after alef (`اً`, as in لطفاً، حتماً، واقعاً، فعلاً) is normal spelling
   and gets no mark penalty. Goldens cover these words in mixed sentences, plus a wrong segment
   next to one.
3. **Capital English on Persian keys** (`Hello World`, `USA`, `I love NASA`): goldens for both
   variants. Found while doing this:
   - A reading in which ZWNJ became a space is scored as the words it splits into, minus 1.5 per
     split. Before this, Standard `BBC` (Shift+B types ZWNJ) read as `"  C"`.
   - The fallback now uses the best-scoring reading for words, not the raw first reading.
4. Golden tests collect and print **all** failing cases per test (the round-trip test already
   did).

## Follow-up fixes (2026-11-05, found while doing Convert clipboard)

- A short token with a code-like symbol glued in front (`-m`, `/x`, `=v`) takes no context.
  It's a flag, not a word. Opening brackets and quotes in front still allow context
  (`sghl (lk)` → `سلام (من)`).
- `"` is **pair-aware** (follow-up B, replacing the first "always keep `"`" fix). The tables
  convert it by key (Standard Shift+' ↔ `؛`). In a flipped segment, a `"` with a matching `"`
  on the same line stays a quote. A lone `"` directly after a converted word converts by key:
  `efj"` → `ثبت؛` on Standard, `ثبت"` on legacy. Elsewhere it stays (`"efj` → `"ثبت`), and
  English `5"` is untouched. The round-trip exception for Standard `؛` is gone.
- Golden: `git commit -m "efj nvo,hsj"` → `git commit -m "ثبت درخواست"` on both variants.

## Deviations from the spec (approved)

1. **Explicit-intent fallback vs. the `سلام دنیا` golden.** Spec §4.5 says "if nothing scores
   as wrong and the selection is single-script, flip the whole selection". But `سلام دنیا` is
   single-script, and its golden expects no change plus "nothing to fix". Resolution: the
   fallback runs only when nothing flipped, the convertible text is single-script, **and no
   token is confidently correct** (no Keep). `lk` and `به` alone are flipped; `سلام دنیا` and
   `github` get "nothing to fix".
2. **Harakat aren't stripped before Fa→En conversion** (spec §3). On both Persian layouts they
   are Shift+letter keys (`ً` = Shift+Q on legacy, shadda = Shift+I on Standard), so stripping
   them would delete the capital letters of English typed on Persian keys. They are stripped
   only for dictionary lookup, with a penalty (−1.5 each). The `ي`/`ك` folding is kept, as
   lower-priority alternative readings.
3. Morphology strips one prefix and one suffix at most (`مدرسه‌هایشان` is not found; `مدرسه‌تان`
   is).
4. The ZWNJ heuristic is not applied to output produced by the explicit-intent fallback.

## Known limits

- An English OOV word whose Persian reading is a real word flips (`xkcd` → `طنزی`). Brand-like
  words with English-looking trigrams stay (`github`, `figma`, `teh`).
- Fix for Phase 5: an "ignored words" list in settings for false flips like `xkcd` → `طنزی`.
