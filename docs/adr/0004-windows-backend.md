# ADR 0004 — Windows backend and minimal tray app (Phase 2)

- Status: **Accepted with changes** (reviews 2026-11-05, including the terminal-safety follow-up).
  The changes are applied below. Commit waits on the focused-terminal e2e run.
- Date: 2026-11-04
- Code: `crates/platform/src/{lib.rs, windows/}`, `src-tauri/`

## Platform trait: changes to the spec's sketch (§5)

| Spec | Implemented | Why |
|---|---|---|
| `read_selection() -> Option<String>` + `replace_selection()` | `read_selection() -> Option<Box<dyn SelectionSession>>`, and `SelectionSession::replace(self, text, method) -> Replaced` | **RAII** (review 1): the session restores the user's clipboard when dropped, so no early return or panic can leave it emptied. There is no separate `cancel()`. |
| `switch_input_layout(target: Lang)` | `switch_input_layout(lang: &str)` | Language ids come from `LangModel::id`, so layout pairs stay data-driven (§7). |
| — | `current_layout()` | Variant selection at trigger time (review 5). |
| — | `layout_table(&LayoutInfo) -> Option<Layout>` | Runtime tables from the OS (§3). |
| — | `restore_focus()` (default no-op) | Tray menu items act on the window that was in front before the menu took focus. |
| — | `shutdown()` | Quitting mid-fix restores the clipboard (review 7). |
| — | `convert_clipboard(&dyn Fn(&str) -> String) -> bool` | The "Convert clipboard" trigger (below). |
| `foreground_app() -> Option<AppId>` | `AppId { process, class, elevated }` | One call covers exclusions, terminal detection and the UIPI check. |

`Replaced` is `InPlace` or `CopiedForTerminal`. `Config` holds `copy_timeout`,
`restore_clipboard`, `terminals`, `line_copy_markers`, and `uia` (off forces the Ctrl+C path,
for tests and broken-UIA apps).

## Windows behaviour

- **Session:** the user's clipboard is snapshotted once per session, before the first change
  (Ctrl+C fallback or paste). It is restored by `Session::drop`, or by `shutdown()`.
- **Read:** wait for Ctrl/Alt/Shift/Win to be up (≤1.5 s). Refuse elevated targets. Query the
  focused UIA element once: its class, name and TextPattern selection.
  - **Terminals:** UIA only. If there's no selection, abort with "Select the text and try
    again — or copy it and use Convert clipboard." No keystroke is synthesized, not even the
    modifier key-up fallback.
  - **Other apps:** stuck modifiers get explicit key-ups, then the UIA selection is used.
    Fallback: empty the clipboard → Ctrl+C → poll `GetClipboardSequenceNumber` (≤300 ms) → read.
- **Empty-selection line copy (review 4):** `Config::line_copy_markers` is a data list of
  (registered format, marker text matched as UTF-8 or UTF-16LE; empty = presence is enough). A
  matching copy counts as *no selection*. Shipped: VS Code (`"isFromEmptySelection":true` in
  `vscode-editor-data` or `Chromium Web Custom MIME Data Format`). VS Code 1.151.1 was observed
  to use only the Chromium format (2026-12-31).
  Visual Studio is installed here but not JetBrains. The empirical check needs Ctrl+C in a
  focused IDE, so it's pending: run `spikes/win-clipboard formats` after a line copy in each IDE.
- **Write (Paste):** delayed rendering from the platform thread's message-only window, then
  Ctrl+V. Wait for `WM_RENDERFORMAT` (≤1 s); the session's drop then restores.
  - A delayed format renders only once, and a clipboard listener can ask for it before the
    target does.
  - **Measured:** on this machine, WSLg's **`msrdc.exe`** (the WSL clipboard sync) requested
    our delayed text before the target in 3 of 4 pastes, about 8–9 ms after Ctrl+V.
  - The render handler records the requester (`GetOpenClipboardWindow` → pid, exe). The
    restore waits for the first signal of these:
    1. The render was requested by the **target's process**: the requester pid equals the
       foreground window's pid and is not our own pid. Restore +50 ms.
    2. A non-target rendered first: poll `GetOpenClipboardWindow` (~1 ms) until 1 s after
       Ctrl+V. When a window of the target process opens and then releases the clipboard, the
       target has read it. Restore +50 ms. An open and close shorter than one poll is missed.
    3. Last resort: a fixed 400 ms (`PASTE_UNOBSERVED_WAIT`, marked `shortcut:`).
  - The `paste:` log line names the requester and which signal ended the wait.
