# ADR 0006 — Settings window (Phase 5)

- Status: **Accepted** (2026-12-31).
- Date: 2026-12-31
- Spec: §6 (settings UI), §9 phase 5. Architecture: ADR 0001.
- Approved so far: React + TypeScript + Vite + plain CSS, in GPUI Kit's default light and dark look,
  with the store and autostart plugins.

## 1. Goal

Today every setting is a built-in default, and hotkeys can only be changed with environment
variables. This phase adds a window where the user can change them. Changes apply immediately,
survive a restart, and work the same in English (left to right) and Persian (right to left).

**In scope:** the settings window with a Test box, saved settings, start at login, excluded apps,
ignored words (ADR 0003), a Persian translation of the window, tray menu and notifications.

**Not in scope:**

- The Wayland shortcut helper from spec §6. It depends on ADR 0002 and moves to Phase 4.
- Installers and CI (Phase 6).
- Settings sync, import/export, profiles, or a theme picker.

**It fails if** a settings mistake can lose the user's clipboard or text, if a bad settings file
stops the app from starting, or if Persian is only a translated copy of a left-to-right window.

## 2. Approaches considered

| | Trade-off |
|---|---|
| **A. React window styled like GPUI Kit (chosen)** | Follows the spec and mirrors properly for Persian. The controls are restyled web controls, so an open dropdown list looks like the system's. |
| B. Native window with GPUI Kit itself | The real components. Needs Rust 1.100 (1.99.1 is installed) and a Vulkan driver on Linux. Its docs say it has no app-wide right-to-left switch. |
| C. React with shadcn/ui, Tailwind and Radix | Same visual family with ready-made components, but many more packages for a handful of controls. |

## 3. Architecture

```
ui/  (React)                       src-tauri/  (Rust)                      crates/
┌──────────────┐  load, save      ┌──────────────────────────┐
│ App.tsx      │ ───────────────► │ ui.rs      commands      │
│ pages/*.tsx  │  preview         │   │                      │   ┌──────────────┐
│ controls.tsx │  record_hotkeys  │   ├► settings.rs  file   │   │ core         │
│ style.css    │  set_autostart   │   ├► hotkeys             ├──►│ platform     │
│ locales/     │ ◄─────────────── │   └► AppState (live)     │   │  .configure()│
└──────┬───────┘  new state       └──────────────────────────┘   └──────────────┘
       └── en.json and fa.json are also compiled into the Rust side (tray, notifications)
```

**Rust owns every setting.** The window displays the state and asks for changes. It has no access to
files, plugins or the system.

### Commands

| Command | What it does |
|---|---|
| `load` | Returns the settings, start-at-login state, shortcut errors, built-in terminal list, last used app and version |
| `save(settings)` | Checks, applies and stores the settings, then returns the state that is really in effect, with an error per rejected field |
| `set_autostart(on)` | Turns start at login on or off, and returns what the system reports |
| `preview(text, mode)` | Runs the core on the Test box text; returns the result and a report per word |
| `record_hotkeys(on)` | Pauses our own shortcuts while the user records a new one |

Rust sends no events to the window. The window calls `load` when it opens and when it regains focus,
so the last used app and start-at-login state stay current.

### Applying changes without a restart

- `AppState.settings` becomes `RwLock<Arc<Settings>>`. Each fix takes one copy when it starts, so a
  change can't affect a fix that is already running.
- `Platform` gets `configure(Config)`, because the Windows and X11 backends keep their own copy of
  the timeout, clipboard and terminal settings.
- `Platform` also gets `last_app() -> Option<AppId>`, for the "Add last used app" button. Both
  backends already track that window and already skip our own.

### Window lifecycle

- The window is created when opened and destroyed when closed, so the tray app doesn't keep a web
  view in memory. Closing it leaves the app running.
- Tauri's docs warn that creating a window inside an event handler deadlocks on Windows, so it is
  created from a separate thread.
