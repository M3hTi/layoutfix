//! `layoutfix-cli convert "<text>" [--explain]` — exercise detection without the GUI.

use std::io::Read;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use layoutfix_core::{engine, Decision, Mode, Notice, Options, PersianVariant, Side};

#[derive(Parser)]
#[command(
    version,
    about = "Fix Persian ⇄ English text typed with the wrong keyboard layout"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Convert text ("-" reads stdin)
    Convert {
        text: String,
        /// Print per-token decisions and scores
        #[arg(long)]
        explain: bool,
        /// Force flip: convert every character, no detection
        #[arg(long)]
        force: bool,
        #[arg(long, value_enum, default_value = "standard")]
        variant: Variant,
        /// Flip when score(converted) - score(original) exceeds this
        #[arg(long, default_value_t = Options::default().threshold)]
        threshold: f32,
        /// Leave digits alone even inside converted segments
        #[arg(long)]
        no_digits: bool,
    },
    /// Dictionary load time and resident memory
    Stats,
}

#[derive(Clone, Copy, ValueEnum)]
enum Variant {
    Standard,
    Legacy,
}

fn main() {
    match Cli::parse().cmd {
        Cmd::Convert {
            text,
            explain,
            force,
            variant,
            threshold,
            no_digits,
        } => {
            let text = if text == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s).expect("read stdin");
                s
            } else {
                text
            };
            let variant = match variant {
                Variant::Standard => PersianVariant::Standard,
                Variant::Legacy => PersianVariant::Legacy,
            };
            let eng = engine(
                variant,
                Options {
                    threshold,
                    convert_digits: !no_digits,
                    ..Options::default()
                },
            );
            let fix = eng.fix(&text, if force { Mode::Flip } else { Mode::Smart });
            if explain {
                print_explain(&fix, threshold);
            }
            println!("{}", fix.output);
            if fix.notice == Some(Notice::NothingToFix) {
                eprintln!("Nothing to fix — use Force flip (--force)");
            }
        }
        Cmd::Stats => stats(),
    }
}

fn print_explain(fix: &layoutfix_core::Fix, threshold: f32) {
    let dir = |s: Option<Side>| match s {
        Some(Side::A) => "en→fa",
        Some(Side::B) => "fa→en",
        None => "",
    };
    eprintln!(
        "threshold {threshold:+.2}{}",
        if fix.fallback {
            "  (explicit-intent fallback: whole selection flipped)"
        } else {
            ""
        }
    );
    eprintln!(
        "{:<18} {:<9} {:<6} {:>6} {:<14} {:<18} {:>6} {:<14} {:>6}  decision",
        "token", "kind", "dir", "orig", "source", "candidate", "conv", "source", "diff"
    );
    for t in &fix.tokens {
        let (os, osrc) = t
            .original
            .as_ref()
            .map_or((String::new(), String::new()), |s| {
                (format!("{:.2}", s.value), s.source.label())
            });
        let (cs, csrc) = t
            .converted
            .as_ref()
            .map_or((String::new(), String::new()), |s| {
                (format!("{:.2}", s.value), s.source.label())
            });
        let diff = t.diff().map_or(String::new(), |d| format!("{d:+.2}"));
        let decision = match t.decision {
            Decision::Flip => "FLIP",
            Decision::Context => "FLIP (context)",
            Decision::Segment => "convert (segment)",
            Decision::Keep => "keep",
            Decision::Unsure => "unsure",
            Decision::Neutral => "-",
            Decision::Forced => "forced",
        };
        eprintln!(
            "{:<18} {:<9} {:<6} {:>6} {:<14} {:<18} {:>6} {:<14} {:>6}  {decision}",
            format!("{:?}", t.text),
            format!("{:?}", t.kind),
            dir(t.from),
            os,
            osrc,
            format!("{:?}", t.candidate),
            cs,
            csrc,
            diff
        );
    }
}

fn stats() {
    let before = rss_bytes();
    let t = Instant::now();
    let en = layoutfix_core::english();
    let t_en = t.elapsed();
    let t = Instant::now();
    let fa = layoutfix_core::persian();
    let t_fa = t.elapsed();
    let eng = engine(PersianVariant::Standard, Options::default());
    let t = Instant::now();
    let fix = eng.fix("من امروز به lnvsi رفتم", Mode::Smart);
    let t_fix = t.elapsed();
    let after = rss_bytes();
    let mb = |b: Option<usize>| {
        b.map_or("n/a".into(), |b| {
            format!("{:.1} MB", b as f64 / 1_048_576.0)
        })
    };
    println!("en dictionary: {} words, built in {t_en:?}", en.dict_len());
    println!("fa dictionary: {} words, built in {t_fa:?}", fa.dict_len());
    println!("first smart fix: {t_fix:?} ({})", fix.output);
    println!(
        "RSS before load: {}, steady state after load + fix: {}",
        mb(before),
        mb(after)
    );
}

#[cfg(windows)]
fn rss_bytes() -> Option<usize> {
    #[repr(C)]
    #[derive(Default)]
    struct Pmc {
        cb: u32,
        page_fault_count: u32,
        peak_working_set: usize,
        working_set: usize,
        rest: [usize; 6],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Pmc, cb: u32) -> i32;
    }
    let mut p = Pmc {
        cb: std::mem::size_of::<Pmc>() as u32,
        ..Default::default()
    };
    // SAFETY: valid pointer to a correctly sized PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb) };
    (ok != 0).then_some(p.working_set)
}

#[cfg(target_os = "linux")]
fn rss_bytes() -> Option<usize> {
    // shortcut: assumes 4 KiB pages, true on x86_64/aarch64 defaults; use sysconf if that changes.
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    statm
        .split_whitespace()
        .nth(1)?
        .parse::<usize>()
        .ok()
        .map(|p| p * 4096)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn rss_bytes() -> Option<usize> {
    None
}
