# ADR 0005 — Linux X11 backend

- Status: **Accepted** (Phase 3 review, 2026-12-31).
- Date: 2026-12-31
- Code: `crates/platform/src/x11/`, `src-tauri/src/main.rs`

## 1. Normal apps are read with Ctrl+C, not PRIMARY (changes spec §5.2)

The spec reads PRIMARY because "it holds the currently selected text". It doesn't always. Measured
in Debian 13 on Xvfb with openbox: select all, read PRIMARY, press End to deselect, read again.

| App | PRIMARY after deselecting | Ctrl+C after deselecting |
|---|---|---|
| GTK 3, GTK 4 | gone | copies nothing |
| Qt 6 | **old text** | copies nothing |
| Chromium | **old text** | copies nothing |
| Firefox ESR | **old text** | copies nothing |

With PRIMARY, pressing the hotkey with nothing selected would paste a conversion of old text at the
caret. So normal apps get the clipboard flow: snapshot, Ctrl+C, wait for the focused app to take the
clipboard (up to `copy_timeout`), read. Unlike on Windows, the clipboard isn't emptied first:
clipboard managers refill an empty clipboard, and xfce4-clipman's old content was read as the
selection. XFIXES tells us which app took the clipboard, so only the focused one counts. The cost is the one ADR 0001 accepted for Windows' fallback: the target app
writes that copy itself, so a clipboard manager may record it.

Editors that copy the whole line when nothing is selected are recognized by the same
`line_copy_markers` as on Windows. Chromium's format is called `chromium/x-web-custom-data` here.

**Terminals** still get no keystrokes. They are read from PRIMARY, and only if the focused app owns
it. The result goes to the clipboard. A stale PRIMARY is harmless there, since nothing is replaced.

## 2. Layout tables come from the X server, not from RMLVO

The spec compiles a keymap from RMLVO with xkbcommon. We ask the server for its live keymap
(`XkbGetMap` + `XkbGetNames`) instead. That's the keymap the user is really typing on, including
custom symbols files, and it needs no C library. Layout names and variants come from
`_XKB_RULES_NAMES`. The test compares the live `us`, `ir` and `ir(winkeys)` tables with the bundled
ones; they differ only in the keys listed in `docs/research/xkb-ir.md`.

No new third-party crates: `x11rb` and `xkeysym` already come in through the hotkey plugin.

## 3. Clipboard

- X has no clipboard store; the owner answers requests. A thread serves what we offer, and
  "restoring" means owning a copy of the user's formats. Large transfers (INCR) can be read.
- We see who reads the paste, so the restore waits for the target itself (same X client as the
  active window) and no longer needs the guesses used on Windows. If the app doesn't read the paste
  within 2 s, the fix fails with a message and the clipboard is restored.
- If the user's clipboard owner doesn't answer, we stop before touching the clipboard.
- Temporary text carries `x-kde-passwordManagerHint=secret` for clipboard managers that honour it
  (Klipper's convention, not tested here). xfce4-clipman was seen to record the text anyway.
- On exit the content is handed to the desktop's clipboard manager (`SAVE_TARGETS`). Without a
  manager it disappears with us, as for any X11 app.

## 4. Keys

- Wait until **all** keys are up, not only modifiers: X sends key events to the hotkey's owner until
  the hotkey's own key is released.
- Ctrl+C/V use the key that types that letter in any configured layout, so they work while the
  Persian layout is active and on Dvorak.
- With only a Persian layout no key types "c" or "v". Then Ctrl+Insert and Shift+Insert are sent,
  which mean copy and paste in every layout. (Putting the letter on an unused key for a moment works
  in GTK and Qt, but Chromium ignores it.)
- Type mode binds the characters to unused keycodes for a moment, then unbinds those. Every app
  reloads its keymap after each change: in the test container our tray menu opened about 2 s late
  after typing 22 characters.
- **Hotkeys (added in Phase 5)** are grabbed with our own `XGrabKey` code (`x11/hotkeys.rs`), which
  spec §5.2 allows. The plugin (global-hotkey 0.8, and 0.11 too) looks for a key that *types* the
  hotkey's letter, and a Persian-only keymap has none. Settings records physical keys, so we look
  the key up by its xkb position name. That also keeps hotkeys on the same key on Dvorak, and lets
  them be released after a layout change.

## Known limits

- The app's clipboard and window must belong to one X client. That held for every toolkit tested, but
  Wine probably uses separate ones, so fixes would do nothing there (not tested).
- Terminals embedded in editors (VS Code's) can't be told apart from the editor, so they get
  Ctrl+C/Ctrl+V. Windows recognizes them through UI Automation; the counterpart here is AT-SPI.
- Images are kept as PNG when the owner offers PNG; other encodings of the same image are dropped.
- Formats over 16 MB (the X request limit) aren't restored.
- In the test container (stalonetray next to xfce4-clipman) our tray icon was missing after a few
  starts, with the Phase 3 version too. Not reproduced in 256 later starts. Starting the app a second
  time opens Settings.
- Wayland sessions are refused: through XWayland we'd only see X11 apps (Phase 4).

## Not tested

Everything ran in one environment: a Debian 13 container with Xvfb, openbox and stalonetray. Not
covered yet:

- A real GNOME, KDE Plasma or other full desktop session, including their tray, their clipboard
  managers (Klipper, GPaste) and shortcuts that may already use Ctrl+Alt+Space.
- VS Code on Linux. The line-copy marker was only checked with a web page in Chromium that copies
  the way VS Code's editor does.
- Firefox with the finished app. Only its PRIMARY and Ctrl+C behaviour was measured.
- Terminals other than xterm. The others are recognized by name only.
- Wine, Java and Telegram Desktop.
- Input methods (IBus, Fcitx) that switch layouts by themselves.

## Tests

`crates/platform/tests/x11/run.sh` runs `tests/x11.rs` on a virtual display in the image built from
`tests/x11/Dockerfile`, against GTK 3, GTK 4, Qt 6 and xterm (16 tests).

The tray app was also driven by hand-written scripts, not in the repo, in Chromium: both hotkeys
with either layout active, NumLock, CapsLock, `--trigger`, nothing selected, every tray item except
Convert clipboard, and quitting, with and without xfce4-clipman.
