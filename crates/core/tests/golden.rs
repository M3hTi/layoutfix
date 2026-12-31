//! Golden tests (spec §4). Inputs that are wrong-layout text were produced by pressing the same
//! keys on the other layout, using the OS-dumped tables in `layouts/` (Windows `ToUnicodeEx`).
//!
//! Each test collects every failing case and reports them all at the end (`G`'s `Drop`).

use layoutfix_core::{engine, Engine, Mode, Notice, Options, PersianVariant};
use PersianVariant::{Legacy, Standard};

fn eng(v: PersianVariant) -> Engine {
    engine(v, Options::default())
}

/// Failure collector: records mismatches and panics with all of them when dropped.
#[derive(Default)]
struct G {
    fails: Vec<String>,
}

impl G {
    fn run(&mut self, e: &Engine, v: PersianVariant, mode: Mode, input: &str, expected: &str) {
        let out = e.fix(input, mode).output;
        if out != expected {
            self.fails.push(format!(
                "{v:?} {mode:?} {input:?}\n      got {out:?}\n expected {expected:?}"
            ));
        }
    }
    fn smart(&mut self, v: PersianVariant, input: &str, expected: &str) {
        self.run(&eng(v), v, Mode::Smart, input, expected);
    }
    /// Both variants, for keys that are identical on Standard and legacy.
    fn both(&mut self, input: &str, expected: &str) {
        self.smart(Standard, input, expected);
        self.smart(Legacy, input, expected);
    }
    fn flip(&mut self, v: PersianVariant, input: &str, expected: &str) {
        self.run(&eng(v), v, Mode::Flip, input, expected);
    }
    /// Unchanged plus the "nothing to fix" notice.
    fn nothing(&mut self, v: PersianVariant, input: &str) {
        let f = eng(v).fix(input, Mode::Smart);
        if f.output != input || f.notice != Some(Notice::NothingToFix) {
            self.fails.push(format!(
                "{v:?} {input:?}: expected unchanged + NothingToFix, got {:?} {:?}",
                f.output, f.notice
            ));
        }
    }
    /// Smart output must NOT equal `wrong` (variant-specific keys).
    fn not(&mut self, v: PersianVariant, input: &str, wrong: &str) {
        if eng(v).fix(input, Mode::Smart).output == wrong {
            self.fails
                .push(format!("{v:?} {input:?}: must not give {wrong:?}"));
        }
    }
}

impl Drop for G {
    fn drop(&mut self) {
        if !self.fails.is_empty() && !std::thread::panicking() {
            panic!(
                "{} failing case(s):\n  {}",
                self.fails.len(),
                self.fails.join("\n  ")
            );
        }
    }
}

// ---------------------------------------------------------------- spec table

#[test]
fn spec_goldens() {
    let mut g = G::default();
    g.both("sghl", "سلام");
    g.both("فاهس هدسفثشی", "this instead");
    g.both("من امروز به lnvsi رفتم", "من امروز به مدرسه رفتم");
    g.both("I said اثممخ to him", "I said hello to him");
    g.both("ld o,hil", "می\u{200C}خواهم");
    g.both("github", "github");
    g.nothing(Standard, "سلام دنیا");
    g.nothing(Legacy, "سلام دنیا");
}

// ---------------------------------------------------------------- Persian typed on English keys

#[test]
fn persian_on_english_keys() {
    let mut g = G::default();
    g.both("lk odgd o,aphgl", "من خیلی خوشحالم");
    g.both("hlv,c i,h o,f hsj", "امروز هوا خوب است");
    g.both(";jhf vh o,hknl", "کتاب را خواندم");
    g.both("onhphtz", "خداحافظ");
    g.both("nhka'hi jivhk", "دانشگاه تهران");
    g.both("fvkhli k,dsd", "برنامه نویسی");
    g.both("llk,k hc ;l;j", "ممنون از کمکت");
    g.both("o,f", "خوب");
    g.both("lnvsi", "مدرسه");
}

#[test]
fn zwnj_heuristic() {
    let mut g = G::default();
    g.both("kld nhkl", "نمی\u{200C}دانم");
    g.both(";jhf ih", "کتاب\u{200C}ها");
    g.both("ld v,l", "می\u{200C}روم");
    // Joined form not a word: the space stays.
    g.both("sghl ld", "سلام می");
}

#[test]
fn layout_dependent_punctuation_inside_segment() {
    let mut g = G::default();
    // Persian comma is Shift+7 on Standard, Shift+T on legacy; `?` → `؟` in the same chunk.
    g.smart(Standard, "sghl& phgj ]x,vi?", "سلام، حالت چطوره؟");
    g.smart(Legacy, "sghlT phgj ]x,vi?", "سلام، حالت چطوره؟");
    // `,` `;` `'` `[` `]` are letters inside words.
    g.both("o,hil", "خواهم");
    // A lone `];` next to a flipped word flips with it.
    g.both("sghl ];", "سلام چک");
}

