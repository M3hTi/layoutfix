# layoutfix

Fix Persian ⇄ English text typed with the wrong keyboard layout: select it, press a hotkey,
and only the wrongly typed parts are replaced in place.

`من امروز به lnvsi رفتم` → `من امروز به مدرسه رفتم` · `I said اثممخ to him` → `I said hello to him`

**Status:** in development. Windows backend and tray app done (Phase 2); Linux X11 next.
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

Decisions and details: `docs/adr/`. Third-party data: `THIRD_PARTY_NOTICES.md`.
