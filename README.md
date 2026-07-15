# Auto Macro Clicker

Windows-first desktop macro recorder built with Tauri 2, Rust, React, TypeScript, Vite, and Bun.

## Project Links

- GitHub: https://github.com/Tien-Lam/auto-macro-clicker
- Workflow: [docs/WORKFLOW.md](docs/WORKFLOW.md)
- Branch protection: [docs/BRANCH_PROTECTION.md](docs/BRANCH_PROTECTION.md)
- Testing: [docs/TESTING.md](docs/TESTING.md)
- Accessibility: [docs/ACCESSIBILITY.md](docs/ACCESSIBILITY.md)
- Interface design: [docs/DESIGN.md](docs/DESIGN.md)
- Macro schema: [docs/macro-schema.md](docs/macro-schema.md)
- Windows distribution: [docs/WINDOWS_DISTRIBUTION.md](docs/WINDOWS_DISTRIBUTION.md)
- Windows installer acceptance: [docs/windows-installer-acceptance.md](docs/windows-installer-acceptance.md)
- V1 release notes: [docs/RELEASE_NOTES_V1.md](docs/RELEASE_NOTES_V1.md)
- Current release notes: [docs/RELEASE_NOTES_V1_1.md](docs/RELEASE_NOTES_V1_1.md)
- Security: [SECURITY.md](SECURITY.md)

## Commands

```powershell
bun install
bun run dev
bun run web:build
bun run test:unit
bun run test:integration
bun run test:a11y
bun run test:e2e
bun run build
cargo test --manifest-path src-tauri/Cargo.toml
```

`bun run build` produces the Windows release executable and configured NSIS installer under `src-tauri/target/release/`.

## Current capabilities

- Record keyboard and mouse input with Windows low-level hooks.
- Replay input through `SendInput`.
- Focus a selected target window before playback.
- Run manually, by global hotkey, or by gamepad button trigger.
- Gamepad triggers use a supported button on any connected controller; device-specific targeting is out of scope for V1.
- Configure repeat count, duration, initial delay, repeat delay, and timing mode.
- Stop recording or playback globally with `Ctrl+Alt+Esc`.
- Store macros locally as JSON under the app data directory.
- Edit every step type, insert manual or newly recorded steps, re-record a selected range, move contiguous ranges, bulk delete, and filter long timelines.
- Switch between persistent light, dark, and OLED themes.
- Keep one app instance per desktop user so local macro writes cannot race.
- Release held replay input and stop recording hooks during normal application shutdown.

## Windows limitations

- Target-window mode focuses the selected window, then replays input. The app does not inject input into unfocused/background windows.
- Saved window targets are bound to the selected executable path and process instance. Reopened or otherwise recycled windows must be refreshed and reselected before replay.
- Windows can block `SetForegroundWindow` when another app owns foreground focus, when the target is unavailable, or when the target runs at a different privilege level.
- Windows can block `SendInput` to elevated/admin or secure-desktop targets through UIPI. Run Auto Macro Clicker at the same privilege level as the target or use a normal foreground target.
- Registered macro hotkeys are capped at 256 so trigger refresh work cannot starve the emergency-stop message loop.
- If one macro hotkey is occupied, other valid hotkeys remain registered and the failed combo is reported in the UI.
- Persisted unavailable hotkeys do not block unrelated edits or recording; each failed binding can be corrected incrementally, while a new or changed unavailable combo is rejected before commit.
- Supported gamepad button names are trimmed and canonicalized before registration, so imported casing or surrounding whitespace cannot create a binding that validates but never fires.
- Elevated-window guarantees, image recognition, scripting, cloud sync, and virtual gamepad replay are not supported.