#[test]
fn brackets_keep_their_meaning() {
    let mut g = G::default();
    // Logical `(سلام)` renders right in RTL and LTR (UBA bracket pairs); `)سلام(` doesn't.
    g.both("(sghl)", "(سلام)");
    g.both("(اثممخ)", "(hello)");
    g.both("sghl (ofv) lnvsi", "سلام (خبر) مدرسه");
    g.both("I said (اثممخ)", "I said (hello)");
    for v in [Standard, Legacy] {
        g.flip(v, "(sghl)", "(سلام)");
        g.flip(v, "(سلام)", "(sghl)");
    }
}

// ---------------------------------------------------------------- English typed on Persian keys

#[test]
fn english_on_persian_keys() {
    let mut g = G::default();
    g.both("اثممخ", "hello");
    g.both("فاهس هس ش فثسف", "this is a test");
    g.both("ذثشعفهبعم", "beautiful");
    g.both("آثممخ", "Hello");
    g.both("لخخی ذغث", "good bye");
}

#[test]
fn capital_english_on_persian_keys() {
    let mut g = G::default();
    // Shift+letter on Persian layouts types harakat/punctuation; identical on both variants here.
    g.both(
        "\u{0622}\u{062B}\u{0645}\u{0645}\u{062E} \u{064C}\u{062E}\u{0642}\u{0645}\u{06CC}",
        "Hello World",
    );
    // Short all-caps word, alone and in a sentence.
    g.smart(Standard, "\u{064E}\u{0626}\u{0624}", "USA");
    g.smart(Legacy, ",\u{064F}\u{064E}", "USA");
    g.smart(
        Standard,
        "\u{0651} \u{0645}\u{062E}\u{0631}\u{062B} \u{0654}\u{0624}\u{0626}\u{0624}",
        "I love NASA",
    );
    g.smart(
        Legacy,
        "] \u{0645}\u{062E}\u{0631}\u{062B} \u{0623}\u{064E}\u{064F}\u{064E}",
        "I love NASA",
    );
    // ZWNJ collision on Standard: Shift+B types ZWNJ, which must not read as a space here.
    g.smart(Standard, "\u{200C}\u{200C}\u{0698}", "BBC");
}

// ---------------------------------------------------------------- harakat / tanvin

#[test]
fn tanvin_words_never_flip() {
    let mut g = G::default();
    for v in [Standard, Legacy] {
        for t in [
            "لطفاً، حتماً بیا",
            "لطفاً file رو بفرست",
            "واقعاً nice بود",
            "فعلاً OK",
            "حتماً meeting فردا هست",
            "این فعلاً کافی است",
        ] {
            g.nothing(v, t);
        }
    }
    // A wrong segment next to a tanvin word still flips; the tanvin word stays.
    g.both("لطفاً lnvsi برو", "لطفاً مدرسه برو");
    g.both("I am واقعاً اشححغ", "I am واقعاً happy");
}

// ---------------------------------------------------------------- variant-specific

#[test]
fn variant_m_and_backslash_keys() {
    let mut g = G::default();
    // پ is `m` on Standard, `\` on legacy.
    g.smart(Standard, "lk mnvl vh n,sj nhvl", "من پدرم را دوست دارم");
    g.smart(Legacy, "lk \\nvl vh n,sj nhvl", "من پدرم را دوست دارم");
    g.not(Legacy, "lk mnvl vh n,sj nhvl", "من پدرم را دوست دارم");
    g.not(Standard, "lk \\nvl vh n,sj nhvl", "من پدرم را دوست دارم");
    // English with m typed on each Persian variant.
    g.smart(Standard, "لخخی پخقدهدل", "good morning");
    g.smart(Legacy, "لخخی ئخقدهدل", "good morning");
    g.not(Legacy, "لخخی پخقدهدل", "good morning");
    g.not(Standard, "لخخی ئخقدهدل", "good morning");
    g.smart(Standard, "صاشف هس فاث فهپث؟", "what is the time?");
    g.smart(Legacy, "صاشف هس فاث فهئث؟", "what is the time?");
}

#[test]
fn variant_digits() {
    let mut g = G::default();
    // Standard's number row types ۰–۹, legacy's types ASCII digits.
    g.smart(Standard, "lk 25 shg nhvl", "من ۲۵ سال دارم");
    g.smart(Legacy, "lk 25 shg nhvl", "من 25 سال دارم");
    let no_digits = engine(
        Standard,
        Options {
            convert_digits: false,
            ..Options::default()
        },
    );
    g.run(
        &no_digits,
        Standard,
        Mode::Smart,
        "lk 25 shg nhvl",
        "من 25 سال دارم",
    );
    // Persian digits inside an English segment typed on Standard.
    g.smart(Standard, "ذعغ ۲ فهزنثفس", "buy 2 tickets");
}

