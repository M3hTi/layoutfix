# xkb `ir` vs Windows Persian layouts

Dumped on 2026-11-04 with `spikes/xkb-dump` (libxkbcommon 1.13.1, xkb-data 2.46, Ubuntu 26.04
in WSL, rules evdev, model pc105). The dumps are in `spikes/xkb-dump/out/`. The variants defined
in `symbols/ir` are `pes` (default), `pes_keypad`, `winkeys`, `azb`, `ku`, `ku_f`, `ku_alt`,
`ku_ara`, `ave`.

## Result

| xkb | closest Windows layout | key-level differences (of 98) |
|---|---|---|
| `ir` (default `pes`) | **00050429 Persian (Standard)** | 3 Persian + 2 LSGT |
| `ir(winkeys)` | **00000429 Persian (legacy)** | 3 |
| `ir(pes_keypad)` | identical to `ir` on the main block | 0 |

The spec's "Persian Standard (ISIRI 9147) = xkb `ir`" is **confirmed**, with these differences:

| key | level | xkb `ir` | Windows 00050429 |
|---|---|---|---|
| TLDE | shift | `÷` U+00F7 | ZWJ U+200D |
| AE04 | shift | `﷼` U+FDFC (rial sign, one char) | `ریال` (4 chars) |
| AB02 | shift | `ٓ` U+0653 (maddah above) | `ط` U+0637 |
| LSGT | base/shift | `<` `>` | `\` `|` |

`ir(winkeys)` vs 00000429: Shift+R gives `﷼` instead of `ريال`, and `أ`/`إ` are swapped between
Shift+B and Shift+N.

LSGT is a keyboard-model difference, not a Persian one: xkb `us` on pc105 also gives `<` `>`
there, while Windows US gives `\` `|`. For Standard / `ir`, the US and Persian LSGT match each
other on both systems, so the key converts to itself. Legacy and `winkeys` put `پ` there.

## Consequences

- Two of the three Standard collisions (`x`/Shift+X both `ط`, `` ` ``/`~` both ZWJ) do not exist
  on xkb `ir`. Only Shift+B/Shift+Space → ZWNJ remains. The round-trip test's
  `KNOWN_COLLISIONS` will need a per-table set once runtime xkb tables are tested (Phase 3).
- Neither OS has a single `لا` key on base/Shift. The multi-char path is still needed for
  `ریال`, and on Linux the rial sign is a single char.
- Phase 3 mapping for Auto variant detection: xkb `ir` / `ir(pes)` / `ir(pes_keypad)` →
  Standard tables, `ir(winkeys)` → legacy tables, with runtime xkbcommon tables overriding the
  bundled ones.
