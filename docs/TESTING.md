# Testing Strategy

Testing is a required delivery gate. Use the lowest tier that gives useful signal while still running all required tiers before merge or release.

## Unit Tests

Purpose: validate pure functions, serialization, scheduling rules, and UI helper behavior.

Commands:

```powershell
bun run test:unit
```

Expected scope:

- Rust model serialization, persistence helpers, playback timing, repeat and cancellation scheduling.
- TypeScript formatting, validation, and UI helper functions.

## Integration Tests

Purpose: validate data contracts and isolated module boundaries without taking over the active desktop.

Command:

```powershell
bun run test:integration
```

Current scope:

- Rust integration tests under `src-tauri/tests/`.
- Public data-contract smoke tests for macro profiles and playback configuration.

Planned expansion:

- Backend command/data contract tests where native input can be isolated.
- Mocked frontend IPC integration tests when UI behavior depends on Tauri command payloads.

## E2E Tests

Purpose: validate the user-facing workflow in a browser/Tauri-like shell without native desktop input side effects.

Command:

```powershell
bun run test:e2e
```

Current scope:

- Playwright tests under `tests/e2e/`.
- Browser mock IPC flows for initial load, macro creation, timeline wait-step editing, target selection, and hotkey binding.

Planned expansion:

- Broader CRUD coverage, import/export, gamepad trigger settings, playback validation states, and error handling.

## Native Input Acceptance

Purpose: validate Windows recording/replay behavior that cannot be safely or reliably exercised in unattended CI.

Canonical checklist: [Native Input Acceptance](native-input-acceptance.md)

Run this checklist before marking native input changes Done. Do not use a one-off Linear issue as the source of truth for this gate; issues should link to the checklist when they require it. If gamepad hardware is unavailable, record that item as skipped with the reason and cover it before release work that depends on gamepad triggers.

## Adversarial Review

Purpose: challenge implementation approach, assumptions, and failure modes from a clean context.

Canonical runbook: [Adversarial Review](reviews/adversarial-review.md)

Run this before merging broad architectural changes, native input changes, security-sensitive changes, or release candidates.