- It opens from a new tray item, **Settings…**, or by **starting LayoutFix again** while it runs.
  The second way matters on GNOME, which hides tray icons unless an extension is installed.
- Opening it twice focuses the existing window.

### Building

- `npm --prefix ui run build` writes `ui/dist`, and `tauri.conf.json` points there.
- Tauri refuses to compile when that folder is missing. `build.rs` therefore creates a placeholder
  page, so `cargo test` still works on a machine without Node. It also watches the folder, so a new
  UI build is picked up.
- `src-tauri/frontend/` is removed.

### Dependencies

| | Packages |
|---|---|
| In the window | `react`, `react-dom`, `@tauri-apps/api` |
| Build only | `vite`, `@vitejs/plugin-react`, `typescript`, `@types/react`, `@types/react-dom` |
| Rust | `tauri-plugin-store` 2.5, `tauri-plugin-autostart` 2.7, `serde_json` (already in the lockfile) |

No router, state library, CSS framework, icon package, i18n library or bundled font. None of these
needs admin rights, a daemon or network access while running.

## 4. UI structure

One window, 760 × 560, resizable down to 640 × 480. A sidebar on the starting side, one page at a
time, and only the page scrolls.

```
English                                       Persian (mirrored)
┌───────────┬───────────────────────────┐     ┌───────────────────────────┬───────────┐
│ General   │ Shortcuts                 │     │                 میان‌برها │     عمومی │
│▐Shortcuts▌│ ┌───────────────────────┐ │     │ ┌───────────────────────┐ │▐میان‌برها▌│
│ Fixing    │ │Smart fix   [Ctrl+Alt…]│ │     │ │[Ctrl+Alt…]  اصلاح خودکار│ │     اصلاح │
│ Apps      │ │ ⚠ Used by another app │ │     │ │  ⚠ در برنامه‌ای دیگر  │ │ برنامه‌ها │
│ Test      │ └───────────────────────┘ │     │ └───────────────────────┘ │    آزمایش │
└───────────┴───────────────────────────┘     └───────────────────────────┴───────────┘
```

| Page | Setting | Control | Default |
|---|---|---|---|
| **General** | Language: English, فارسی | list | English |
| | Start at login | switch | off |
| | Notify after each fix | switch | off |
| **Shortcuts** | Smart fix | recorder | `Ctrl+Alt+Space` |
| | Force flip | recorder | `Ctrl+Alt+Shift+Space` |
| | Convert clipboard | recorder, can be empty | not set |
| **Fixing** | How to insert text: paste, type | list | paste |
| | Restore clipboard | switch | on |
| | Copy timeout, 100–2000 ms | number | 300 |
| | Switch keyboard layout after a fix | switch | off |
| | Persian layout: automatic, Standard, Legacy | list | automatic |
| | Convert digits | switch | on |
| | Words to never convert | word list | empty |
| **Apps** | Excluded apps | app list | empty |
| | Terminals | app list | built-in list |
| **Test** | Text in; result and a reason per word out | text box | empty |

- There is no Save button. Switches and lists apply at once; text and number fields apply on Enter or
  when the field loses focus.
- An error appears under its own row, and the last working value stays in effect.
- Error notifications always show. "Notify after each fix" only controls the success message.
- **Enabled** stays in the tray menu only and isn't saved, as today: the app always starts enabled.

### Recording a shortcut

1. The user clicks the field, and our own shortcuts are paused. Otherwise pressing the current one
   would run a fix instead of being recorded.
2. The next key combination is taken by physical key, so recording works with a Persian layout
   active. `Esc` cancels. `Backspace` clears Convert clipboard, the only optional one.
3. Rust registers the new shortcut. If that fails, the old one is registered again and the row says
   why.
4. Shortcuts resume when recording ends, when the field loses focus, and when the window closes. Rust
   handles the last case itself, so a crashed page can't leave them off.

