# ADR 0001 — Overall architecture

- Status: **Accepted with changes** (review 2026-11-04). The changes are listed directly below
  and override the text further down where they conflict.
- Date: 2026-11-04

## Review amendments (binding)

1. **Key tables map key → `String`.** Fa→En conversion must handle multi-char outputs: it
   generates alternative readings, bounded to 8, and the scorer picks one. For example, `ریال`
   reads both as the single Shift+R key (legacy) and as the four keys `v d h g`. The Windows dumps
   have only `ریال` as a multi-char output; `لا` is covered by a synthetic-layout test until the
   xkb `ir` table arrives. Arabic `ي`/`ك` also produce lower-priority alternatives via `ی`/`ک`.
2. **Variant-specific golden tests** (digits, `m`/`\`, Shift layer) must pass *only* with the
   right Persian variant, for both 00000429 and 00050429.
3. **Every runtime `ToUnicodeEx` call passes `wFlags` bit 2** (0x4, no keyboard-state change), so
   the dead-key state of the user's next keystroke is untouched. The spike already does this.
4. **Dictionaries:** a `HashMap` behind a `Dictionary` trait, so `fst` can be swapped in later.
   It loads lazily in a `OnceLock` on first use, and steady-state RSS is reported
   (`layoutfix-cli stats`).
5. **Win+V leak** from the forced Ctrl+C in the fallback read path is accepted and documented.
   Spike: does `Clipboard.DeleteItemFromHistory` work from an unpackaged Win32 process? Report
   only.
   **Result (`spikes/win-clipboard history`, Windows 11 26200, history enabled): yes.**
   - The probe ran from an unpackaged console exe that did not own the foreground. It wrote a
     non-excluded text item (standing in for the target app's Ctrl+C) and waited 800 ms.
     `GetHistoryItemsAsync` returned status 0 (Success) with the item in the list (30–43 ms).
     `DeleteItemFromHistory` returned `true` (13–95 ms), and a re-list confirmed it was gone.
   - The WinRT `Clipboard` statics need an **STA** thread. Under MTA they fail with
     `0x8000001D` ("Activating a single-threaded class from MTA is not supported").
   - Restoring the user's original clipboard did not add a history entry (count 8 → 8).
   - Caveats if implemented: the delete must find *our* item. Match on text equality plus
     timestamp at most a few hundred ms old, and run after the history service has ingested it,
     which took under 800 ms here. The spike's first, failed MTA run left one probe entry behind;
     a later run deleted it.

## Context

`layoutfix` fixes Persian ⇄ English text typed on the wrong keyboard layout: the user selects
text, presses a hotkey, and the selection is replaced in place. It targets Windows 10/11, Linux X11
and Linux Wayland (GNOME, KDE). The requirements are in `layoutfix-claude-code-prompt_1.md`.

## Decision

### Repo layout (Cargo workspace + Tauri v2)

| Path | Role | OS deps |
|---|---|---|
| `crates/core` | layout tables, tokenizer, detection, conversion, dictionaries | none |
| `crates/platform` | `Platform` trait, `windows` / `x11` / `wayland` impls (cfg-gated) | yes |
| `crates/cli` | `layoutfix-cli convert "<text>" [--explain]` | none (core only) |
| `src-tauri/` | tray, hotkeys, settings, single-instance `--trigger`, wiring | via platform |
| `ui/` | React + TS settings window (en + fa, RTL) | — |
| `spikes/` | Phase-0 throwaway probes, standalone crates, not in the workspace | — |

Flow: hotkey (or `layoutfix --trigger smart|flip` forwarded by `tauri-plugin-single-instance`) →
worker thread (one fix in flight at a time, atomic busy flag) → `wait_modifiers_released` →
`Platform::read_selection` → `core::fix(text, Mode::Smart|Flip)` → `Platform::replace_selection`
→ optional `switch_input_layout`.

### Core data model: layouts are data, keyed by physical key

- A **layout** is a list of `(KeyPos, base, shift)`, where `KeyPos` is the xkb key name (`TLDE`,
  `AE01`…`AE12`, `AD01`…, `AC01`…, `AB01`…, `BKSL`, `LSGT`, `SPCE`). Windows set-1 scan codes map
  to these names through one static table. Linux xkbcommon already uses these names.
- A **layout pair** (`en-US` ↔ `fa-Standard`, `en-US` ↔ `fa-Legacy`) is built by joining two
  layouts on `KeyPos` at the same shift level. Nothing in core hardcodes fa/en, so other pairs
  (§7 of the spec) are just more data.
- Level outputs are **strings, not chars**. The spike found multi-character keys: Shift+4 on
  Persian Standard and Shift+R on legacy produce `ریال`. Conversion is therefore greedy
  longest-match over output strings.
- Each pair keeps two directional maps. A char that exists on both layouts at different keys
  (ASCII `,` is Shift+U on legacy Persian and the `,` key on US) is resolved by direction.
- **Bundled tables** come from `spikes/win-clipboard/out/*.tsv` (generated with `ToUnicodeEx` on
  Windows 11 26200). They are the test baseline. At runtime the OS tables (Windows `ToUnicodeEx`,
  Linux xkbcommon) override them. A mismatch with the bundled table is reported by key name only,
  never with user text.

### Dictionaries and scoring

- FrequencyWords `en_50k` / `fa_50k` (CC BY-SA 4.0, credited in `THIRD_PARTY_NOTICES.md`) are
  embedded with `include_str!` and parsed into a `HashMap<&'static str, f32>` (log-frequency) on
  first use. The spec suggests `fst`. Plain text costs about 1.4 MB of binary and roughly 20 ms
  once at startup, with no build script and no extra crate. `fst` remains the upgrade if binary
  size or CLI cold start ever matters.
- Character trigram models per language are trained from the same lists on first use.
- Detection follows spec §4. It is described in ADR 0003 (Phase 1), where the threshold is tuned
  against the golden tests.

### Windows platform (verified by `spikes/win-clipboard`)

- Hotkey: `tauri-plugin-global-shortcut` → `global-hotkey` → `RegisterHotKey`.
- Read: UI Automation `TextPattern.GetSelection` first. If it fails, use the clipboard flow:
  snapshot all HGLOBAL formats → `EmptyClipboard` → `SendInput` Ctrl+C → poll
  `GetClipboardSequenceNumber` (≤300 ms) → read `CF_UNICODETEXT`.
- Write: put the result on the clipboard with **delayed rendering** (`SetClipboardData(fmt, NULL)`)
  from our message-only window, then send Ctrl+V. `WM_RENDERFORMAT` tells us exactly when the
  target app reads it. The original clipboard is restored after that, with a 1 s fallback timeout,
  which avoids the usual guess of "sleep 200 ms and hope".
- Temporary writes carry `ExcludeClipboardContentFromMonitorProcessing`,
  `CanIncludeInClipboardHistory = 0` and `CanUploadToCloudClipboard = 0`.
- Snapshots skip GDI-handle and private formats (`CF_BITMAP`, `CF_ENHMETAFILE`, `CF_PALETTE`,
  owner-display, `0x200–0x3FF`). Images survive because `CF_DIB`/`CF_DIBV5` are HGLOBAL and the
  bitmap is re-synthesized. Owner-display and private formats are lost. That is rare, and the
  README will say so.
- `OpenClipboard` is retried (50 × 5 ms) because other apps hold it briefly.
- Modifiers: poll `GetAsyncKeyState` until Ctrl/Alt/Shift/Win are up (≤1.5 s). If they are still
  down, send explicit key-ups.

### Privacy and security

No text is logged, stored or sent anywhere. There is no network plugin, and the CSP is strict.
The UI's Tauri capabilities are limited to the settings store, autostart, and the core `convert`
command (no fs, no shell). Spikes print only lengths and timings.

## Verified crate versions (crates.io, 2026-11-04)

tauri 2.12.5 · tauri-build 2.7.4 · tauri-plugin-single-instance 2.5.5 · -autostart 2.7.0 ·
-store 2.5.0 · -global-shortcut 2.4.1 · -notification 2.8.0 · windows 0.62.2 · x11rb 0.14.0 ·
xkbcommon 0.9.0 · arboard 3.7.0 · enigo 0.6.1 · ashpd 0.13.13 · wl-clipboard-rs 0.9.5 ·
fst 0.4.7 (not used, see above) · clap 4.6.7 · proptest 1.12.0. Rust 1.99.1 stable (MSVC).

The `windows` 0.62 signatures used by the spike were checked against the crate source. ashpd
0.13's `remote_desktop` feature does not compile without `screencast`, so enable both.

## Findings that change or qualify the spec

1. **Win+V history (§5.1).** Our own temporary writes stay out of history. The *target app's*
   Ctrl+C write in the fallback read path is written by that app, so it can land in Win+V history
   and cloud clipboard, and we cannot prevent it. The UIA read path avoids this where the app
   supports `TextPattern`. Proposal: accept this, and document it in the README privacy section.
2. **Persian layouts differ more than the spec implies (§3).** From the dumps:
   - Standard (`00050429`, `kbdfar.dll`) produces `۰–۹`. Legacy (`00000429`, `KBDFA.DLL`)
     produces ASCII digits.
   - `m` is `پ` on Standard and `ئ` on legacy. `\` is `\` on Standard and `پ` on legacy.
   - Standard has ZWNJ on Shift+Space *and* Shift+B, and ZWJ (U+200D) on `` ` ``.
   - The shift levels differ almost entirely (harakat on Standard's QWERTY row vs `ريال ، ؛ , ] [`
     on legacy).

   The KLIDs in the spec are correct. The golden tests only use keys that are identical on both
   layouts (`s g h l n v i d o ,`), so they pass with either one.
3. **xkb `ir` = ISIRI 9147: verified** via WSL (`docs/research/xkb-ir.md`). `ir` matches
   00050429 except for 3 key-levels: Shift+` is `÷`, Shift+4 is the single char `﷼`, and
   Shift+X is maddah. `ir(winkeys)` matches 00000429.
4. This machine has only the legacy layout installed (`fa: 0429:00000429`). The spike loaded
   Standard temporarily (`KLF_NOTELLSHELL`) and unloaded it.

## Consequences

- Core is fully testable on any OS with `cargo test -p layoutfix-core`.
- Delayed rendering ties the restore to the target app's read. If a clipboard manager renders
  early, we restore early. The spike logs `rendered before paste sent`, so this shows up in manual
  testing.
- UIPI: a non-elevated layoutfix cannot read from or inject into elevated windows (README).
