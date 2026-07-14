# Auto Macro Clicker V1 Release Notes

## Scope

Auto Macro Clicker V1 is a Windows-first desktop macro recorder and clicker built with Tauri 2, Rust, React, TypeScript, Vite, and Bun.

V1 supports:

- Recording keyboard and mouse input with Windows low-level hooks.
- Replaying keyboard and mouse input through Windows `SendInput`.
- Focusing a selected target window before playback.
- Manual playback, global hotkey triggers, and gamepad button triggers.
- Repeat count, duration-limited playback, initial delay, repeat delay, and fixed or recorded timing modes.
- Local JSON macro storage with schema-version handling.
- Import/export and browser-mocked UI test coverage.
- Session-scoped recording previews and incremental recovery from unavailable persisted hotkeys.

## Windows Limitations

V1 intentionally does not claim to bypass Windows input restrictions.

- Background input injection into unfocused apps is out of scope.
- Elevated target windows may reject input from a non-elevated Auto Macro Clicker process.
- Anti-cheat, protected desktop, secure desktop, UAC prompts, and remote desktop edge cases are not supported targets.
- Virtual gamepad replay is out of scope; gamepads are trigger controls only.
- Gamepad triggers apply to any connected controller; device-specific targeting is out of scope for V1, and legacy non-null selectors remain inactive until replaced.
- The full live-desktop native-input checklist is deferred to TIE-11 in v1.1. V1 has opt-in Windows native-harness coverage but does not claim a completed manual desktop pass.
- Image recognition, scripting, cloud sync, and cross-device macro sync are out of scope.
- Clean Windows machines without WebView2 already installed need network access during installation because the V1 installer uses the WebView2 download bootstrapper.

## Release Gates

Before tagging V1:

- CI must pass: Bun, TypeScript, Rust.
- `bun run test` must pass locally.
- `bun run build` must produce the configured Windows NSIS installer.
- The exact generated NSIS installer intended for release must pass the GitHub Actions `Windows Installer Smoke` workflow, with its JSON evidence retained.
- The reusable `docs/windows-installer-acceptance.md` checklist must pass for the release candidate.
- Release evidence must distinguish the passing opt-in Windows native harness from the live-desktop checklist deferred to TIE-11 in v1.1.
- Adversarial review must be recorded for release-candidate or packaging/signing changes.
- The Windows installer and executable must be Authenticode-signed and verified before the final public-distribution smoke; the tested installer must be the one attached to the release.

## Installation

The V1 Windows installer is a current-user NSIS installer. It installs without requiring Administrator access, but it may require network access to install WebView2 on clean machines. Native input behavior still depends on the privilege level and focus state of the target application.
