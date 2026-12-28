# Testing Strategy

Use the smallest tier that exercises a change while iterating, then run every affected tier before handoff. `bun run test` runs unit, integration, and browser E2E tests; static checks remain separate.

## Automated tiers

| Command | Purpose |
| --- | --- |
| `bun run lint` | GitHub Actions pin policy, TypeScript, PowerShell, and pinned Rust Clippy checks |
| `bun run check:msrv` | Locked Rust graph on the declared Rust 1.88 minimum |
| `bun run web:build` | Type-check and create the renderer production bundle |
| `bun run test:unit` | Pure TypeScript/Rust logic, serialization, scheduling, and policy |
| `bun run test:integration` | Rust public contracts and isolated module boundaries |
| `bun run test:e2e` | User workflows against mocked Tauri IPC, including accessibility |
| `bun run test:a11y` | Focused Playwright/axe accessibility coverage |

The repository Actions policy allows only the external action repositories used
by the checked-in workflows and requires those actions to use full-length
commit SHAs before GitHub executes them. No external reusable workflows are on
that allowlist. `bun run lint:actions` additionally rejects mutable reusable
workflow references, mirrors the action-pin policy for earlier local feedback,
and follows every referenced repository-local workflow or action definition.

Browser E2E does not exercise Tauri, Windows hooks, `SendInput`, real hotkey registration, or physical gamepads. Keep renderer policy in browser tests, backend contracts and scheduling in Rust tests, and live operating-system behavior in the native tiers below.

Session recovery tests exercise device-local storage bounds, unsupported-data
preservation, explicit restore/discard, source conflicts and reloads, and check that
bringing a change back starts nothing. Bundle tests exercise strict import validation, selection previews,
fresh identity/condition-branch remapping, and macro/companion transaction failure
and startup recovery. Renderer mocks verify the UI workflow, not filesystem
durability; native persistence guarantees belong in Rust fault tests. Neither
feature's automated tests authorize native input or satisfy live acceptance rows.

Macro preview unit tests compare scheduled ordering, explicit visual hypotheses,
forward branches, duration caps, and held-input bookkeeping with native policy.
Browser tests verify that a walk through a macro sends no input, follows the choices
for each check, and passes keyboard and axe checks in all themes at minimum size. An opt-in renderer mock command audit
checks that preview actions issue no IPC; it is not native delivery evidence.

The existing Windows quality job tests the PE subsystem reader with inert header
fixtures, then builds only the app's main target with debug assertions disabled
while reusing its cached debug dependencies. Reading the resulting executable
must establish GUI subsystem 2 without launching it. This verifies the non-debug
linker policy; it is not a release installer or a live no-console observation.
Installer smoke applies the same gate to the installed release executable before
launch. Debug builds keep their diagnostic console.

Required CI runs only the jobs a change needs. `scripts/ci-plan.ts` maps changed
paths to jobs, and a path it does not name runs everything, so add a rule there
when a new kind of file needs fewer checks. The macOS job costs the most,
so it runs only after a merge to `main`, once the other jobs pass. A pull request
can therefore pass `Required CI` and still break macOS. A push to `main` skips the
other jobs when its pull request already passed with exactly the same files,
unless the dependency caches need a refresh. To run every job on a branch, for
example before merging a risky macOS change, start the CI workflow by hand:
`gh workflow run ci.yml --ref <branch>`.

Required CI keeps PowerShell parsing in the Linux frontend job. Its blocking
macOS job uses the declared mise-managed Bun and Rust versions to audit
dependencies; run native-host Clippy and Rust tests; and build the renderer into
unsigned release `.app` and DMG fixtures for Apple Silicon. The bounded app-bundle smoke validates metadata and executable layout, rejects a
provisioning profile or certificate-backed signature, launches the bundled
executable, requires the React app to mount and complete IPC hydration in
the main production WKWebView, writes an automated readiness receipt, and
requires bounded termination. It does not use
AppleScript, request TCC permissions, post native events, or establish live
native-input support.

