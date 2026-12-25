# Auto Macro Clicker

Desktop macro recorder built with Tauri 2, Rust, React, TypeScript, Vite, and Bun.
Windows is the only supported release platform. macOS implementation and
distribution automation are staged for validation but are not supported or
published.

## Development

```powershell
bun install --frozen-lockfile
bun run dev
bun run lint
bun run test
bun run build
```

Building on Windows also needs [CMake](https://cmake.org/download/) 3.22 or newer on
`PATH`, besides the Visual Studio 2022 C++ build tools. Without it the build stops with
"is `cmake` not installed?". CMake compiles the bundled text reader; the first build
downloads its sources and takes several minutes longer. A long repository path can
also stop it: see [Windows Distribution](docs/WINDOWS_DISTRIBUTION.md#build-outputs).

`bun run build` produces the Windows release executable and configured NSIS installer under `src-tauri/target/release/`.

The macOS app/DMG fixture and private candidate procedures are documented in
[macOS Distribution](docs/MACOS_DISTRIBUTION.md). They keep publishing and
support claims disabled until the live Final Phase gates pass.

See [Testing](docs/TESTING.md) for focused checks and the interactive native-input harness.

## Capabilities

- Record keyboard and mouse input with Windows low-level hooks.
- Replay input through `SendInput`.
- Focus a selected target window before playback.
- Run manually, by global hotkey, or by a supported button on any connected gamepad. A hotkey or button can start the macro, start and stop it, or run it while held.
- Start a macro every day at a set time or at a regular interval while the app is open.
- Configure explicit runs, an optional stop-after limit, start/between-run delays, and recorded or fixed action timing.
- Click one place at an interval without a recording: any mouse button, single or double click, at the current pointer position or a fixed point, for a number of clicks or until stopped.
- Add optional random waits and click distances to any macro as variation.
- Stop recording or playback globally with `Ctrl+Alt+Esc`.
- Store macros locally as JSON under the app data directory.
- Read and edit a macro as steps from top to bottom: add, change, drag, turn off or delete steps, change several at once, record more steps at a place or in place of others, and find a step in a long macro.
- Save every change at once, with undo and redo, the last 20 earlier versions of a macro's steps from before a recording replaced them, and deleted macros and thrown-away recordings kept for 30 days.
- See which macro runs, the step it is on and the values it read, and pause or stop it, from every screen. A run in a chosen window waits while you look at the app and goes on when you return to that window (Windows).
- Pick a step's position or a visual condition's area, point and colors from the screen, with a magnifier and keyboard control, instead of typing coordinates (Windows).
- Add single steps that type text in any language, click once or twice, or press a key with modifiers.
- Duplicate steps, copy them to another macro, and change the timing of many steps with a preview.
- Duplicate macros with their saved visual conditions and a manual (unbound) trigger.
- See what stops a macro from starting and how long it takes, before anything is clicked.
- Walk through a macro without clicking: choose what each check finds and see what the macro would do.
- Organize the local library with tags, favorites, multi-word search, and sorting.
- Bring back changes that were not saved when the app was shut down in the middle.
- Continue, skip, branch or stop at random, with a chance you set, as a condition on a step.
- Check for a color at a point or anywhere in an area, or how full a health or progress bar is, as a condition on a step.
- Read words or a number from the screen, on this PC and in English, as a condition on a step (Windows only).
- Wait until a condition matches, or no longer matches, with a time limit and its own time-out outcome.
- Click, move or scroll where a condition found its match, with an optional offset.
- Repeat a range of steps a set number of times, or until a condition leaves the loop. Loops can be inside each other.
- Keep numbers and text in variables: set them, count with them, store what a color, bar, words or number condition read, and compare them in a condition.
- Transfer macro profiles and their saved visual conditions together in a complete bundle, with an import preview and new-copy identities.
- Switch between persistent light, dark, and OLED themes.
- Keep one app instance per desktop user so local macro writes cannot race.
- Release held replay input and stop recording hooks during normal application shutdown.

### Editing tools

Every change is saved a moment after it is made. A change that cannot be saved, such
as a loop without an end, stays on screen with the reason, and the last good version
stays on disk. Undo/redo uses `Ctrl/Cmd+Z` and `Ctrl/Cmd+Shift+Z` outside text fields.
Each macro keeps its own last 100 changes until the app closes. Undo restores the
name, window, start keys, run settings, steps and checks. It does not restore notes,
tags or favorites. It leaves the start keys off when another macro uses them by then.

Copied steps stay inside the app and do not include their checks. Pasted steps get
fresh identifiers. Duplicating a whole macro keeps its checks. Review the window and
the places before running a duplicate.

A **Type text** step types its characters whatever the keyboard layout is, with an
wait after each one: 50 ms unless you set another. Shorter waits are faster, but
some apps, such as Notepad, then lose or repeat characters. A new line presses Enter and a tab presses Tab. The
text is stored and exported as readable text, so do not use it for passwords.
Some games and remote desktops ignore typed characters; use key steps there. A
**Key press** step cannot be set to `Ctrl+Alt+Esc`, which stays reserved. The
selected window is checked again before every character, key and click.

Bulk timing previews can scale, cap, or set selected delays and wait durations,
including disabled steps. Wait actions use their duration only; recorded input
delays do not affect fixed-timing playback. Diagnostics are advisory, not proof
of native access, target readiness, input delivery, or safe playback.

Walking through a macro shows what it would do with the steps and checks on screen.
You choose what each check finds: a match, no match, or that time runs out. Nothing is captured,
focused, clicked, typed or saved. Runs and events are bounded; a cut-off walk is not a
finished one. It does not prove that a place is right, that the window accepts input,
or that held input is released. Macros that cannot be used on this computer stay inactive.

Tags and favorites stay in this device's renderer storage. Ordinary macro JSON
exports do not include them; complete bundles can optionally include organization.
Invalid or newer organization data is preserved; the UI warns
when organization changes are session-only. The editor for Mac macros keeps
recordings and edits in a draft until you choose Save; foreign-platform profiles
remain read-only.

If the app is shut down before a change is saved, Home offers to bring the change back
or throw it away. Nothing happens until you choose. Bringing it back puts it in the
macro and saves it like any other change. It never starts a recording or a run, and a
recovered window must be chosen again. If the macro has changed or is gone, the
change can only be exported.

Complete bundles include saved profiles and visual references, not unsaved
drafts. Review the import preview and select the entries to import as new copies;
existing macros are never replaced. Imported triggers are manual, schema-v2
profiles remain inactive, and selected-window targets must be reselected before
native use. Bundle files may contain recorded input, target metadata, and captured
pixels; share them only with people you trust. Existing macro JSON and separate
condition exports remain available.

## Windows boundaries

- Target-window mode brings the selected destination forward at playback start, even when the configurator is unfocused, and attempts to restore it if minimized. Windows may refuse activation; no macro action is dispatched if foreground focus cannot be verified. This is not background input.
- Target identity and foreground ownership are checked before ordinary input. Losing focus stops further actions rather than automatically refocusing; cancellation and shutdown still release synthetic held keys and buttons. Uncover the intended destination, review pointer coordinates, and start a new run after a refusal.
- Global target is a separate Windows policy: keyboard input follows the foreground window, while pointer actions use recorded screen coordinates without selected-window protection. It is never an automatic fallback when a selected target fails validation or activation.
- Saved window targets are bound to the selected executable path and process instance. Reopened or otherwise recycled windows must be refreshed and reselected before replay.
- Windows can block `SetForegroundWindow` when another app owns foreground focus, when the target is unavailable, or when the target runs at a different privilege level.
- Windows can block `SendInput` to elevated/admin or secure-desktop targets through UIPI. Run Auto Macro Clicker at the same privilege level as the target or use a normal foreground target.
- Registered macro hotkeys are capped at 256 so trigger refresh work cannot starve the emergency-stop message loop.
- If one macro hotkey is occupied, other valid hotkeys remain registered and the failed combo is reported in the UI.
- Persisted unavailable hotkeys do not block unrelated edits or recording; each failed binding can be corrected incrementally, while a new or changed unavailable combo is rejected before commit.
- A macro that sends its own hotkey does not start itself again, and keys that a macro sends never work as a start and stop or hold hotkey. A macro can start another one by pressing that macro's plain start hotkey as its last input; the other macro starts once the first has finished, unless the first was stopped or failed. If you press a hotkey within half a second of a macro sending the same key, the press can be ignored. A held run ends early if the macro sends the key you hold.
- A hotkey counts once for each press. Release its key before it can start a macro again, also after a run or an emergency stop. A start and stop hotkey also works while its macro holds Ctrl, Alt, Shift or Win; if you keep its key down after such a stop, wait about a second before you use it again.
- A scheduled start that finds the app busy, or that is late because the computer slept, is skipped and shown, not queued. After an emergency stop nothing scheduled runs until you allow it again, also after a restart. A schedule in an imported macro file is not turned on.
- Supported gamepad button names are trimmed and canonicalized before registration, so imported casing or surrounding whitespace cannot create a binding that validates but never fires.
- Visual conditions look for a captured picture at its original size and rotation, on visible pixels only. Scaled or rotated pictures are not supported. Using the place of a match is Windows only.
- Elevated-window guarantees, scripting, cloud sync, and virtual gamepad replay are not supported.

## Documentation

- [Testing and acceptance](docs/TESTING.md)
- [Macro JSON compatibility](docs/macro-schema.md)
- [Windows packaging and release](docs/WINDOWS_DISTRIBUTION.md)
- [Staged macOS packaging and release validation](docs/MACOS_DISTRIBUTION.md)
- [Security policy](SECURITY.md)

## Work tracking

[GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) · [GitHub Projects](https://github.com/users/Tien-Lam/projects/4) · [Contribution workflow](docs/GITHUB_WORKFLOW.md) · [Migrated specifications and history](docs/linear-migration/README.md)

## Documentation and workflow

Documentation stays in README.md and repository Markdown files, reviewed through GitHub Pull Requests. The [GitHub workflow](docs/GITHUB_WORKFLOW.md) names the products used for tracking, review, checks and releases; the existing [GitHub Wiki](https://github.com/Tien-Lam/auto-macro-clicker/wiki) links to canonical docs.
