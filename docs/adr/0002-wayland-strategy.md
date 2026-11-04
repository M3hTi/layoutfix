# ADR 0002 — Wayland strategy (GNOME, KDE Plasma)

- Status: **Proposed — test matrix NOT yet filled in.** Phase 0 ran on Windows only, with no
  Linux machine available. The probe is written and compiles for `x86_64-unknown-linux-gnu`; the
  empirical runs are still to do.
- Date: 2026-11-04

## Context

Wayland gives clients no global key grabs, no synthetic input and, for unfocused clients, no
clipboard or primary-selection access. Each of these needs a portal or a compositor protocol.
Support differs between Mutter (GNOME) and KWin (KDE).

## What desk research established (sources quoted in the Phase-0 notes)

| Topic | Finding | Source |
|---|---|---|
| GlobalShortcuts portal, GNOME | First in xdg-desktop-portal-gnome **48** ("Add global shortcuts portal backend"), with fixes in 49, 50 and 51 | x-d-p-gnome NEWS |
| GlobalShortcuts portal, KDE | Not confirmed from sources (invent.kde.org renders with JS). Commonly reported since Plasma 5.27; **to verify with the probe** | — |
| RemoteDesktop restore tokens | Spec v2 `persist_mode` / `restore_token` on `SelectDevices`. GNOME 45 "Implement restoration of remote desktop sessions" | portal spec, x-d-p-gnome NEWS |
| RemoteDesktop + EIS | GNOME 45 added `ConnectToEIS`. After EIS is connected, `Notify*` calls fail, so use one or the other | portal spec |
| Clipboard portal | Works only inside a RemoteDesktop/InputCapture session: `RequestClipboard` before `Start`, then `SelectionRead`/`SetSelection`/`SelectionWrite`. It exposes the regular clipboard, not PRIMARY | portal spec, ashpd 0.13 `clipboard` |
| wl-clipboard-rs | Needs `ext-data-control` or `wlr-data-control` (PRIMARY needs ext-data-control or wlr v2+). KWin implements wlr-data-control. **Mutter NEWS 48–51 has no data-control entry**, so expect `MissingProtocol` on GNOME | wl-clipboard-rs README, Mutter NEWS |
| enigo libei | README marks libei "Experimental", selected at **compile time** (`--features libei,tokio`). Tested on GNOME Wayland only, Plasma only via XWayland. Restore-token support exists | enigo README |
| uinput fallback | Needs write access to `/dev/uinput`: a udev rule plus group membership. Hence root once at install, which spec §9 says to ask about first | — |

## Proposed strategy (to confirm with the matrix)

| Need | GNOME (48+) | KDE Plasma 6 | Fallback |
|---|---|---|---|
| Hotkey | GlobalShortcuts portal (ashpd) | GlobalShortcuts portal | Desktop custom shortcut → `layoutfix --trigger smart` (always works; setup steps in UI) |
| Read selection | RemoteDesktop session: send Ctrl+C (Ctrl+Shift+C in terminals) via `NotifyKeyboardKeysym`, read via **Clipboard portal** | `wl-clipboard-rs` PRIMARY (no keystroke needed) | XWayland PRIMARY read (x11rb), if Mutter/KWin bridge it to unfocused X clients |
| Write | Clipboard portal `SetSelection` + Ctrl+V via RemoteDesktop; or type keysyms (Type mode) | wl-clipboard-rs set CLIPBOARD + Ctrl+V via RemoteDesktop | uinput (opt-in, documented udev rule) |
| Restore clipboard | Snapshot via Clipboard portal before Ctrl+C, re-offer it after paste | wl-clipboard-rs snapshot/restore | — |
| Layout switch | Best effort: `gsettings` input-sources / GNOME Shell. Hide if not working | D-Bus `org.kde.keyboard /Layouts` (method names to confirm by introspection) | hidden |

Use **ashpd directly, not enigo**. enigo's libei backend is experimental, and its backend is
chosen at compile time, which conflicts with one binary for X11 + Wayland. We already need ashpd
for GlobalShortcuts and Clipboard, so RemoteDesktop keysyms add no dependency.

Persistence: request `PersistMode::ExplicitlyRevoked` and store the restore token in the app
config dir, so the permission dialog appears once.

## Spike probe — how to fill in the matrix

`spikes/wayland-probe` (Linux only). Build it with `cargo build --release` on the target machine,
then in each session:

```
wayland-probe env            # session type, portal versions, /dev/uinput access
wayland-probe primary-wl     # select text in Firefox first, then run from a terminal
wayland-probe primary-x11
wayland-probe shortcuts      # press Ctrl+Alt+Space within 30 s (with another app focused)
wayland-probe type           # focus gedit/kate within 4 s; does "ok سلام" appear? Run twice: dialog only the first time?
wayland-probe copy-replace   # select text in an app and focus it within 4 s; add --terminal for terminals
wayland-probe layout
wayland-probe session-latency     # after `type`: kept-open vs per-trigger session; watch for an indicator
wayland-probe clipboard-restored  # Clipboard portal on a fresh vs token-restored session
```

Target environments (per review): Ubuntu 25.04+ (GNOME 48+), Fedora KDE / Kubuntu 25.04+
(Plasma 6), Ubuntu 24.04 (GNOME 46, the fallback path with no GlobalShortcuts portal).

Each command prints `RESULT <cmd>: OK|FAIL — reason`. Only lengths are printed, never text.

## Test matrix (to fill)

| Capability | Method | GNOME 48+ | KDE Plasma 6 | GNOME 46 (24.04) |
|---|---|---|---|---|
| Hotkey | GlobalShortcuts portal | ? | ? | ? (expect absent) |
| Hotkey | custom shortcut → `--trigger` | ? | ? | ? |
| Read | wl-clipboard-rs PRIMARY | ? (expect FAIL) | ? | ? |
| Read | XWayland PRIMARY | ? | ? | ? |
| Read | RemoteDesktop Ctrl+C + Clipboard portal | ? | ? | ? |
| Write | RemoteDesktop keysyms (Latin) | ? | ? | ? |
| Write | RemoteDesktop keysyms (Persian, Unicode keysyms) | ? | ? | ? |
| Write | Clipboard portal SetSelection + Ctrl+V | ? | ? | ? |
| Permission | dialog only on first run (restore token) | ? | ? | ? |
| Session | kept-open: per-trigger latency / persistent indicator? | ? | ? | ? |
| Session | per-trigger with token: latency / dialog or flash? | ? | ? | ? |
| Clipboard | Clipboard portal enabled on token-restored session | ? | ? | ? |
| Layout switch | gsettings / org.kde.keyboard | ? | ? | ? |
| Fallback | /dev/uinput writable | ? | ? | ? |

## Open questions for review

1. Do you have GNOME 48+ and Plasma 6 machines or VMs to run the probe, or should I set one up
   (for example, Fedora Workstation and Fedora KDE VMs)?
2. Persian through Unicode keysyms (`0x0100_0000 | cp`) depends on the compositor creating a
   temporary keymap entry. If that fails, Type mode on Wayland is Latin-only and paste is the
   only path for Persian.
3. uinput needs a one-time root step (udev rule). Per spec §9 I won't add it without your OK.