#[test]
fn ignored_words() {
    let with = |ignored: &[&str]| {
        engine(
            Standard,
            Options {
                ignored: ignored.iter().map(|w| w.to_string()).collect(),
                ..Options::default()
            },
        )
    };
    let smart = |e: &layoutfix_core::Engine, t: &str| e.fix(t, Mode::Smart).output;
    let none = with(&[]);
    let e = with(&["xkcd", "node.js", "C++", "سلام"]);
    // Without the list these flip, alone and next to other text.
    assert_ne!(smart(&none, "xkcd"), "xkcd");
    for t in [
        "xkcd", "XKCD", "(xkcd)", "xkcd,", "xkcd؟", "node.js", "c++", "سلام",
    ] {
        let fix = e.fix(t, Mode::Smart);
        assert_eq!((fix.output.as_str(), fix.changed), (t, false), "{t}");
        assert_eq!(
            fix.notice,
            Some(layoutfix_core::Notice::NothingToFix),
            "{t}"
        );
    }
    // The words around it are still fixed, and it doesn't stop them.
    assert_eq!(smart(&e, "sghl xkcd nvl"), "سلام xkcd درم");
    // Only whole words match.
    assert_eq!(smart(&e, "xkcds"), smart(&none, "xkcds"));
    // Force flip is an explicit request.
    assert_eq!(
        e.fix("xkcd", Mode::Flip).output,
        none.fix("xkcd", Mode::Flip).output
    );
}

#[test]
fn variant_shift_layer() {
    let mut g = G::default();
    // Shift+I is `]` on legacy and shadda on Standard.
    g.smart(Legacy, "] سشهی اثممخ", "I said hello");
    g.smart(Standard, "ّ سشهی اثممخ", "I said hello");
    g.not(Standard, "] سشهی اثممخ", "I said hello");
    g.not(Legacy, "ّ سشهی اثممخ", "I said hello");
    // Shift+T: `،` on legacy, damma on Standard.
    g.smart(Legacy, "،اشدن غخع", "Thank you");
    g.smart(Standard, "ُاشدن غخع", "Thank you");
}

// ---------------------------------------------------------------- mixed text, segments, lines

#[test]
fn two_separate_wrong_segments() {
    let mut g = G::default();
    g.both(
        "من به lnvsi رفتم و ;jhf خریدم",
        "من به مدرسه رفتم و کتاب خریدم",
    );
    g.both(
        "I said اثممخ and then لخخی ذغث",
        "I said hello and then good bye",
    );
}

#[test]
fn command_lines_only_fix_the_wrong_segment() {
    let mut g = G::default();
    // A flag next to a flipped word doesn't flip by context, and paired `"` stay quotes.
    g.both(
        "git commit -m \"efj nvo,hsj\"",
        "git commit -m \"ثبت درخواست\"",
    );
    g.both("echo \"sghl\"", "echo \"سلام\"");
    // A lone `"` right after a converted word converts by key: Shift+' is ؛ on Standard,
    // `"` on legacy. Before the word, or in English (`5"`), it stays.
    g.smart(Standard, "efj\"", "ثبت؛");
    g.smart(Legacy, "efj\"", "ثبت\"");
    g.both("\"efj", "\"ثبت");
    g.both("the screen is 5\" wide", "the screen is 5\" wide");
    // Short words in brackets still take context.
    g.both("sghl (lk)", "سلام (من)");
}

#[test]
fn mixed_directions_in_one_selection() {
    let mut g = G::default();
    g.both("sghl and اثممخ", "سلام and hello");
}

#[test]
fn multi_line() {
    let mut g = G::default();
    g.both("sghl\nhello\nofv", "سلام\nhello\nخبر");
    g.both("من\nlnvsi\nرفتم", "من\nمدرسه\nرفتم");
    g.both(
        "lk odgd o,aphgl\r\nhlv,c i,h o,f hsj",
        "من خیلی خوشحالم\r\nامروز هوا خوب است",
    );
    g.both("  sghl\t\tofv  ", "  سلام\t\tخبر  ");
}

#[test]
fn short_words_need_context() {
    let mut g = G::default();
    g.both("sghl lk", "سلام من");
    g.both("lk sghl", "من سلام");
    // A 2-letter English word next to correct Persian stays.
    g.both("ok سلام دنیا", "ok سلام دنیا");
}

// ---------------------------------------------------------------- numbers, URLs, e-mails