- **Write (Type):** `KEYEVENTF_UNICODE` in 64-event batches. **It never sends Enter**
  (review 3): multi-line text goes through Paste, and if Paste fails the error aborts the fix
  with a notification.
- **Terminals get no synthesized keystrokes at all** (reviews 2 and follow-up). Ctrl+C with
  nothing selected sends SIGINT and kills dev servers or builds. conhost doesn't treat
  Ctrl+Shift+C as copy. A multi-line paste can run commands.
  - Read: UIA only (above).
  - Write: the result goes on the clipboard and is *left there*, a documented exception to
    restoring it. It stays in Win+V history but carries `CanUploadToCloudClipboard=0`. The user
    sees "Converted text copied — paste it into the terminal" (conhost pastes with Ctrl+V).
  - Detection is two data lists in `Config`:
    - `terminals`: lower-case process name or window class. Windows Terminal, conhost
      (`ConsoleWindowClass`), mintty, Alacritty, WezTerm, ConEmu (`VirtualConsoleClass`),
      Tabby and Hyper, plus the Linux terminals for Phase 3.
    - `terminal_elements`: `ElementRule { process, class_contains, name_prefix }` matched
      against the focused UIA element, for embedded terminals.
  - The shipped rule is `class_contains = "xterm-helper-textarea"` (xterm.js: VS Code, Cursor,
    Tabby, Hyper). It was **verified in VS Code** by a read-only UIA walk
    (`spikes/win-clipboard uia-scan <hwnd>`): the terminal input is class
    `xterm-helper-textarea`, an Edit element with TextPattern, named "Terminal 1, …".
  - The rule keys on the class, not the "Terminal…" aria-label. VS Code's *menu-bar button* is
    also named "Terminal", and labels are localized. JetBrains comes later.
- **Convert clipboard:** tray item, optional hotkey (unset by default;
  `LAYOUTFIX_HOTKEY_CLIPBOARD` until Phase 5), and `layoutfix --trigger clipboard`.
  - Reads CF_UNICODETEXT, runs **Smart** mode, and writes the result back.
    - Clipboard text from terminals is often mixed (`git commit -m "efj nvo,hsj"`), and Force
      flip would convert the correct English too. Smart's explicit-intent fallback still flips
      single-script text.
    - If Smart changes nothing: "Nothing to fix on the clipboard."
    - Text over 100 KB (`MAX_CLIPBOARD_TEXT`, UTF-8 bytes) is skipped with a notification.
    - A Force-flip-clipboard item can come in Phase 5 if needed.
  - The result stays in Win+V history with `CanUploadToCloudClipboard=0`.
  - Zero keystrokes, no snapshot or restore: replacing the clipboard is the intended result.
  - This is the safe path for terminals and for anything UIA can't read.
- **Clipboard hygiene:** temporary writes carry `ExcludeClipboardContentFromMonitorProcessing`,
  `CanIncludeInClipboardHistory=0` and `CanUploadToCloudClipboard=0`. Restored content carries
  them too (it is already in history from the user's own copy).
- **Shutdown / WM_RENDERALLFORMATS (review 7):** the window proc renders a still-pending
  delayed format on `WM_RENDERALLFORMATS`. On `RunEvent::Exit` the app waits up to 2 s for an
  in-flight fix, then calls `shutdown()`, which renders anything pending and restores the
  snapshot. A quit mid-fix therefore can't leave a dangling placeholder.
- **Elevation (review 6), fail safe:** if `OpenProcess` fails, or the target's token can't be
  queried, the target counts as elevated and is refused before any clipboard change.
- **Variant at trigger time (review 5):** the engine is built per trigger, which is cheap since
  the dictionaries are shared statics.
  - Persian side, Auto: the foreground thread's HKL (`GetKeyboardLayout`) if it is Persian,
    otherwise the first Persian layout in `GetKeyboardLayoutList` order. With an explicit
    Standard/Legacy setting, that KLID if installed.
  - English side: the same rule, applied to English layouts.
  - Bundled tables are used only when no matching layout is installed. Any installed Persian
    layout works, including third-party ones, because its OS table is the data.
- **Tables:** `ToUnicodeEx` with flag 0x4 over the xkb-named scan codes. Differences from the
  bundled copy are logged in debug builds by key count only.
- **Switch layout:** `WM_INPUTLANGCHANGEREQUEST` to the foreground window. Off by default.
- **Tray focus:** a WinEvent hook (`EVENT_SYSTEM_FOREGROUND`) remembers the last foreground
  window that isn't part of the shell (`SHELL_CLASSES`: taskbar, tray overflow, menus,
  notifications, Start/search, quick settings). Tray actions re-activate it before reading.