Refused: combinations without Ctrl, Alt or Win; one already used by another LayoutFix action; and
`Ctrl+C` / `Ctrl+V`, which LayoutFix sends itself.

A combination owned by another program may never reach the window. While recording, the row therefore
shows "Nothing happens? Another app is probably using those keys."

### Excluded apps

- Smart fix and Force flip do nothing in an excluded app: no keystrokes and no clipboard access. From
  a hotkey or `--trigger` this is silent. From the tray, a notification explains why.
- The shortcut is still captured, because it is registered system-wide. The excluded app won't see it.
- Convert clipboard still works, because it never touches the app.
- Apps match by program name or window class, ignoring case, like the terminal list. **Add last used
  app** fills in the name, so nobody has to know that VS Code is `code.exe`.

### Terminals

The built-in terminals are shown but can't be removed; users can add their own. Without this
protection LayoutFix would send Ctrl+C to the terminal, which can stop a running command.

### Words to never convert

- Matched as typed, ignoring case. In Smart mode a listed word stays as it is, and doesn't influence
  the words around it.
- This also holds when the word is the whole selection. Today a single unknown word is flipped
  anyway, so the core's fallback has to respect the list too.
- Force flip ignores the list: it is an explicit request to convert everything.

### Test box

It uses the same engine as a real fix: the installed layouts and current settings. Each word shows
its reading on the other layout, the decision, and both scores. The result updates while typing, after
a 150 ms pause.

## 5. Visual design

Values come from GPUI Kit's default theme (`default-theme.json`, `theme/mod.rs`, `sizing.rs`,
`switch.rs`, `setting/*`; main branch, read 2026-12-31). They become CSS variables with the same
names. The window follows the system's light or dark setting.

| Colour | Light | Dark |
|---|---|---|
| background | `#ffffff` | `#0a0a0a` |
| foreground | `#0a0a0a` | `#fafafa` |
| muted / muted foreground | `#f5f5f5` / `#737373` | `#262626` / `#a3a3a3` |
| border | `#e5e5e5` | `#262626` |
| input border | `#e5e5e5` | `#2f2f2f` |
| focus ring | `#a3a3a3` at 50% | `#737373` at 50% |
| primary / its text | `#171717` / `#fafafa` | `#fafafa` / `#171717` |
| primary hover / pressed | `#262626` / `#0a0a0a` | `#f5f5f5` / `#e5e5e5` |
| secondary / hover / pressed | `#e5e5e5` / `#e5e5e5` / `#d4d4d4` | `#262626` / `#292929` / `#212121` |
| sidebar / its text | `#fafafa` / `#171717` | `#0a0a0a` / `#f5f5f5` |
| selected sidebar item | `#e5e5e5` | `#262626` |
| switch, off | `#d4d4d4` | `#404040` |
| error text (`base.red`) | `#dc2626` | `#f87171` |
| warning icon (`base.yellow`) | `#ca8a04` | `#facc15` |

| Part | Value |
|---|---|
| Corner radius | 6 px |
| Font | system UI font; 14 px for rows and controls, 12 px for keycaps |
| Settings group | 1 px border, 16 px padding, 16 px between rows, small grey title above |
| Row | title with a grey description under it; control on the opposite side; 12 px gap |
| Page | header with 16 px padding and a bottom line; 16 px around groups |
| Buttons, inputs, lists | 32 px high; 10 px side padding |
| Switch | 36 × 20 px track, 16 px thumb, 2 px inset; on = primary |
| Sidebar item | 8 px padding, 6 px radius; selected = filled, medium weight |
| Keycap | 1 px border, 3 px radius, 4 px side padding, at least 20 px wide |
| Focus | 3 px ring outside the border |
| Disabled | 50% opacity |

Our choices, where GPUI Kit's value doesn't carry over:

- The sidebar is 200 px instead of 250, to suit the smaller window (GPUI Kit allows 160–360).
- The switch moves in 120 ms with a CSS transition instead of a spring animation, and not at all when
  the system asks for reduced motion.
