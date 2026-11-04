# Phase-0 spikes (throwaway)

Standalone crates and tools, not part of the main workspace. They print lengths and timings
only, never selected text.

## win-clipboard (Windows)

```
cd spikes/win-clipboard
cargo run -- dump-layouts   # writes out/<KLID>.tsv (US, Persian legacy, Persian Standard) via ToUnicodeEx
cargo run -- roundtrip      # clipboard snapshot → write → read → restore, byte-identical check
cargo run -- hotkey         # Ctrl+Alt+Space: UIA read attempt, then copy → flip → delayed-render paste → restore
cargo run -- history        # can an unpackaged process delete a Win+V history entry? (yes; needs STA)
```

`out/*.tsv` became the bundled layout data in `crates/core/layouts/`.

## wayland-probe (Linux)

See `docs/adr/0002-wayland-strategy.md` for the commands and the matrix to fill in.

## xkb-dump (Linux / WSL)

```
gcc -O2 -o xkb_dump xkb_dump.c /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0   # no -dev package needed
./xkb_dump ir > out/ir.tsv; ./xkb_dump ir winkeys > out/ir-winkeys.tsv
```

Results: `docs/research/xkb-ir.md`.