The distribution fixture gate additionally verifies macOS 14.0 metadata, ICNS
contents, Apple Silicon-only architecture, nested-code inventory, system-only
Mach-O links, mounted DMG contents, the Applications symlink, an ad-hoc
hardened-runtime signature with empty app entitlements, and an exact SHA-256
manifest. It runs the locked Bun advisory audit and a pinned mise-managed
`cargo-audit`, then validates every Rust warning against the target-resolved
maintenance policy. A vulnerability blocks too, unless the policy reviews it for
that exact version and its package is not in the macOS app. Its generated receipts keep Developer ID, notarization,
Gatekeeper, clean-install, live privacy, and release eligibility false. See
[macOS Distribution](MACOS_DISTRIBUTION.md) for evidence classes and the dormant
credentialed pipeline.

The macOS Rust tier also exercises nonprompting public TCC preflight, permission
loss routing, Privacy & Security remediation mapping, the public Secure Input
capability shape, owned polling-worker teardown, conservative Quartz session
classification, the state-machine response to workspace lifecycle events, and
pure window-discovery filtering/opaque-identity policy. Renderer E2E verifies
that macOS discovery exposes only opaque IDs and labels, exact selection returns
a typed outcome, stale or unsafe outcomes require explicit reselection, and no
failure falls back to Global input. Native schema-v2 playback remains disabled
in ordinary builds.
These are noninteractive contract tests: they never call a permission-request
API or open System Settings, and they do not synthesize a real permission
change, login transition, screen lock, Fast User Switch, sleep/wake cycle, or
Secure Input activation. Those live observations remain native acceptance
evidence.

The Phase 3 target-safety matrix is stored as machine-readable test data at
`src-tauri/tests/fixtures/macos-target-safety-matrix.json`. Required CI parses
and validates that contract with the `native-test-harness` feature, but the job
is explicitly build-only: it does not sign a helper, open a GUI target, request
permission, move the pointer, or post input. Entries marked `pendingLive` remain
unverified until their separate live evidence is attached; their presence in
the matrix is not a passing result.

The cross-tier macOS QA definition is stored at
`tests/fixtures/macos-platform-qa-cases.json`. `bun run test:platform:macos`
validates every referenced deterministic source and generates
`test-results/macos-platform-qa/matrix.json` with source digests. Automated and
simulated coverage is separate from manual/live rows. Manual rows stay
`unverified`, platform support claims stay disabled, and later live validation
attaches separate receipts rather than rewriting these generated results.