- Warning text uses the normal text colour with a yellow icon. The yellow alone has a contrast of
  only 2.9:1 on white, too low to read.
- The light input border (1.3:1) and the off switch (1.5:1) are also faint. The exact colours stay, as
  requested. The thumb position shows a switch's state too, and the borders and tracks get darker when
  the system asks for more contrast. In Windows high-contrast mode the system's own controls appear.

Controls are real `<button>`, `<select>`, `<input>` and `<textarea>` elements. A switch is a
checkbox with `role="switch"`. Keyboard and screen reader support then come from the browser, and
every control gets a visible label.

GPUI Kit (Apache-2.0) and shadcn/ui, the source of its default theme, are credited in
`THIRD_PARTY_NOTICES.md`.

## 6. Persian and English

- Changing the language sets `lang` and `dir` on the whole page at once, without a restart. The tray
  menu, tooltip, window title and later notifications change with it.
- CSS uses only logical properties (`margin-inline-start`, never `margin-left`), so there is one
  stylesheet for both directions. The sidebar, rows, switch thumb and list arrows all mirror.
- These stay left to right inside Persian text: shortcuts, app names, and numbers in fields. They are
  isolated, so they can't scramble the words around them.
- User text (the Test box, its result and the word list) gets its direction from its own content.
- Persian text gets no letter spacing, no forced capitals and slightly taller lines.
- All strings are in `ui/src/locales/en.json` and `fa.json`, used by both React and Rust. A test fails
  if a key or a `{placeholder}` is missing from either one.
- The few error messages LayoutFix writes itself are translated. Details that come from the operating
  system stay in the system's language.
- I write the Persian text. **It needs a read-through by a Persian reader before release.**

## 7. Saving settings

