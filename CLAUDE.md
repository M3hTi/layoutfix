# layoutfix — repo conventions

Cross-platform Persian ⇄ English keyboard-layout fixer (Tauri v2 tray app). The spec is in
`layoutfix-claude-code-prompt_1.md`. Decisions are in `docs/adr/` (0001 architecture with
binding review amendments, 0002 Wayland, still Proposed, 0003 detection, 0004 Windows backend, 0005 X11 backend,
0006 settings window, 0007 packaging).

## Layout

- `crates/core`: pure Rust, no OS deps and no runtime dependencies. Layout tables
  (`layouts/*.tsv`), tokenizer, detection, conversion, embedded word lists (`data/`).
- `crates/cli`: `layoutfix-cli convert "<text>" [--explain] [--force] [--variant standard|legacy]`,
  and `layoutfix-cli stats` for load time and RSS.
- `crates/platform`: `Platform` trait + Windows and Linux X11 backends. A selection is an RAII
  `SelectionSession`: dropping it restores the user's clipboard. Terminals get no synthesized
  keystrokes at all (read via UIA on Windows, PRIMARY on X11; result left on the clipboard).
- `src-tauri/`: tray app (hotkeys, `--trigger`, notifications) and settings. Rust owns, checks and
  stores every setting (`settings.rs`); the window only calls the commands in `ui.rs`. Hotkeys use
  the Tauri plugin on Windows and `X11Hotkeys` (by physical key) on X11.
- `ui/`: settings window (React, TypeScript, plain CSS, no UI libraries). All strings are in
  `ui/src/locales/{en,fa}.json`, shared with Rust. CSS uses logical properties only (RTL).
- `packaging/`: the Linux build image and the install tests. `.github/workflows/`: `ci.yml` on every
  push, `release.yml` builds packages on a `v*` tag (draft release) or a push to `packaging`.
- `scripts/licenses.mjs`: licence texts shipped with the packages, generated before each bundle.
- `spikes/`: Phase-0 throwaway crates, standalone and outside the workspace. Don't depend on them.
- Coming later: Wayland (Phase 4, after ADR 0002 is approved).

## Commands

```
cargo test --workspace                                   # unit + golden + round-trip
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
npm --prefix ui ci && npm --prefix ui run build           # settings window; before cargo run/build
npm --prefix ui test                                     # type check + shortcut tests
ui/node_modules/.bin/tauri build                         # installer, in target/release/bundle
cargo run -p layoutfix-cli -- convert --explain "ld o,hil"
cargo test -p layoutfix-platform --test windows -- --ignored --nocapture   # focused desktop only
docker build -t layoutfix-x11-test crates/platform/tests/x11                # X11 test image (once)
docker run --rm -v "$PWD:/src" -w /src layoutfix-x11-test crates/platform/tests/x11/run.sh
```

## Rules

- Never log, store or transmit user text. Explain/debug output is for the CLI only.
- Layouts are data. Nothing in core may hardcode fa/en beyond the bundled tables and the two
  `LangModel`s.
- Golden tests: if a case fails, check it against `layouts/*.tsv`, which is the OS truth, before
  touching code. Don't "fix" a fixture to match the output. Flag mismatches instead.
- Every runtime `ToUnicodeEx` call passes `wFlags` bit 2 (0x4), so dead-key state isn't disturbed.
- Ask before adding a dependency that needs root, a daemon, or network access.
- Known shortcuts carry a `shortcut:` comment that says the limit and when to upgrade.
