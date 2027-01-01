# ADR 0007 — Packaging, CI and install docs (Phase 6)

- Status: **Proposed**. Nothing is built or published yet.
- Date: 2027-01-01
- Spec: §8 (packaging and docs), §9 phase 6. Checked against Tauri 2.12.5's source and its docs.

## 1. Goal

Someone who isn't a developer can download LayoutFix, install it, and remove it again without
leftovers. Every change is tested on Windows and Linux.

**In scope:** a Windows installer, a `.deb`, an AppImage, GitHub Actions, and a full README.

**Not in scope:** Wayland (Phase 4), macOS, ARM, `.rpm`, Flatpak, app stores, and automatic updates.
An updater would need network access, and the README promises the app has none.

**It fails if** an update loses settings, if uninstalling leaves LayoutFix starting at login, or if
a package only works on the computer it was built on.

## 2. Packages

| | Windows | Debian, Ubuntu | Other Linux (X11) |
|---|---|---|---|
| File | NSIS `-setup.exe`, 64-bit | `.deb`, 64-bit | AppImage, 64-bit |
| Installs for | The current user, no administrator rights | The whole computer (`sudo apt install`) | Nothing to install |
| Oldest system | Windows 10 (tested on 11 only) | Ubuntu 22.04, Debian 12 | About the same age |
| Expected size | Measured in the build | Measured in the build | Over 70 MB, it carries its own web view |

### Windows

- **Web view:** Windows 11 and current Windows 10 already have WebView2. If it's missing, the
  installer downloads it from Microsoft. Including it would add about 127 MB for everyone.
- **Languages:** English and Persian, following Windows' language. Tauri 2.12.5 calls Persian
  `Persian`, but NSIS calls it `Farsi`. The fixed version isn't in the release we use, so the build
  must prove that the Persian pages really appear right to left. The fallback is our own text file.
- **Uninstalling** removes the start at login entry (Tauri's template does this) and, if the user
  ticks the box, the settings. A small hook also removes the `StartupApproved` value found in Phase 5.
- **Updating** is running the newer installer. It closes the app and keeps settings.

### Linux

- Both files are built in an Ubuntu 22.04 container. A newer system would raise the minimum glibc.
- The `.deb` must depend on `libayatana-appindicator3-1`, or there is no tray icon.
- Start at login works from an AppImage: the plugin uses the AppImage's own path, not the temporary
  one. Moving the file breaks the entry.

### Name

Users see "LayoutFix" everywhere. The program stays `layoutfix`, so `layoutfix --trigger smart` is
unchanged. On Linux the package stays `layoutfix` too, because Tauri would turn "LayoutFix" into
`layout-fix`. The identifier `app.layoutfix` doesn't change, so existing settings are kept.

## 3. Signing

The first release is **unsigned**. That has a real cost for users:

- Windows warns about an unknown app. Users must choose to run it anyway.
- Windows 11 with Smart App Control on blocks it completely. There is no exception for one app.

A certificate doesn't remove the first warning at once; reputation builds up over releases. Adding
one later only changes the build configuration. Each release lists SHA-256 checksums, and the README
explains the warning.

## 4. GitHub Actions

| Workflow | Runs on | Does |
|---|---|---|
| `ci.yml` | Every push and pull request | Formatting, clippy, tests and the UI type check on Windows and Linux; the X11 tests in their Docker image |
| `release.yml` | A tag like `v0.1.0` | Builds the three files, tests installing them, and creates a **draft** release with checksums |

- A person publishes the draft. Nothing goes public by itself.
- Only the release job may write to the repository. It uses GitHub's own `gh` tool, so no third-party
  action gets that access.
- The release fails if the tag and the app version differ.
- **Differs from the spec:** it asks for a UI lint. I suggest TypeScript's strict and unused-code
  checks instead of ESLint and its packages.

## 5. Legal files

- Add `LICENSE` (MIT). The project says MIT, but the file is missing.
- Ship `LICENSE` and `THIRD_PARTY_NOTICES.md` in every package. The word lists are CC BY-SA 4.0 and
  need attribution wherever the program goes.
- Add the licence texts of the bundled Rust and JavaScript packages. 5 Windows dependencies are under
  MPL-2.0, which also asks us to say where their source is. None is GPL.

## 6. README

Features, install and uninstall steps, the Windows warning, a platform table (works, limited, not
supported, not tested), privacy, limits, and building from source. In English. A Persian version is
a good later addition.

## 7. New dependency

`@tauri-apps/cli`, for building only. It isn't part of the app.

## 8. Testing

| What | Where |
|---|---|
| Install, start, trigger a fix, update over an older version, uninstall, look for leftovers | Windows runner on GitHub |
| The same for the `.deb` | Clean Ubuntu 22.04, 24.04 and Debian 12, 13 containers |
| The AppImage starts, shows its tray icon and fixes text | The same containers |
| Persian and English installer pages | Screenshots |

Installing on the owner's own PC is a separate question and needs their permission.

## 9. Build order

1. Names, `LICENSE`, notices, and the Windows installer.
2. `.deb` and AppImage.
3. CI and release workflows.
4. README.
5. Review stop. Publishing version 0.1.0 is a separate decision.

## 10. Decisions for the owner

1. **GitHub repository:** the project has no remote. CI and downloads need one, and only a public one
   lets everyone download. Steps 1, 2 and 4 don't need it.
2. **Name in `LICENSE`:** the copyright holder's name, which becomes public.
3. **Signing:** start unsigned, as suggested, or get a certificate first.
4. **Order:** release with X11 only and say so clearly, as suggested, or wait for Wayland.