- File: `settings.json`, one entry per setting.
  - Windows: `%APPDATA%\app.layoutfix\`
  - Linux: `~/.local/share/app.layoutfix/`
- Saved right after each accepted change, not only on exit.
- **Every entry is checked on its own.** A missing, unknown or invalid value falls back to that
  setting's default and leaves the others alone. This also covers upgrades, so there is no version
  number.
- **Damaged file:** the store plugin ignores one silently and then overwrites it on exit, which would
  lose the user's settings for good. LayoutFix checks the file first. If it isn't valid, it is renamed
  to `settings.json.bad`, defaults are used, and a notification says so.
- **If saving fails** (disk full, no permission), the change stays active for this session and the
  window says it wasn't saved.
- The plugin writes the file in place, so a power cut mid-write can damage it. The step above handles
  that. `shortcut:` settings changed since the last good save are lost then; write to a temporary file
  and rename it if this ever happens in practice.
- The `LAYOUTFIX_HOTKEY_*` variables are removed, as ADR 0004 planned. `LAYOUTFIX_LOG` stays.
- Only settings are stored. Words and app names the user adds are stored because they are settings.

## 8. Tauri plugins and permissions

Both plugins are called from Rust only, so their JavaScript packages aren't needed.

**Store** reads and writes the file described above.

**Autostart** registers LayoutFix with the system:

- Windows: a `Run` registry entry. Linux: a `.desktop` file in `~/.config/autostart`.
- The system is the source of truth, so this isn't in `settings.json`. If the user turns it off in
  Task Manager, the switch shows off.
- On Windows the plugin first tries to register for all users and falls back to the current user when
  that is denied. LayoutFix run as administrator would therefore start for everyone; the README will
  say so.
- The entry holds the program's path. Moving the program or AppImage breaks it until the switch is
  turned off and on again.
- Development builds show the switch disabled, so they can't register a temporary program.

**Permissions:** the `settings` window may call the five commands above and nothing else. The content
policy stays `default-src 'self'`, so the page can't load anything from the internet.

**Privacy:** Test box text goes to the core in memory and back. It is never saved, logged, or included
in an error, and closing the window discards it.

## 9. Cross-platform behaviour

| | Windows 10/11 | Linux X11 | Linux Wayland |
|---|---|---|---|
| Settings window | WebView2 | WebKitGTK 4.1 | app doesn't start yet, as today (Phase 4) |
| Light / dark | follows Windows | follows the desktop's GTK theme; to be checked per desktop | — |
| Opening it | tray, or start the app again | same; some desktops hide the tray icon | — |
| Shortcut taken by another app | registration error shown | same | — |
| Persian layout: Standard / Legacy | uses the installed layout, else the bundled table | uses the bundled table, because the ids are Windows ones | — |
| App names | `code.exe` | program name or window class | — |

The saved file has the same format everywhere. App names differ per system, so copying the file to
another system keeps everything except useful app lists.

## 10. Testing

Tests are written before the code they check.

- **Rust:** bad, missing and damaged settings; limits; shortcut rules and falling back to the old
  shortcut; exclusions; `en.json` and `fa.json` having the same keys; ignored words, including as the
  whole selection.
- **TypeScript:** type check, plus Node's built-in test runner for turning key presses into shortcuts.
  No extra test packages.
- **Real app on Windows:** change every setting, restart, and check it is still there. Check that
  shortcuts work after recording, cancelling and closing the window mid-recording. Start at login
  changes the user's own system, so I'll ask before testing it there.
- **Real app on X11:** the same in the existing Docker image, including start at login.
- **Look:** screenshots of all five pages in light and dark, English and Persian, on both systems.
- **Unchanged behaviour:** all existing core, Windows and X11 tests still pass.
- **Memory:** measured with the window closed, open, and closed again.

Not covered: real GNOME and KDE desktops, and Windows 10.

## 11. Results (2026-12-31)

- **Windows 11, real app:** 28 checks passed with real key presses: recording, refused shortcuts, a
  shortcut taken by another program, closing the window while recording, exclusions, ignored words,
  added terminals, typing instead of pasting, a restart, and a damaged file.
- **X11 (Docker, WebKitGTK):** the same for recording, start at login and the damaged file. The 11
  backend tests and the Phase 3 tray app checks still pass.
- **Memory on Windows:** about 324 MB for the web view while the window is open, none after closing.
  The app itself uses about 53 MB (development build).

### After the first review (2026-12-31)

- **Linux with only a Persian layout:** letter shortcuts couldn't be registered, and a fix couldn't
  copy or paste either, so not even `Space` was usable. Both are fixed (ADR 0005 §4). The whole app
  passes the same 15 checks in Chromium with only Persian as with English and Persian.
- **Messages:** "another app is using it" now only appears when the system says so. Otherwise the
  message is `error.shortcutFailed` or `notice.shortcutFailed` ("can't use this key on this
  computer").
- **Start at login on Windows** (release build, 14 checks): one entry for the current user, quoted
  path, starts in the tray without a window, and follows Task Manager's switch. The startup lists
  were identical before and after the test.
- **Persian text** was reviewed and reworded by the project owner. `notice.nothing` leaves out the
  Force flip hint that the English message has.
- **Run again on the final code:** the 28 Windows checks (release build, app 48 MB), the Windows
  end-to-end test, the settings checks on X11, and the backend suite (now 16 tests).

Known limits:

- **Start at login on Windows** was tested up to running the startup entry's command, not with a real
  sign-out. Turning it off leaves a harmless 12-byte value under `StartupApproved\Run` (the
  autostart library doesn't remove it).
- Not tested: real GNOME and KDE desktops, Windows 10, screen readers.

## 12. Choices approved in review

1. Built-in terminals can't be removed, only added to.
2. Ignored words are part of the settings, though they come from ADR 0003 and not from spec §6.
3. English is the default language, even on a Persian system.
4. The Wayland shortcut helper moves to Phase 4.
5. Starting the app a second time opens Settings.
