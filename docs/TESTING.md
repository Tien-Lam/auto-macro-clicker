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
- Public data-contract smoke tests for macro profiles, playback configuration, extended keys, and hotkey registration health.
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
- Browser mock IPC flows for initial load, macro creation, timeline wait-step editing, target selection, validated gamepad/hotkey binding, and strict import normalization.
- Regression coverage for pinned recording destinations and disabled mutation controls, complete-draft trigger saves, startup hotkey-health snapshots, stale playback command responses, stale startup snapshots, old-run timer events, generation-token rejection of pre-stop native commands and trigger events, emergency-stop races against recording finalization, and retryable captured recordings after persistence failure.

Planned expansion:

- Broader CRUD coverage, import/export, gamepad trigger settings, playback validation states, and error handling.

## Runtime State Races

Playback state is event-authoritative in the frontend. `play_macro`, `pause_macro`, and `stop_macro` command results are treated as completion snapshots and must not directly call `setPlayback`; the `playback:state` event listener owns that UI state. Startup snapshots from `playback_status` may hydrate playback state only if no playback event arrived while loading.

Recording state has a command-version guard so emergency stop events and newer recording commands cannot be overwritten by late `start_recording`, `finish_recording`, or `discard_recording` completions. Each native capture is pinned to the macro ID that started it, and the UI locks macro-changing controls through recording command completion. Native start/finalize/play commands also carry the latest emergency-stop generation to the backend; requests created before a stop cannot begin after that stop is processed. A failed finalization retains its captured steps as a retryable recording until save succeeds or the user discards it.

Active playback additionally watches the backend's immediate emergency signal epoch. This closes the interval between the Windows hotkey thread receiving `Ctrl+Alt+Esc` and the stop worker updating UI state. Recording finalization and emergency generation commit share an atomic gate so finalization either commits before the stop or remains retryable for the stop worker to discard.

Trigger events carry the emergency generation from when the native trigger was observed; the frontend must not relabel delayed events with its current generation. Gamepad polling samples that generation before dequeuing each native event and reuses it for every matching binding from the same press. Macro persistence, trigger refresh, binding reads, and playback profile reads share one transaction lock. Store changes commit before candidate triggers become visible; trigger-refresh failure restores the exact previous store snapshot and bindings. A refresh keeps successfully registered hotkeys active when another combo fails and stores per-macro health for startup queries, so pre-listener errors remain visible. Timed-out hotkey refreshes use a pending/processing handshake, so a command can be cancelled before mutation or awaited to completion after processing begins, but cannot fail and mutate later.

Normal application exit sets a shutdown gate, cancels playback, waits until the playback worker has completed held-input release, and stops recording hooks before process teardown. The single-instance plugin is registered first, before store setup, so a second process cannot load and later overwrite a stale macro snapshot.

The Windows hotkey loop processes queued Windows messages before at most one bounded refresh command. Targeted mouse button and wheel playback verifies the actual cursor position after the initial move, rechecks target safety, then encodes the final absolute move and button or wheel action in one `MOUSEINPUT` event. The action event therefore carries the recorded coordinates itself instead of depending on cursor state observed by a subsequent action-only event.

## Native Input Acceptance

Purpose: validate Windows recording/replay behavior that cannot be safely or reliably exercised in unattended CI.

Canonical checklist: [Native Input Acceptance](native-input-acceptance.md)

Run this checklist before marking native input changes Done. Do not use a one-off Linear issue as the source of truth for this gate; issues should link to the checklist when they require it. If gamepad hardware is unavailable, record that item as skipped with the reason and cover it before release work that depends on gamepad triggers.

## Adversarial Review

Purpose: challenge implementation approach, assumptions, and failure modes from a clean context.

Canonical runbook: [Adversarial Review](reviews/adversarial-review.md)

Run this before merging broad architectural changes, native input changes, security-sensitive changes, or release candidates.

## Windows Installer Smoke Test

Purpose: prove the generated current-user NSIS package installs, launches, initializes its local data directories, and uninstalls cleanly in an isolated Windows environment.

Canonical command and release requirements: [Windows Distribution](WINDOWS_DISTRIBUTION.md#release-checklist)

The smoke script requires an explicit disposable-profile assertion and refuses to run if it finds an existing app process, uninstall registration, shortcut, install directory, roaming data, or local runtime data. It records the Windows build, user SID/profile, source commit, installer checksum, signature state, each check result, and cleanup result as JSON. Do not run it unattended on a persistent machine or in a normal user profile. The dedicated `Windows Installer Smoke` workflow may run it unattended because every GitHub-hosted job starts in a disposable VM.
