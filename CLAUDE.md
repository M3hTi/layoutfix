# layoutfix — repo conventions

Cross-platform Persian ⇄ English keyboard-layout fixer (Tauri v2 tray app). The spec is in
`layoutfix-claude-code-prompt_1.md`. Decisions are in `docs/adr/` (0001 architecture with
binding review amendments, 0002 Wayland, still Proposed, 0003 detection).

## Layout

- `crates/core`: pure Rust, no OS deps and no runtime dependencies. Layout tables
  (`layouts/*.tsv`), tokenizer, detection, conversion, embedded word lists (`data/`).
- `crates/cli`: `layoutfix-cli convert "<text>" [--explain] [--force] [--variant standard|legacy]`,
  and `layoutfix-cli stats` for load time and RSS.
- `spikes/`: Phase-0 throwaway crates, standalone and outside the workspace. Don't depend on them.
- Coming later: `crates/platform`, `src-tauri/`, `ui/`.

## Commands

```
cargo test --workspace                                   # unit + golden + round-trip
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p layoutfix-cli -- convert --explain "ld o,hil"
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
