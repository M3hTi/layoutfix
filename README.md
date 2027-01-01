# layoutfix

Fix Persian ⇄ English text typed with the wrong keyboard layout: select it, press a hotkey,
and only the wrongly typed parts are replaced in place.

`من امروز به lnvsi رفتم` → `من امروز به مدرسه رفتم` · `I said اثممخ to him` → `I said hello to him`

## What it does

- **Smart fix** (`Ctrl+Alt+Space`) changes only the words that make sense in the other layout.
- **Force flip** (`Ctrl+Alt+Shift+Space`) converts everything you selected.
- **Convert clipboard** fixes copied text, for places where replacing in place isn't possible.
- Works in both directions, also in mixed text. Links, emails and code-like words are left alone.
- Your clipboard is restored after each fix.
- Settings window in English and Persian.

## Install

Download the file for your system from
[Releases](https://github.com/M3hTi/layoutfix/releases).

**Windows 10 and 11 (64-bit):** run `LayoutFix_…_x64-setup.exe`. It needs no administrator rights.

The installer isn't signed, so Windows warns about an unknown app: choose **More info**, then
**Run anyway**. If Smart App Control is on, Windows 11 blocks it, and there is no exception for a
single app. To check that your download is the original, compare its SHA-256 checksum
(`Get-FileHash <file>` in PowerShell) with `SHA256SUMS.txt` on the release page.

**Ubuntu 22.04+, Debian 12+ and relatives (64-bit, X11 session):**

```
sudo apt install ./layoutfix_…_amd64.deb
```

**Other Linux systems (64-bit, X11 session):** make the `.AppImage` file executable and run it.

**Updating:** install the newer version the same way. Your settings are kept. layoutfix never checks
for updates itself, because it has no network access.

**Uninstalling:** Windows Settings → Apps → LayoutFix, or `sudo apt remove layoutfix`. For the
AppImage, turn off **Start at login** first, then delete the file.

## Platforms

| System | Status |
|---|---|
| Windows 11 | Works |
| Windows 10 | Should work, not tested |
| Linux, X11 session | Works in the tested setup; see the limits below |
| Linux, Wayland session | Not supported yet: layoutfix doesn't start |
| macOS, ARM computers | Not supported |

Ubuntu and Debian with GNOME start a Wayland session by default. To use layoutfix there, choose the
**Xorg** session on the login screen, if your version still offers one.

## Settings

Open **Settings…** from the tray menu, or start layoutfix again while it runs (some Linux desktops
hide tray icons). It has the shortcuts, how text is inserted, words to never convert, excluded apps,
start at login, a test box, and English and Persian. Changes apply immediately.

They are stored in `%APPDATA%\app.layoutfix\settings.json` on Windows and
`~/.local/share/app.layoutfix/settings.json` on Linux. A damaged file is kept as
`settings.json.bad`, and layoutfix starts with the defaults.

## Privacy

layoutfix never logs, stores or transmits the text you select. It has no network access.
Text in the settings window's test box isn't saved either.
Diagnostics (`LAYOUTFIX_LOG=1`) record only which code path ran, lengths, counts and timings.
To read and replace text it may briefly use the clipboard; your clipboard is restored
afterwards. Temporary contents are kept out of Windows clipboard history and the cloud
clipboard.

## Known limitations (Windows)

- **WSLg:** if WSL with GUI support is running, its clipboard sync (`msrdc.exe`) reads every
  clipboard change and ignores the "don't record this" markers. The temporary converted text
  and your restored clipboard also reach the WSL clipboard. That stays on your machine; nothing
  goes to the cloud.
- **Terminals** never receive synthesized keystrokes. Select the text: the converted result is
  put on the clipboard for you to paste. Or copy the text and use **Convert clipboard**.
- **Administrator windows** can't be fixed from a non-elevated layoutfix (Windows UIPI).
- **Start at login:** turned on while layoutfix runs as administrator, it applies to every user of the
  computer. If you move the program, turn it off and on again.

## Known limitations (Linux X11)

- **Clipboard managers** may record the text you fix. The selected text is copied by the app itself,
  and some managers (xfce4-clipman) also ignore the "don't record this" hint on the converted text.
- **Terminals** never receive synthesized keystrokes, same as on Windows. Terminals built into an
  editor, like VS Code's, can't be told apart from the editor yet, so don't use the hotkey there.
- Quitting layoutfix after a fix empties the clipboard if your desktop has no clipboard manager.
- **Inserting by typing** (off by default) makes every open app reload its keyboard map, so they can
  lag for a moment after a long fix. Pasting doesn't.
- **Wine** apps may not work at all.
- **Wayland** sessions aren't supported yet.

**Not tested yet on Linux:** full desktops (GNOME, KDE Plasma and others; tests ran on a minimal
X11 session), VS Code, Firefox with the finished app, Telegram Desktop, Java apps, terminals other
than xterm, and input methods such as IBus and Fcitx.

## Build from source

You need Rust 1.90+, Node.js 24, and [Tauri's system packages](https://v2.tauri.app/start/prerequisites/).

```
npm --prefix ui ci
npm --prefix ui run build && cargo run -p layoutfix    # run it
ui/node_modules/.bin/tauri build                       # make the installer
```

The Linux packages are built in the container in `packaging/Dockerfile`.

## License

MIT, see `LICENSE`. The embedded word lists are CC BY-SA 4.0, see `THIRD_PARTY_NOTICES.md`.

Decisions and details: `docs/adr/`.