## App (tray-only)

- No windows and no WebView. `frontend/index.html` is a placeholder until Phase 5, and the
  capabilities grant nothing.
- Tray menu: Enabled, Fix selection, Force flip, Convert clipboard, Quit.
- Hotkeys via tauri-plugin-global-shortcut (`RegisterHotKey`, `MOD_NOREPEAT`). Registration
  failures show a notification. `LAYOUTFIX_HOTKEY_SMART` / `LAYOUTFIX_HOTKEY_FLIP` override them
  until Phase 5.
- `layoutfix --trigger smart|flip|clipboard` is forwarded by tauri-plugin-single-instance.
- `LAYOUTFIX_HOTKEY_CLIPBOARD` sets a Convert clipboard hotkey (unset by default) until Phase 5.
- **Phase 5:** the `LAYOUTFIX_HOTKEY_*` variables are gone; hotkeys are set in the settings window
  (ADR 0006).
- One fix at a time on a worker thread. Dictionaries warm up on a background thread at startup.
- Logs are on in debug builds, or with `LAYOUTFIX_LOG=1`: events and timings only, never text.

## Measurements (Windows 11 26200)

| | debug | **release** |
|---|---|---|
| dictionary warm-up | 1.1–1.2 s | **149–187 ms** (3 runs) |
| working set, steady state (1 s and 10 s after start) | 44 MB | **23.2–23.3 MB** (private 8.7–8.9 MB) |
| binary | — | 11.4 MB (`target/release/layoutfix.exe`, not bundled) |

## Verified

- `runtime_tables_match_bundled`: OS tables for 00000409 and 00000429 equal the bundled
  baseline on every key and level.
- The app starts tray-only, warms up, and reports hotkey conflicts. On this machine another
  process holds Ctrl+Alt+Space (suspects: AutoHotkey, PowerToys, M365 Copilot).

## Pending (needs a focused interactive session; the user runs these)

```
cargo test -p layoutfix-platform --test windows -- --ignored --nocapture
```

The test covers:
- UIA read and Ctrl+C read; Paste and Type; multi-line Type falling back to Paste.
- The clipboard being restored after each case, and after a dropped session.
- Terminal cases, with the test window's class configured as a terminal:
  - With nothing selected, the read aborts and a low-level keyboard hook sees **zero injected
    keystrokes**.
  - With a selection, the read uses UIA, the result lands on the clipboard, and again zero
    keystrokes are injected.
- Convert clipboard: mixed text (`git commit -m "efj nvo,hsj"`) gets only its wrong segment
  fixed, in place, with zero injected keystrokes.

The target window lives in a **helper process** (the test binary re-run as the ignored
`e2e_helper_window` test). The requester, UIA and focus checks are therefore cross-process like
real apps, and the "requester ≠ our own pid" rule is actually exercised. `helper_process_plumbing`
(ignored, no input) checks that the helper starts and that cross-process text messages work.
The test injects only while the helper's window is in front.

## Known limits

- **WSLg (`msrdc.exe`) reads every clipboard change and ignores the exclusion formats**
  (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`,
  `CanUploadToCloudClipboard`). Our temporary converted text, and the restored original, also
  reach the WSL clipboard. That copy stays on this machine (WSLg is local), and nothing goes to
  the cloud clipboard.

- **Terminals** never get keystrokes. The user removes the mistyped text and pastes the
  result themselves; their clipboard then holds the result, not its previous content. A terminal
  whose UIA TextPattern doesn't report the selection always gets "Select the text and try
  again". That's likely for VS Code's xterm.js input, whose textarea isn't the terminal buffer:
  **not yet checked with a real terminal selection**.
- UIPI: elevated targets, or ones that can't be queried, are refused up front with a
  notification.
- A clipboard manager that renders delayed formats early makes us restore early.
- Owner-display and private clipboard formats aren't restored (rare).
- Line-copy markers for Visual Studio and JetBrains IDEs are unknown until checked.

## Notes for Phase 3 (X11)

- Read terminal selections from **PRIMARY**, with no keystrokes.
- Keep the clipboard-only write rule for terminals.