The Phase 4 emergency/recording matrix is stored at
`src-tauri/tests/fixtures/macos-emergency-recording-matrix.json`. Required CI
runs its autonomous contracts and provenance check, while the event-tap
observer remains ignored and assigned to [#223](https://github.com/Tien-Lam/auto-macro-clicker/issues/223) (TIE-264). A later live run must use the
exact clean-commit test executable signed by a certificate-backed identity and
pin `AMC_MACOS_SIGNING_IDENTIFIER`, `AMC_MACOS_TEAM_IDENTIFIER`, and
`AMC_MACOS_DESIGNATED_REQUIREMENT_SHA256` to the reviewed candidate. Its
sanitized receipt records the commit, every compiled safety-source digest, the
matrix digest, signing identity and requirement, and the exact runner-executable
digest. Building or passing the nonignored contract tests does not establish
physical capture, shortcut timing, TCC transitions, or cleanup on a live desktop.
The autonomous rows do verify that capture discontinuities cross a bounded
callback channel into shared safety-stop handling. After confirmed teardown, the
resulting draft remains session-addressable until an explicit commit or discard;
a teardown failure stays owned for cleanup and is never reported as retained.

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

Text recognition tests in `src-tauri/src/text_recognition.rs` read text that Windows
itself draws, so they run only on Windows. After changing the engine, its model or
the picture cleanup, also run the ignored accuracy test in that file, which allows
at most 1 wrong number in 200 accepted ones. The engine runs in a second copy of
the program, started with `--amc-text-reader`, so that a read can be stopped at
once; tests start the test program instead. The first Windows build downloads the
pinned Tesseract and Leptonica sources and the English model, checks their
hashes, and compiles them with CMake and the Visual Studio C++ tools. A
cross-check from Linux with the `x86_64-pc-windows-gnu` target needs
`CXXFLAGS=-D_USE_MATH_DEFINES` and, because MinGW file names are lower case, a
`libWs2_32.a` link to its `libws2_32.a`.

`schema-v1-combined-steps.json` is shared by the Rust store test and the
TypeScript step tests, which must accept and refuse the same typing, click and
key press steps.

## Interactive Windows harness

The normal Windows unit tests briefly open the real screen picker, which covers
every display and takes focus. They post messages to that window only and send no
input; leave the desktop alone while they run. Windows can refuse them the
foreground when a background program starts them. They then print `SKIPPED` and
pass; in CI, where the `CI` variable is set, they fail instead.

The ignored harness in `src-tauri/tests/windows_native_input.rs` creates disposable Win32 windows and sends real keyboard/mouse input. Run it only in an interactive Windows session where brief focus and pointer changes are acceptable.

Native harness command:

```powershell
$env:AMC_NATIVE_INTEGRATION = '1'
cargo test --manifest-path src-tauri/Cargo.toml --features native-test-harness --test windows_native_input -- --ignored --test-threads=1
Remove-Item Env:\AMC_NATIVE_INTEGRATION
```

The harness covers replay routing, typed text, clicks and key presses, cancellation, held-input cleanup, and foreground-loss protection. It supplements normal Rust integration tests; it is never enabled by `bun run test` or hosted CI.

Do not treat those ignored tests as evidence that recording hooks, global
emergency registration, or end-user stop timing passed on a particular machine.
Shared Rust tests cover emergency epochs, stale trigger rejection, cancellation,
and shutdown ordering without dispatching native input; live recording and
emergency-hotkey behavior still require the manual checklist below.

## Interactive macOS target-safety harness

The ignored macOS runner executes exactly one named matrix case through the
isolated signed helper under `tools/macos-phase0/`. It never links that helper's
posting code into the production app. Run it only in a disposable, unlocked GUI
session after reviewing the selected matrix entry and its operator-interaction
flag. Every invocation is serialized and writes the helper's JSONL/plist
observations plus a machine-readable `matrix-receipt.json` under
`test-results/macos-target-safety/`. The receipt lists each adjacent evidence
artifact by relative path and SHA-256 digest. It also records and verifies the
compiled runner's Git commit, requires a clean source tree before and after the
case, hashes the committed matrix and runner executable, and captures the exact
macOS product/build version, process architecture, and Apple Silicon capability.
The adjacent `matrix-receipt.sha256` detects receipt changes but is not an
independent trust anchor: copy that digest into the pull request or GitHub issue
evidence comment when attaching the receipt. Do not accept a receipt whose
externally recorded digest, embedded artifact set, commit, or matrix hash fails
verification.

For a non-posting signed case:

```sh
AMC_NATIVE_INTEGRATION=1 \
AMC_MACOS_ACCEPTANCE_CASE=protected-system-surface \
mise exec rust@1.88.0 -- cargo test --manifest-path src-tauri/Cargo.toml \
  --features native-test-harness --test macos_native_input \
  signed_gui_target_safety_case -- --ignored --exact --test-threads=1
```

Cases whose matrix entry has `postsInput: true` require the separate
`AMC_MACOS_PHASE0_POST=1` opt-in. Cases with `operatorInteraction: true` may wait
for a permission, display, or lifecycle change and must not be run unattended.
When `requiredVariants` is non-empty, set `AMC_MACOS_ACCEPTANCE_VARIANT` to one
listed value and record each variant as a separate run.
The runner refuses all live execution when `CI` is set and refuses commands not
in its fixed allowlist. A successful receipt proves only that one named harness
command and evidence check ran on the recorded host; it does not complete other
required variants or establish minimum/current OS or CPU claims.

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
- macOS packaging uses the autonomous unsigned/ad-hoc gate and the procedures in [macOS Distribution](MACOS_DISTRIBUTION.md). The credentialed Apple Silicon candidate workflow, clean-user install, TCC/Gatekeeper observations, current-host native-input validation, and human approval remain Final Phase work.
- Accessibility automation and its manual-review boundary are documented in [Accessibility](ACCESSIBILITY.md).

Do not run `scripts/windows-installer-smoke.ps1` unattended on a normal workstation profile; it installs and uninstalls application state. Full packaging requirements are in [Windows Distribution](WINDOWS_DISTRIBUTION.md#release-checklist).
