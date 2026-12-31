# layoutfix

Fix Persian ⇄ English text typed with the wrong keyboard layout: select it, press a hotkey,
and only the wrongly typed parts are replaced in place.

`من امروز به lnvsi رفتم` → `من امروز به مدرسه رفتم` · `I said اثممخ to him` → `I said hello to him`

**Status:** in development. Windows (Phase 2) and Linux X11 (Phase 3) backends and the tray app
work; Wayland, the settings window and packaging are next.
Full install instructions and the platform table come with packaging (Phase 6).

## Privacy

layoutfix never logs, stores or transmits the text you select. It has no network access.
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

## Known limitations (Linux X11)

- **Clipboard managers** may record the text you fix. The selected text is copied by the app itself,
  and some managers (xfce4-clipman) also ignore the "don't record this" hint on the converted text.
- **Terminals** never receive synthesized keystrokes, same as on Windows. Terminals built into an
  editor, like VS Code's, can't be told apart from the editor yet, so don't use the hotkey there.
- Quitting layoutfix after a fix empties the clipboard if your desktop has no clipboard manager.
- **Wine** apps may not work at all.
- **Wayland** sessions aren't supported yet.

**Not tested yet on Linux:** full desktops (GNOME, KDE Plasma and others; tests ran on a minimal
X11 session), VS Code, Firefox with the finished app, Telegram Desktop, Java apps, terminals other
than xterm, and input methods such as IBus and Fcitx.

Decisions and details: `docs/adr/`. Third-party data: `THIRD_PARTY_NOTICES.md`.