#[test]
fn numbers_left_alone() {
    let mut g = G::default();
    for v in [Standard, Legacy] {
        g.nothing(v, "123");
        g.nothing(v, "3.14 42");
        g.nothing(v, "من ۲۵ سال دارم");
    }
    // Number at a segment edge but not inside one (no flipped token on its other side).
    g.both("sghl\n2024", "سلام\n2024");
}

#[test]
fn urls_and_emails_never_converted() {
    let mut g = G::default();
    g.both("sghl google.com", "سلام google.com");
    g.both(
        "sghl https://github.com/x/y ofv",
        "سلام https://github.com/x/y خبر",
    );
    g.both("contact me@test.ir sghl", "contact me@test.ir سلام");
    g.both("lk www.example.org", "من www.example.org");
    for v in [Standard, Legacy] {
        g.nothing(v, "https://github.com/foo");
        g.nothing(v, "see https://example.com/a?b=c now");
    }
}

// ---------------------------------------------------------------- left alone

#[test]
fn correct_text_untouched() {
    let mut g = G::default();
    for t in [
        "Hello world",
        "this is fine",
        "این یک متن فارسی است",
        "من Python دوست دارم",
        "«سلام»",
        "it's",
        "figma",
        "teh",
        "علي",
    ] {
        g.both(t, t);
    }
}

// ---------------------------------------------------------------- explicit intent fallback

#[test]
fn explicit_intent_fallback() {
    let mut g = G::default();
    // Ambiguous single-script selections are flipped whole (1–2 key tokens are never a confident Keep).
    for (input, expected) in [
        ("lk", "من"),
        ("fi", "به"),
        ("به", "fi"),
        ("lk ofv", "من خبر"),
    ] {
        g.smart(Standard, input, expected);
    }
    if !eng(Standard).fix("lk", Mode::Smart).fallback {
        g.fails.push("\"lk\": expected fallback flag".into());
    }
    // Fallback still protects URLs.
    g.smart(Standard, "lk www.example.org", "من www.example.org");
    // Mixed script and nothing to fix: unchanged + notice.
    g.nothing(Standard, "ok به");
}

#[test]
fn edge_punctuation() {
    let mut g = G::default();
    // Trailing `,` reads as و only if that makes a better word.
    g.both("lnvsi,", "مدرسه,");
}

// ---------------------------------------------------------------- force flip

#[test]
fn force_flip() {
    let mut g = G::default();
    for v in [Standard, Legacy] {
        g.flip(v, "sghl", "سلام");
        g.flip(v, "سلام", "sghl");
        g.flip(v, "github", "لهفاعذ");
        g.flip(v, "sghl سلام", "سلام sghl");
        g.flip(v, "سلام دنیا", "sghl nkdh");
    }
    // Multi-char key: Standard Shift+4 types ریال, so force flip reads it as one key.
    g.flip(Standard, "ریال", "$");
    // Digits follow the variant.
    g.flip(Standard, "lk 25", "من ۲۵");
    g.flip(Legacy, "lk 25", "من 25");
}

// ---------------------------------------------------------------- multi-char readings via scorer

#[test]
fn multi_char_reading_chosen_by_score() {
    let mut g = G::default();
    // On Standard, ریال is Shift+4 *or* v d h g. Smart mode keeps a correctly typed ریال...
    g.nothing(Standard, "صد ریال");
    // ...and in English-on-Persian text the per-key reading only wins if it scores better.
    g.smart(Standard, "ذعغ ۲ فهزنثفس", "buy 2 tickets");
}

#[test]
fn target_language_for_layout_switch() {
    let e = eng(Standard);
    let lang = |t: &str, m: Mode| e.fix(t, m).target.map(|s| e.lang(s));
    let mut g = G::default();
    for (t, m, want) in [
        ("من امروز به lnvsi رفتم", Mode::Smart, Some("fa")),
        ("I said اثممخ to him", Mode::Smart, Some("en")),
        ("سلام دنیا", Mode::Smart, None),
        ("lk", Mode::Smart, Some("fa")),
        ("sghl", Mode::Flip, Some("fa")),
        ("سلام", Mode::Flip, Some("en")),
    ] {
        if lang(t, m) != want {
            g.fails.push(format!(
                "{t:?} {m:?}: target {:?}, want {want:?}",
                lang(t, m)
            ));
        }
    }
}

#[test]
fn arabic_letters_normalize() {
    let mut g = G::default();
    // Arabic ك/ي typed text converts like the Persian letters.
    g.both("كتاب", "كتاب");
    // Standard types ك on Shift+Z, so the exact key wins over the folded ک (;).
    g.smart(Standard, "اثممخ ك", "hello Z");
}
