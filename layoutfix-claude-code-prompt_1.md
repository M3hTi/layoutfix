# Task: Build `layoutfix` — a cross-platform Persian ⇄ English keyboard-layout fixer (Windows + Linux)

You are implementing a desktop tray utility, from an empty repo, that fixes text typed with the wrong keyboard layout (Persian vs English). Work in phases, stop for review at the end of each phase, and record non-obvious decisions as ADRs in `docs/adr/`.

## 1. What the user experiences

1. The user types in any app (browser, Telegram, VS Code, Word, terminal…) and realizes part of the text came out in the wrong layout, e.g. `من امروز به lnvsi رفتم` or `I said اثممخ to him`.
2. They select the text (a word, a sentence, or a whole paragraph of mixed text) and press a global hotkey.
3. The selection is replaced in place with the corrected text: `من امروز به مدرسه رفتم` / `I said hello to him`. Only the wrongly typed segments change; correct Persian and correct English in the same selection stay untouched.
4. Optionally, the OS input language switches to the layout the user evidently meant, so their next words come out right.

Inspiration: https://github.com/sina-developer/LayoutFixer (macOS, Swift, MIT). Read its README for the detection approach (only flip a word when the other reading is a real word; treat 2-letter words as ambiguous unless a neighbour is clearly wrong; brands/typos like `github` are never touched because their Persian reading is gibberish). Its trigger is different (as-you-type + Tab); ours is selection + hotkey in v1. Do not copy its code verbatim; if you port any logic, keep its MIT notice.

## 2. Stack and repo layout

- **Tauri v2** app (Rust backend, React + TypeScript settings UI), tray-only by default (no window on startup).
- Cargo workspace:
  - `crates/core` — pure Rust, zero OS dependencies: layout tables, tokenization, detection, conversion. This is where most of the tests live.
  - `crates/platform` — a `Platform` trait with `windows`, `x11`, and `wayland` implementations (see §5).
  - `crates/cli` — `layoutfix-cli convert "<text>" [--explain]` for testing detection without the GUI; `--explain` prints per-token decisions and scores.
  - `src-tauri/` — tray, hotkeys, settings persistence, wiring.
  - `ui/` — React settings window.
- Use `tauri-plugin-single-instance` so that launching `layoutfix --trigger smart|flip` while the app runs forwards the command to the running instance. This is the Wayland fallback trigger (§5.3) and also useful for scripting.
- Other plugins: `tauri-plugin-autostart`, `tauri-plugin-store` (settings), `tauri-plugin-global-shortcut` where it works. Keep Tauri capabilities minimal; the UI needs no fs or shell access.
- Verify every crate choice against its current docs/version before using it (e.g. `windows`, `x11rb`, `xkbcommon`, `arboard`, `enigo`, `ashpd`, `wl-clipboard-rs`, `fst`). Don't assume APIs from memory.

## 3. Core: layout mapping

