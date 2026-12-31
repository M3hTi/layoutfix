# Third-party notices

## FrequencyWords — word frequency lists

- Files: `crates/core/data/en_50k.txt`, `crates/core/data/fa_50k.txt` (embedded in the binary)
- Source: https://github.com/hermitdave/FrequencyWords (`content/2018/{en,fa}/*_50k.txt`)
- Author: Hermit Dave. Derived from OpenSubtitles 2018 (http://opus.nlpl.eu/OpenSubtitles2018.php).
- License: **CC BY-SA 4.0** for content (https://creativecommons.org/licenses/by-sa/4.0/). The
  upstream README says: "MIT License for code. CC-by-sa-4.0 for content."
- The files are included unmodified. layoutfix normalizes and filters them in memory at runtime.
  The MIT license of layoutfix does not apply to these files.

## LayoutFixer — detection approach (inspiration only)

- https://github.com/sina-developer/LayoutFixer, MIT License.
- layoutfix borrows the *approach*: only flip a word when the other reading is a real word, and
  2-letter words need a wrong neighbour. No code was copied or ported.

## Keyboard layout tables

`crates/core/layouts/*.tsv` were generated on Windows 11 with `ToUnicodeEx` (see
`spikes/win-clipboard`). They are factual key→character data of the US, Persian (00000429) and
Persian Standard (00050429) layouts.

## Settings window

- **Design:** colours and control sizes follow the default theme of
  [GPUI Kit](https://github.com/longbridge/gpui-kit) (Apache-2.0), which is based on
  [shadcn/ui](https://ui.shadcn.com) (MIT). Values only; no code was copied.
- **Bundled code:** [React](https://react.dev) and React DOM (MIT), and
  [`@tauri-apps/api`](https://github.com/tauri-apps/tauri) (MIT or Apache-2.0).
