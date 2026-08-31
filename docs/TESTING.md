# Testing Strategy

Use the smallest tier that exercises a change while iterating, then run every affected tier before handoff. `bun run test` runs unit, integration, and browser E2E tests; static checks remain separate.

## Automated tiers

| Command | Purpose |
| --- | --- |
| `bun run lint` | TypeScript, PowerShell, and pinned Rust Clippy checks |
| `bun run check:msrv` | Locked Rust graph on the declared Rust 1.88 minimum |
| `bun run web:build` | Type-check and create the renderer production bundle |
| `bun run test:unit` | Pure TypeScript/Rust logic, serialization, scheduling, and policy |
| `bun run test:integration` | Rust public contracts and isolated module boundaries |
| `bun run test:e2e` | User workflows against mocked Tauri IPC, including accessibility |
| `bun run test:a11y` | Focused Playwright/axe accessibility coverage |

Browser E2E does not exercise Tauri, Windows hooks, `SendInput`, real hotkey registration, or physical gamepads. Keep renderer policy in browser tests, backend contracts and scheduling in Rust tests, and live operating-system behavior in the native tiers below.

Required CI keeps PowerShell parsing in the Windows frontend job. Its blocking
macOS job uses the declared mise-managed Bun and Rust versions to type-check,
unit-test, and build the renderer; compile both Apple architecture targets; run
native-host Clippy and Rust tests; and build an unsigned release `.app`. The
bounded app-bundle smoke validates metadata and executable layout, rejects a
provisioning profile or certificate-backed signature, launches the bundled
executable briefly, and requires bounded termination. It does not use
AppleScript, request TCC permissions, post native events, or establish live
native-input support.

The macOS Rust tier also exercises nonprompting public TCC preflight, permission
loss routing, Privacy & Security remediation mapping, the public Secure Input
capability shape, owned polling-worker teardown, conservative Quartz session
classification, the state-machine response to workspace lifecycle events, and
pure window-discovery filtering/opaque-identity policy. Renderer E2E verifies
that macOS discovery exposes only opaque IDs and labels and does not make those
targets selectable before exact native selection is implemented.
These are noninteractive contract tests: they never call a permission-request
API or open System Settings, and they do not synthesize a real permission
change, login transition, screen lock, Fast User Switch, sleep/wake cycle, or
Secure Input activation. Those live observations remain native acceptance
evidence.

Compatibility fixtures in `src-tauri/tests/fixtures/` are durable schema test data. The automated storage matrix loads the Windows v1 boundary fixture only on Windows, preserves it unchanged on macOS, round-trips complete Windows and macOS v2 profiles as inactive raw data on owning and foreign hosts, rejects unknown imported behavior without mutation, and retains unsupported siblings through later writes. Required CI runs the Rust suite on both Windows and macOS so real host detection and platform-specific storage code stay covered; the TypeScript validator consumes the same complete v2 fixtures. Keep these fixtures synchronized with the canonical contracts in `docs/macro-schema.md`; they are not native-input scripts and must never be dispatched.

`ipc-v1-windows-status-contract.json` and the Windows v1 boundary fixture form
the shared Rust/TypeScript field/value and omission-shape lock for v1 command
results and emitted status/event payloads. The status fixture covers every
public status/event wrapper, target/trigger/timing variant, and enum spelling;
it also proves that adding the opaque macOS discovery response does not alter
the existing Windows target shape.
the boundary fixture covers native numeric extremes and every v1 input-step
variant. JSON whitespace and object-key ordering are intentionally not API
contracts. The boundary
fixture also runs through the renderer import normalizer:
native target, trigger, timing, coordinate, and key payloads remain unchanged,
while the documented fresh profile/step IDs and import timestamps are asserted
separately. The unit tier additionally verifies the checked-in PNG/ICO headers,
dimensions, and NSIS bundle references. An actual installer build and lifecycle
remain the responsibility of the disposable hosted installer smoke workflow.

## Interactive Windows harness

The ignored harness in `src-tauri/tests/windows_native_input.rs` creates disposable Win32 windows and sends real keyboard/mouse input. Run it only in an interactive Windows session where brief focus and pointer changes are acceptable.

Native harness command:

```powershell
$env:AMC_NATIVE_INTEGRATION = '1'
cargo test --manifest-path src-tauri/Cargo.toml --features native-test-harness --test windows_native_input -- --ignored --test-threads=1
Remove-Item Env:\AMC_NATIVE_INTEGRATION
```

The harness covers replay routing, cancellation, held-input cleanup, and foreground-loss protection. It supplements normal Rust integration tests; it is never enabled by `bun run test` or hosted CI.

Do not treat those ignored tests as evidence that recording hooks, global
emergency registration, or end-user stop timing passed on a particular machine.
Shared Rust tests cover emergency epochs, stale trigger rejection, cancellation,
and shutdown ordering without dispatching native input; live recording and
emergency-hotkey behavior still require the manual checklist below.

## Required safety contracts

The automated suite preserves a small set of non-negotiable runtime contracts:

- Emergency stop wins over stale commands and trigger events, and no new macro starts while stop processing is pending.
- Recording is tied to one macro and one capture session; stale preview events are ignored and failed saves remain retryable.
- Macro persistence remains authoritative when a trigger is unavailable; binding failures stay visible, and ambiguous runtime or restoration failures disable dispatch.
- Playback cancellation and application shutdown release synthetic held inputs before work is considered complete.
- Targeted input revalidates cancellation, target identity, foreground state, and pointer routing immediately before dispatch.

Keep these contracts in tests rather than expanding this document with case-by-case implementation detail.

## Manual and release gates

- Use [Native Input Acceptance](native-input-acceptance.md) when recording, playback, targeting, triggers, cancellation, or shutdown behavior changes. Record the commit, environment, and per-item results with the review or release evidence.
- Use the read-only [Adversarial Review](reviews/adversarial-review.md) for broad architectural, native-input, persistence, security-sensitive, or release-candidate changes.
- Packaging changes and release candidates use the hosted `Windows Installer Smoke` workflow plus [Windows Installer Acceptance](windows-installer-acceptance.md). Signing is verified separately with `signtool`.
- Accessibility automation and its manual-review boundary are documented in [Accessibility](ACCESSIBILITY.md).

Do not run `scripts/windows-installer-smoke.ps1` unattended on a normal workstation profile; it installs and uninstalls application state. Full packaging requirements are in [Windows Distribution](WINDOWS_DISTRIBUTION.md#release-checklist).