- The mapping is by **physical key position**: each character on one layout ↔ the character produced by the same key (+ Shift) on the other layout.
- Supported layouts: English US QWERTY; Persian Standard (ISIRI 9147 — Windows "Persian (Standard)" KLID 00050429, xkb `ir`); Windows legacy "Persian" (KLID 00000429). Verify these identifiers.
- Generate tables from the OS at runtime where possible, with bundled static tables as fallback and as the test baseline:
  - Windows: `GetKeyboardLayoutList` + `ToUnicodeEx`/`VkKeyScanExW` per HKL, base and Shift levels.
  - Linux (X11 and Wayland alike): `xkbcommon` keymap compiled from RMLVO (`us`, `ir` and the user's configured variant).
- Settings option: Persian variant = Auto (detect installed layout) / Standard / Legacy.
- Punctuation is layout-dependent and must be converted as part of words: `,`↔`و`, `;`↔`ک`, `'`↔`گ`, `[`↔`ج`, `]`↔`چ`, `?`↔`؟`, etc. A token like `o,hil` is one Persian word (`خواهم`), not `o` + `,` + `hil`.
- Normalize before converting Persian→English: Arabic `ي`/`ك` → `ی`/`ک`, strip harakat/tatweel.
- Digits: Persian layouts produce `۰–۹` on the number row. Convert digits only when they sit inside a segment being converted (configurable); standalone numbers are left alone.
- ZWNJ (Shift+Space on Persian Standard) becomes a plain space when typed on the English layout and can't be recovered from keys. Add a heuristic: after converting to Persian, join `می`/`نمی` + verb and stem + `ها`/`های` with ZWNJ when the joined form is in the dictionary.
- Property test: for every printable character with a defined mapping, en→fa→en and fa→en→fa round-trip to itself.

## 4. Core: detection (the "smart" fix)

1. **Tokenize** into words and separators. Whitespace and newlines are always separators; characters that are letters on the other layout (`, ; ' [ ] `` and so on) are word-internal when adjacent to letters.
2. **Candidates per token:** the original, and the converted form (Latin-looking → Persian; Persian-looking → English).
3. **Score** each candidate:
   - Dictionaries: English and Persian 50k frequency lists from [FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0 — add `THIRD_PARTY_NOTICES.md` with attribution). Compile them at build time into a compact form (e.g. `fst` map of word → log-frequency) embedded in the binary.
   - Persian morphology for lookup: try stripping common prefixes (`می`, `نمی`, `ب`, `ن`) and suffixes (`ها`, `های`, `ی`, `ام`, `ات`, `اش`, `مان`, `تان`, `شان`, `تر`, `ترین`, `ست`).
   - Character trigram model per language (trained from the same lists) for out-of-dictionary words.
   - Flip when `score(converted) − score(original) > threshold` (tunable; expose in `--explain`).
4. **Context:** 1–2 letter tokens are ambiguous; flip them only if an adjacent token was flipped in the same direction. Contiguous flipped tokens form a segment; separators between two flipped tokens are converted too when they are layout-dependent.
5. **Explicit-intent fallback:** the user selected text and pressed the hotkey, so they expect a change. If nothing scores as wrong and the selection is single-script, flip the whole selection. If it's mixed and nothing scores, change nothing and show a short tray notification ("Nothing to fix — use Force flip").
6. **Force flip** (second hotkey): convert every character of the selection to the other layout, no detection.

### Golden tests (must pass; also verify each against the OS-generated tables and flag mismatches instead of silently "fixing" the fixture)

| Input | Expected |
|---|---|
| `sghl` | `سلام` |
| `فاهس هدسفثشی` | `this instead` |
| `من امروز به lnvsi رفتم` | `من امروز به مدرسه رفتم` |
| `I said اثممخ to him` | `I said hello to him` |
| `ld o,hil` | `می‌خواهم` (with ZWNJ via the heuristic) |
| `github` | `github` (unchanged in smart mode) |
| `سلام دنیا` (already correct) | unchanged, plus "nothing to fix" |

Add 50+ more cases, including multi-line text, numbers, URLs/emails (never convert those), and a sentence with two separate wrong segments.

## 5. Platform layer

```rust
trait Platform {
    fn read_selection(&self) -> Result<Option<String>>;
    fn replace_selection(&self, text: &str, method: InjectMethod) -> Result<()>;
    fn switch_input_layout(&self, target: Lang) -> Result<()>; // best effort
    fn installed_layouts(&self) -> Result<Vec<LayoutInfo>>;
    fn foreground_app(&self) -> Option<AppId>; // for exclusions & terminal detection
}
```

Cross-cutting rules for every platform:
- **Wait for the hotkey's modifiers to be physically released** (or send explicit key-ups) before synthesizing Ctrl+C/Ctrl+V. Otherwise the target app receives Ctrl+Alt+C etc. This is the #1 source of bugs in tools like this.
- Clipboard fallback flow: snapshot clipboard → clear → send copy → poll for change (≤300 ms, configurable) → read → convert → write result → send paste → wait → restore the snapshot. Never leave the user's clipboard modified.
- Terminals use Ctrl+Shift+C/V: detect by window class / process name and adjust.
- Injection methods (setting): **Paste** (default) or **Type** (synthesize Unicode keystrokes; slower but works where paste is blocked).
- The app never logs, stores, or transmits selected text. No network access.

### 5.1 Windows 10/11
- Hotkey: `RegisterHotKey` (via the global-shortcut plugin).
- Read: try UI Automation `TextPattern.GetSelection` first; fall back to the clipboard flow using `SendInput` and `GetClipboardSequenceNumber`.
- Write: clipboard + `SendInput` Ctrl+V, or `SendInput` with `KEYEVENTF_UNICODE` for Type mode.
- Keep temporary clipboard writes out of Win+V history and cloud sync (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory` = 0).
- Layout switch: send `WM_INPUTLANGCHANGEREQUEST` to the foreground window with the target HKL.
- Document the UIPI limitation: a non-elevated app can't inject into elevated windows.

### 5.2 Linux X11
- Hotkey: `XGrabKey` (via the global-shortcut plugin or `x11rb`), handling NumLock/CapsLock modifier combos.
- Read: the **PRIMARY** selection holds the currently selected text, so no Ctrl+C is needed. Fall back to the clipboard flow with XTest.
- Write: set CLIPBOARD + XTest Ctrl+V (Ctrl+Shift+V in terminals).
- Layout switch: `XkbLockGroup` to the group containing the target layout.

### 5.3 Linux Wayland (GNOME and KDE Plasma) — highest-risk part, spike it first
- Hotkey: use the XDG Desktop Portal **GlobalShortcuts** interface where the desktop implements it (via `ashpd`). Always-available fallback: the user binds a desktop custom shortcut to `layoutfix --trigger smart`. The settings UI must show copy-pasteable setup steps for GNOME (Settings → Keyboard → Custom Shortcuts, or a `gsettings` command) and KDE.
- Read: primary selection via `wl-clipboard-rs` / `wl-paste --primary`. GNOME's support for clipboard access by unfocused clients differs from KDE/wlroots, so test empirically. Also evaluate running the helper under XWayland as a fallback.
- Write: key injection via the **RemoteDesktop portal** (`ashpd`, keyboard keycode/keysym notifications; request persistent permission so the dialog appears once). Fallback: `uinput` (document the udev rule needed). Evaluate `enigo`'s libei support and record the result.
- Layout switch: KDE via D-Bus `org.kde.keyboard`; GNOME best effort (input-sources `gsettings`). Hide the option in the UI if unsupported.
- Deliverable of the spike: `docs/adr/0002-wayland-strategy.md` with a tested matrix (GNOME Wayland, KDE Wayland × read / write / hotkey × which method worked). Don't build the full Wayland backend before I review this ADR.

## 6. App and settings UI (React + TS, English UI with a Persian translation, RTL-correct)

- Tray menu: Enabled toggle, Fix selection, Force flip, Settings, Quit.
- Settings: hotkeys (smart default `Ctrl+Alt+Space`, force flip default `Ctrl+Alt+Shift+Space`, with conflict/registration-failure reporting); inject method; restore clipboard; copy timeout; switch layout after fix; Persian variant; convert digits; excluded apps; terminal app list; start at login; notification on fix; Wayland shortcut setup helper.
- A small "Test" box in settings: paste text, see the converted result and the per-token explanation (reuses the core crate through a Tauri command).

## 7. Out of scope for v1 (keep the core designed so these can be added)
- As-you-type detection like the original (Windows `WH_KEYBOARD_LL`; X11 XRecord; not feasible on Wayland without evdev access).
- Other language pairs (Arabic, Russian…). Keep layout pairs data-driven, not hardcoded to fa/en.

## 8. Packaging and docs
- Tauri bundler: Windows NSIS installer; Linux `.deb` and AppImage.
- GitHub Actions: `cargo test` + `clippy -D warnings` + UI typecheck/lint on both OSes; release builds on tag.
- README (features, install, platform limitations table, privacy statement), `THIRD_PARTY_NOTICES.md`, and a `CLAUDE.md` describing repo conventions and how to run tests.
- `docs/manual-test-matrix.md`: Notepad, Chrome, Firefox, VS Code, Word/LibreOffice, Telegram Desktop, Windows Terminal / GNOME Terminal / Konsole, on Windows, X11 and Wayland.

## 9. Phases (stop after each one for review; summarize what changed, open risks, and test results)

0. **Research & spikes:** confirm crates and APIs; Windows clipboard round-trip spike; Wayland spike + ADR 0002. ADR 0001 for overall architecture.
1. **Core + CLI:** layout tables, tokenizer, detection, dictionaries, golden + property tests. No GUI.
2. **Windows backend** + minimal tray app wired end to end.
3. **X11 backend.**
4. **Wayland backend** (only after ADR 0002 is approved).
5. **Settings UI**, notifications, autostart, exclusions.
6. **Packaging, CI, docs.**

If any requirement here conflicts with what you find in the real APIs, stop and tell me rather than quietly working around it. Ask before adding any dependency that needs root, a daemon, or network access.
