# Testing Strategy

Testing is a required delivery gate. Use the lowest tier that gives useful signal while still running all required tiers before merge or release.

## Static Checks

Commands:

```powershell
bun run lint
bun run check:msrv
```

`bun run lint` type-checks TypeScript and runs Clippy across all Rust targets and features with warnings denied. The repository pins the normal Rust and Clippy toolchain to 1.97.0 in `rust-toolchain.toml`, so local and CI lint results cannot change when the upstream `stable` channel advances. `bun run check:msrv` separately compiles the locked Rust dependency graph and all targets/features with Rust 1.88.0, matching the crate's declared minimum supported Rust version.

## Unit Tests

Purpose: validate pure functions, serialization, scheduling rules, and UI helper behavior.

Commands:

```powershell
bun run test:unit
```

Expected scope:

- Rust model serialization, persistence helpers, active-time playback timing, repeat, shutdown completion, and cancellation scheduling.
- On Windows, recording hook conversion for keyboard and mouse events, including extended-key identity, suppression of injected playback output, and sequence-aware exclusion of the app's own controls.
- Partial global-hotkey registration behavior and per-macro health reporting.
- Incremental recovery from multiple persisted unavailable hotkeys, while rejecting new or changed unavailable bindings.
- Canonical gamepad button registration and dispatch identity.
- TypeScript formatting, validation, and UI helper functions.
- Runtime-state policy checks that prevent command-response snapshots from overwriting newer ordered events.

## Integration Tests

Purpose: validate data contracts and isolated module boundaries without taking over the active desktop.

Command:

```powershell
bun run test:integration
```

Current scope:

- Rust integration tests under `src-tauri/tests/`.
- Public data-contract smoke tests for macro profiles, playback configuration, extended keys, recording-session preview events, and hotkey registration health.
- Opt-in Windows native input harness under `src-tauri/tests/windows_native_input.rs`.

Native harness command:

```powershell
$env:AMC_NATIVE_INTEGRATION = '1'
cargo test --manifest-path src-tauri/Cargo.toml --features native-test-harness --test windows_native_input -- --ignored --test-threads=1
Remove-Item Env:\AMC_NATIVE_INTEGRATION
```

The native harness opens a disposable Win32 target window, focuses it, checks that it is still foreground before each normal input step, and injects keyboard/mouse input into it. Held-input release steps are allowed to send the release event for safety, but playback must stop if focus was lost before that release. Run it only on an interactive Windows desktop when you can tolerate brief focus changes. The tests are ignored by default and require the `native-test-harness` Cargo feature plus `AMC_NATIVE_INTEGRATION=1` so normal unit, integration, E2E, and CI runs do not take over user input.

Current native harness scope:

- Verifies replay by sending keyboard input to a known disposable target window and reading captured target-window key messages plus low-level injected key hook output.
- Verifies replay by sending mouse move, left-click, and wheel input to a known disposable target window and reading captured target-window mouse messages, low-level injected mouse hook output, and target-route checks at the injected points.
- Verifies cancellation by stopping a long-running macro before the next input step can be injected or delivered.
- Verifies a runtime stop becomes visible while an input guard is running and prevents that not-yet-dispatched step from reaching `SendInput`.
- Verifies cancellation cleanup releases a key or mouse button that was already held when cancellation happened, before the recorded post-wait release path can run.
- Verifies foreground-loss protection by stealing focus with another controlled window during a wait step and proving the next input step is refused before injection.

Native command policy helpers are covered in Rust: playback and macro/trigger mutation are rejected while recording, while recording stop/discard remain the recovery path. Browser-mock E2E tests exercise the same command-state contract.

## E2E Tests

Purpose: validate the user-facing workflow in a browser/Tauri-like shell without native desktop input side effects.

Command:

```powershell
bun run test:e2e
```

Current scope:

- Playwright tests under `tests/e2e/`.
- The WCAG 2.2 Level AA gate described in [Accessibility](ACCESSIBILITY.md). It runs automatically with the full E2E suite; use `bun run test:a11y` for a focused local pass.
- Browser mock IPC flows for initial load, macro creation, timeline wait-step editing, target selection, validated gamepad/hotkey binding, and strict import normalization.
- Regression coverage for pinned recording destinations and disabled mutation controls, backend/mock command rejection while recording, capture-session-scoped preview events, persisted-hotkey recovery, canonical any-controller gamepad bindings, complete-draft trigger saves, startup hotkey-health snapshots, stale playback command responses, stale startup snapshots, old-run timer events, generation-token rejection of pre-stop native commands and trigger events, emergency-stop races against recording finalization, and retryable captured recordings after persistence failure.

## Runtime State Safety

The automated suite preserves a small set of non-negotiable runtime contracts:

- Emergency stop wins over stale commands and trigger events, and no new macro starts while stop processing is pending.
- Recording is tied to one macro and one capture session; stale preview events are ignored and failed saves remain retryable.
- Macro persistence remains authoritative when a trigger is unavailable; binding failures stay visible, and ambiguous runtime or restoration failures disable dispatch.
- Playback cancellation and application shutdown release synthetic held inputs before work is considered complete.
- Targeted input revalidates cancellation, target identity, foreground state, and pointer routing immediately before dispatch.

Keep these contracts in tests rather than duplicating implementation details in this document. Browser E2E validates renderer policy with mocked IPC; Rust tests validate backend policy and scheduling; the opt-in native harness validates real Windows hooks and `SendInput` behavior.

## Native Input Acceptance

Purpose: validate Windows recording/replay behavior that cannot be safely or reliably exercised in unattended CI.

Canonical checklist: [Native Input Acceptance](native-input-acceptance.md)

Run this checklist when a change or release scope requires live-desktop evidence. Use the reusable checklist as the procedure and record the result with the review or release evidence. If gamepad hardware is unavailable during a required pass, record that item as skipped with the reason.

## Adversarial Review

Purpose: challenge implementation approach, assumptions, and failure modes from a clean context.

Canonical runbook: [Adversarial Review](reviews/adversarial-review.md)

Run this before merging broad architectural changes, native input changes, security-sensitive changes, or release candidates.

## Windows Installer Smoke Test

Purpose: confirm the generated current-user NSIS package installs, launches, initializes local data, and uninstalls on an isolated Windows runner.

The unsigned smoke runs for version tags and manual workflow dispatches, not for every product pull request. Packaging changes and release candidates should use the hosted workflow and record the reusable [Windows Installer Acceptance](windows-installer-acceptance.md) checklist. Signing is verified separately with `signtool`. Do not run the mutating installer script unattended on a normal workstation profile.

Canonical command and release requirements: [Windows Distribution](WINDOWS_DISTRIBUTION.md#release-checklist)
