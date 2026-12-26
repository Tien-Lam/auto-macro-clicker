# macOS Compatibility Plan

Status: staged implementation approved 2026-07-20; macOS is not yet supported.

The opt-in [local development build](MACOS_DISTRIBUTION.md#local-native-development-build)
records and plays in a chosen window on Apple silicon. What that build can do is
in the [user guide](USER_GUIDE.md#on-a-mac). Live validation is tracked in
[#219](https://github.com/Tien-Lam/auto-macro-clicker/issues/219), and signing in
[#224](https://github.com/Tien-Lam/auto-macro-clicker/issues/224).

This document plans a safety-preserving macOS port of Auto Macro Clicker. It is
not a claim that macOS is supported today. Windows remains the only supported
native-input platform until every release gate in this plan passes.

## Executive Decision

Build macOS support as a new native backend behind the existing Rust lifecycle,
playback scheduler, storage, and Tauri IPC boundaries. Do not translate Win32
identifiers or key codes in place.

The first supported distribution should be a Developer ID signed, hardened,
notarized, and stapled direct-download `.dmg`. A Mac App Store build is out of
scope for the first release. The App Store requires App Sandbox, while Apple
documents restrictions on accessibility APIs and cross-application behavior in
sandboxed apps. App Store feasibility must be proven with a separately signed
prototype and App Review guidance before it enters the product roadmap.

The port has three blocking technical gates before feature work can be called
complete:

1. Introduce a platform-explicit schema that preserves Windows version 1 data
   without guessing at macOS equivalents.
2. Prove exact-window focus and identity revalidation immediately before every
   input dispatch. A frontmost application is not enough for a multi-window app.
3. Prove emergency stop, cancellation, shutdown, and permission-revocation paths
   release every synthetic held key and mouse button before completion.

## Scope

The macOS release is intended to reach parity for:

- keyboard and mouse recording;
- keyboard, pointer, button, and vertical scroll playback;
- selected-window target mode;
- manual, global-hotkey, and supported gamepad triggers;
- the reserved `Ctrl+Alt+Esc` emergency stop, displayed to Mac users as
  `Control+Option+Escape` without changing its canonical stored identity;
- local JSON persistence and safe import/export;
- repeat, duration, pause, stop, recording edit, and single-instance behavior;
- light, dark, and OLED themes in the shared app frame;
- signed and notarized Apple Silicon and Intel delivery, subject to the hardware
  validation gate below.

The first release does not promise:

- background or per-process input injection;
- playback into login, lock, authorization, password, or other protected system
  surfaces;
- automatic conversion of Windows-native keyboard steps or window targets;
- gestures, pressure, force click, pinch, rotate, momentum fidelity, or horizontal
  trackpad scrolling;
- App Store distribution;
- automation of apps that decline activation or cannot expose a verifiable exact
  target window;
- compatibility with remote, headless, or non-GUI login sessions.

## Phase 0 Support Envelope Decisions

These decisions constrain the implementation and the first beta. They do not
constitute a macOS support claim; the deferred hardware matrices and later
release gates still have to pass.

- The minimum target is macOS 14.0. Native validation must cover the latest
  macOS 14 update and the current macOS major release. The first signed evidence
  run was collected on Apple Silicon with macOS 26.5.2; minimum-version hardware
  evidence remains outstanding.
- The first beta is Apple Silicon only. An `x86_64-apple-darwin` build is useful
  compile evidence but cannot expand the support claim. The isolated Phase 0
  harness now passes a locked Rust 1.88 `cargo check --all-targets` for both
  `aarch64-apple-darwin` and `x86_64-apple-darwin` with a macOS 14 deployment
  target. Universal/Intel delivery remains deferred until the complete native
  acceptance matrix passes on real Intel hardware.
- The production Rust binding baseline is the `objc2` project: `objc2` 0.6.4
  with `objc2-app-kit`, `objc2-application-services`,
  `objc2-core-foundation`, and `objc2-core-graphics` 0.3.2. These releases
  declare Rust 1.71 compatibility and therefore fit the repository's Rust 1.88
  MSRV. Enable only the framework features the backend uses and keep the
  dependencies macOS-target-specific.
- The production backend remains Rust-only inside the signed Tauri process. The
  Phase 0 multi-window target is a separate disposable test application, not a
  shipping helper. A Swift or other helper executable requires proof that the
  Rust bindings cannot meet a named acceptance criterion plus a separate review
  of signing, TCC identity, cancellation, and shutdown costs.
- Initial distribution remains a Developer ID signed, hardened, notarized, and
  stapled direct-download DMG. Mac App Store work is deferred as a separate
  sandboxed feasibility track; the direct-download configuration must not enable
  App Sandbox, and no App Store support is claimed.

The selected-window implementation may proceed behind later capability and
release gates. Global playback is excluded from the initial macOS scope because
the tested public session facts cannot prove an unlocked safe destination.

### Phase 0 signed-spike result

The current Apple Silicon spike is a **go for staged experimental macOS
development**, not a support or parity claim. Automated signed evidence is the
development gate. Interactive permission, physical shortcut, lifecycle, Spaces,
display-hardware, minimum-version, and Developer ID matrices remain mandatory
before the affected native feature can be enabled for supported users.

An attribution audit found that the initial wrapper invoked the executable inside
the signed bundle directly. macOS granted those processes the terminal/Codex
parent's TCC capabilities; the harness bundle itself had no corresponding TCC
record. Those runs remain useful mechanics and refusal observations, but they do
not satisfy app-identity permission or release acceptance. The wrapper now launches
every harness process through LaunchServices, resolves the exact application PID,
and has a fail-closed emergency F13-up fallback for interrupted live runs. The
status below treats only the rerun LaunchServices evidence as app-identity
acceptance and keeps the remaining manual and hardware cases open.

- App-owned foreground keyboard and pointer delivery now passes against the
  disposable exact-window target. Each path proved CG/AX correlation, focused-
  window identity, final permission/session/destination revalidation, executable
  hash and launch instance, the emergency input epoch and final queued drain,
  signal handlers installed before down, marked target down/up receipts, and
  combined-session observed-up. Listen-only physical record/replay remains open:
  the current rerun received no physical key pair and failed safely with
  `posting: null`, orderly target cleanup, and A/F13 observed up.
- App-owned selected-window vertical line-scroll delivery passes on the current
  Apple Silicon/macOS 26.5.2 host. The signed harness passed post-move cursor readback
  and repeated exact-window, point-owner, permission, topology, session, and
  emergency checks, delivered exactly one marked discrete `-3` line event at the
  selected window and action point with zero scroll/momentum phases, then restored
  the cursor with readback. Its first semantic runs were correctly refused because
  an active Mouse Glide interceptor replaced that event with multiple accelerated,
  reversed, continuous precise events. The wrapper now monitors for that known
  interceptor throughout the probe. Physical scroll record/replay and minimum
  macOS 14 evidence remain required before vertical scroll enters the supported
  category set; transformed events must not be normalized into apparent parity.
- App-owned ambiguous correlation, stale launch identity, changed executable hash,
  target death before down, protected secure input, a same-process wrong-window
  focus change, and a topmost foreign-process pointer overlay were refused before
  down dispatch. The harness now also retains a public kqueue `NOTE_EXEC`/
  `NOTE_EXIT` monitor from initial correlation through the final dispatch gate.
  Its headless same-PID/same-binary exec test passes, closing the code-local gap
  left by path/hash/launch-date comparisons. A companion headless exit/relaunch
  test requires `NOTE_EXIT` refusal and explicit observed-PID mismatch rejection;
  the signed GUI same-PID exec fixture also passed once an active display was
  available, with `NOTE_EXEC` observed and no dispatch issued. A signed
  LaunchServices relaunch probe also passed repeatedly: the retained monitor
  refused the selected process's `NOTE_EXIT` before pending-down reservation,
  while the wrapper proved the same signed bundle returned with a distinct PID,
  launch date, and native window ID and neither instance received marked input.
  A deterministic target fixture recreates the selected window with the same
  process, title, and exact frame but a new native window ID. Its signed GUI
  probe passed repeatedly:
  the replacement was active and key, the stale selected-window identity was
  refused before pending-down reservation, and no marked input reached the
  target. Target death immediately after marked F13-down did not prevent the
  harness from posting and observing F13-up. The
  emergency-under-load,
  recording cancellation, and lifecycle-emergency observations from the earlier
  parent-attributed run remain provisional until their LaunchServices reruns.
- The LaunchServices signed-update probe now proves app-owned TCC retention on
  the current host: distinct baseline and update executable hashes shared an
  unchanged designated requirement, and both signed app runs reported Input
  Monitoring, Post Event, and Accessibility available without prompting. This
  closes the development-signature update gate; Developer ID distribution and
  clean-user update acceptance remain later release gates. A nonprompting
  same-user reinstall probe also passed after moving the generated signed bundle
  aside and recreating the same code at the canonical path: signed CodeDirectory
  hash, bundle ID, designated requirement, and all three permissions matched.
  This does not substitute for TCC reset, `/Applications` uninstall, clean-user,
  or Developer ID evidence.
- App-owned signal-aware termination probes observed marked F13-down followed by each
  registered catchable signal (`SIGTERM`, `SIGINT`, and `SIGHUP`), unconditional
  F13-up, and combined-session observed-up before process exit, without permission
  or emergency contamination. A lifecycle-held F13 probe also proved bounded
  timeout cleanup, but no real workspace lifecycle notification was observed in
  that run. Permission revocation at the final dispatch boundary and real
  notification-triggered held cleanup remain open pending manual transition
  probes.
- The tested host exposed one display on the current macOS major. Mixed-scale,
  negative-origin, reordered-display, and minimum macOS 14 hardware evidence is
  unavailable, so coordinate and minimum-version gates remain open.
- A locked-desktop run exposed `loginwindow` as frontmost and zero active Core
  Graphics displays. The wrapper now rejects an empty saved topology before
  launching a posting command; the end-to-end refusal produced no marked target
  input and left F13 and the left button observed up. Empty topology is also a
  unit-tested hard refusal even when the saved and current identities are both
  `[]`. Pointer and scroll action points now additionally require membership in
  exactly one active display; unit coverage rejects points outside every display
  and points that map to overlapping/mirrored display bounds. The topology
  identity is canonicalized by display ID and unit-tested to remain stable across
  enumeration order while changing for origin, scale, and main-display changes.
- App-owned non-posting Global classification recognizes the signed normal fixture and
  refuses Secure Input/`AXSecureTextField`, identical-bounds ambiguity, and a
  topmost foreign-process pointer overlay. The final Global gate nevertheless
  refuses even the normal fixture:
  the tested public session dictionary does not prove that the screen is unlocked.
  Unit coverage requires every explicit safe session fact and rejects unknown or
  false console/login/unlocked facts plus active Secure Input.
  Pointer movement, buttons, and vertical scroll currently share one point-owner
  classification rather than category-specific routing evidence. Authorization
  UI, Fast User Switching, live permission loss, and real dispatch-boundary
  destination changes remain unproven, so Global playback is excluded and macOS
  support remains disabled.

## Architecture Audit Before the Port

This audit records the state from which the plan started. Several rows are now done.

The renderer, storage layer, scheduler, and lifecycle state machine are reusable,
but the current native and persisted contracts are Windows-shaped.

| Area              | Current state                                                                                                                                                        | macOS implication                                                                                                                  |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| Platform backend  | `platform.rs` routes macOS to a dedicated `macos_impl.rs` with pinned bindings and inert main-thread/run-loop scaffolding; native capabilities remain fail-closed.   | Enable each macOS native capability only after its own safety and validation gates pass; retain fallback only for other platforms. |
| Emergency stop    | The non-Windows hotkey runtime reports the stop shortcut unavailable, so recording and playback fail their safety preflight.                                         | Add a macOS hotkey runtime that registers emergency stop first and preserves the existing epoch/revision rules.                    |
| Window target     | `TargetSpec::Window` stores HWND, PID, executable path/name, and Windows process start identity.                                                                     | Define a macOS target variant. Never place a `CGWindowID` in `hwnd` or treat PID alone as durable identity.                        |
| Keyboard step     | Version 1 stores Windows `vk`, `scanCode`, and `extended`.                                                                                                           | Define a platform-tagged keyboard payload. Never cast a Windows numeric code to `CGKeyCode`.                                       |
| Pointer step      | Coordinates are Windows virtual-desktop integers; replay maps them to `SendInput` absolute coordinates.                                                              | Specify Quartz desktop coordinate semantics and fail closed after display topology changes.                                        |
| Scroll step       | A single Windows-style integer delta is stored.                                                                                                                      | Define the supported macOS unit/axis behavior and reject unsupported precision rather than silently altering it.                   |
| Trigger parsing   | Renderer aliases Command/Meta/Win together; production hotkeys use Win32 registration.                                                                               | Give Command and Control distinct canonical meanings on macOS while retaining strict emergency-stop matching.                      |
| Packaging         | Tauri bundle target is NSIS and the icon set has no `.icns`.                                                                                                         | Split platform configuration and add app/DMG, icon, signing, hardened runtime, and notarization settings.                          |
| CI                | Required CI includes macOS Rust tests, strict Clippy, and macOS 14 compile checks for both Apple architectures; frontend and Windows-native gates remain on Windows. | Extend the macOS job with bundle, signing-policy, and native-harness checks as those surfaces land.                                |
| Native validation | The interactive harness creates real Win32 windows and uses Win32 hooks.                                                                                             | Add a signed macOS target helper and an opt-in GUI-session harness with equivalent safety assertions.                              |

Relevant implementation surfaces include `src-tauri/src/model.rs`,
`src-tauri/src/platform.rs`, `src-tauri/src/windows_impl.rs`,
`src-tauri/src/playback.rs`, `src-tauri/src/triggers.rs`, `src/types.ts`,
`src/macro-utils.ts`, `src/App.tsx`, and `src/ipc.mock.ts`.

## Confirmed Platform Constraints

These constraints come from current Apple and Tauri primary documentation and
must be rechecked when implementation starts:

- Quartz event taps observe low-level input, and `CGEvent` can create and post
  keyboard, mouse, and scroll events. A non-root session event tap is the intended
  boundary; do not use the HID tap, which Apple documents as root-only for event
  tap creation. See [CGEvent](https://developer.apple.com/documentation/coregraphics/cgevent),
  [CGEventTapCreate](https://developer.apple.com/documentation/coregraphics/cgevent/tapcreate%28tap%3Aplace%3Aoptions%3Aeventsofinterest%3Acallback%3Auserinfo%3A%29),
  and [kCGSessionEventTap](https://developer.apple.com/documentation/coregraphics/cgeventtaplocation/cgsessioneventtap).
- Monitoring input belonging to other apps requires user approval. macOS exposes
  preflight/request APIs for listen and post access, and users control background
  keyboard, mouse, and trackpad monitoring in Privacy & Security. See
  [Core Graphics functions](https://developer.apple.com/documentation/coregraphics/core-graphics-functions),
  [Input Monitoring settings](https://support.apple.com/guide/mac-help/mchl4cedafb6/mac),
  and Apple's [macOS security session](https://developer.apple.com/videos/play/wwdc2019/701/).
- Accessibility trust is queryable with `AXIsProcessTrustedWithOptions`; the
  system prompt is asynchronous. The app must not interpret a prompt request as
  permission being granted. See
  [AXIsProcessTrustedWithOptions](https://developer.apple.com/documentation/applicationservices/1459186-axisprocesstrustedwithoptions).
- App activation is a request, not a guarantee. The system may refuse it, and
  `kAXRaiseAction` only raises a window as far as the containing application's
  circumstances allow. See
  [cooperative activation](https://developer.apple.com/documentation/appkit/passing-control-from-one-app-to-another-with-cooperative-activation)
  and [kAXRaiseAction](https://developer.apple.com/documentation/applicationservices/kaxraiseaction).
- `CGWindowListCopyWindowInfo` provides current-session window IDs, bounds, and
  owner information. These are discovery and live-validation facts, not durable
  identities; a `CGWindowID` is unique only within the current user session.
  `NSRunningApplication` supplies bundle ID, executable URL, launch
  date, and PID, but Apple warns not to use PID alone for process comparison. See
  [window list information](https://developer.apple.com/documentation/coregraphics/cgwindowlistcopywindowinfo%28_%3A_%3A%29),
  [window number](https://developer.apple.com/documentation/coregraphics/kcgwindownumber),
  and [NSRunningApplication](https://developer.apple.com/documentation/appkit/nsrunningapplication).
- Event taps can be disabled by timeout or user action. A recording must surface
  that transition and stop coherently rather than continue with an unnoticed gap.
  See [CGEvent tap enablement](https://developer.apple.com/documentation/coregraphics/cgevent/tapenable%28tap%3Aenable%3A%29).
- Tauri supports macOS app bundles, DMGs, platform-specific merged configuration,
  entitlements, minimum-system-version configuration, and universal binaries.
  See [Tauri configuration](https://v2.tauri.app/reference/config/),
  [macOS app bundles](https://v2.tauri.app/distribute/macos-application-bundle/),
  and [DMG distribution](https://v2.tauri.app/distribute/dmg/).
- Direct distribution requires a Developer ID Application signature, hardened
  runtime, notarization, and stapling. Keep a stable bundle ID and designated
  requirement so updates retain TCC identity. See
  [Tauri macOS signing](https://v2.tauri.app/distribute/sign/macos/),
  [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution),
  [hardened runtime](https://developer.apple.com/documentation/security/hardened-runtime),
  and [code designated requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements).
- Mac App Store delivery requires App Sandbox. Apple lists accessibility APIs in
  assistive apps and some simulated-input behavior among sandbox incompatibilities.
  This makes App Store delivery a separate feasibility and policy problem, not an
  alternative packaging checkbox. See
  [App Sandbox](https://developer.apple.com/documentation/security/app-sandbox)
  and [sandbox incompatibilities](https://developer.apple.com/documentation/security/protecting-user-data-with-app-sandbox).

Apple does not document a stable public API that maps an arbitrary
`CGWindowID` directly to an Accessibility `AXUIElement`. Exact selected-window
targeting therefore requires the public correlation strategy proven by the Phase
0 spike and production revalidation at every dispatch boundary. Private
Accessibility symbols are not acceptable.

## Architecture

### Shared policy, platform-specific mechanics

Keep the safety state machine in shared Rust. The following behavior must remain
owned by `lib.rs`, `playback.rs`, storage, and trigger dispatch rather than being
reimplemented in Cocoa callbacks:

- recording and playback mutual exclusion;
- emergency generation and pending-stop checks;
- trigger registration revision and stale-event rejection;
- capture session IDs and stale-preview rejection;
- playback cancellation, pause, timing, and duration behavior;
- dispatch gating around the final cancellation check;
- synthetic held-input tracking and unconditional cleanup;
- shutdown ordering and store ownership.

Refactor the current free-function platform surface into explicit backend
contracts only where that improves testability. The required operations are:

```text
permission_status / request_permission
recorder.start / capture_for_finalization / discard / shutdown
targets.list / focus_and_verify / verify_before_step
input.dispatch / release_held
hotkeys.refresh / emergency_status / shutdown
```

Avoid a broad platform abstraction that hides materially different identity,
permission, key, or coordinate semantics. Platform-specific payloads should remain
visible at the model boundary and be rejected by the wrong backend.

### macOS implementation boundary

Add `src-tauri/src/macos_impl.rs`, selected with
`#[cfg(target_os = "macos")]`. Use target-specific Rust dependencies for AppKit,
ApplicationServices/Core Graphics, Core Foundation run loops, and required POSIX
process inspection. Select and pin the binding crates during the feasibility spike
after verifying their MSRV, framework coverage, maintenance, and generated API
signatures. Do not introduce a Swift helper unless Rust bindings cannot implement
an acceptance criterion; an extra executable complicates signing, TCC identity,
shutdown, and release verification.

Native AppKit work must execute on the main thread when the API requires it.
Event-tap callbacks must do bounded work: copy the needed fields, update capture
state, and enqueue renderer preview events. They must never perform storage,
window enumeration, sleeps, or focus changes.

Shared Rust exposes two narrow bridges for these boundaries. AppKit-bound work
uses a timeout-bounded main-thread request that carries a cancellation probe and
an explicit commit gate, so cancellation cannot race a completed native state
change and then report that change as rejected. If the deadline expires after a
commit begins, the bridge returns an owned pending-result handle for shared Rust
to reconcile instead of blocking or claiming the native change failed. Event-tap
callbacks receive only a
non-blocking sender for a capacity-bounded queue; overflow or worker shutdown is
reported explicitly instead of blocking the callback or growing memory without
bound. Storage, target discovery, focus policy, timing, and renderer emission
remain on their owning shared/runtime paths.

Native dispatch results must distinguish a step that was definitely not posted
from one that may have been posted before an error. Shared held-input tracking
only synthesizes a matching release for successful or uncertain down events. A
failed release remains owned by playback in the `Stopping` state, blocks another
run, and is retried by Stop or shutdown; shutdown reports the unresolved cleanup
error instead of advertising Idle early.

## Schema Version 2

Schema design is the first implementation phase and a merge blocker for the
native backend.

### Platform origin

Add an explicit platform origin to every current macro. Version 1 is defined as
`windows` because its target and key representations are Win32-native. Version 2
must support at least `windows` and `macos` and must preserve unknown future
platform values as raw unsupported entries.

Do not rewrite all stored version 1 macros on startup. Load supported Windows v1
profiles on Windows as today. On macOS, keep Windows v1 profiles visible only
through a non-editing unsupported/foreign state or keep them outside the editable
list; in both cases preserve their JSON value without interpreting it as current
macOS data and exclude them from triggers and playback. An explicit user export
must retain the original data. Formatting and object-key order need not be
byte-identical after the containing store is serialized, but values must not be
normalized, defaulted, dropped, or migrated on macOS.

### Target identity

Replace the generic `window` payload with platform-explicit variants, for example:

```json
{
  "kind": "window",
  "platform": "macos",
  "windowId": 123,
  "processId": 456,
  "bundleId": "com.example.Editor",
  "executablePath": "/Applications/Editor.app/Contents/MacOS/Editor",
  "processStartedAt": "2026-07-17T01:02:03.456Z",
  "userSessionId": "opaque-session-provenance",
  "title": "Draft"
}
```

`title` is display-only. A supported selected target requires all durable process
fields plus the transient window ID. If bundle ID, canonical executable path, or
launch/start identity cannot be obtained, list the window as unsupported or omit
it; never weaken the check to PID/title.

### Keyboard payload

Represent key down/up with an explicitly tagged native key identity:

```json
{
  "type": "keyDown",
  "key": {
    "platform": "macos",
    "keyCode": 0,
    "label": "A"
  }
}
```

Retain the Windows `vk`, `scanCode`, and `extended` fields inside a Windows key
variant. A label is never dispatch identity. Record physical macOS virtual key
codes and handle `flagsChanged` by maintaining modifier state so left/right
modifier down/up pairs are explicit. Define Caps Lock behavior in fixtures. Record
the active keyboard layout as metadata for diagnostics, but do not silently
reinterpret a native key code after layout changes.

Cross-platform keyboard conversion is a later, explicit feature. It requires a
portable key vocabulary, a per-platform mapping table, layout tests, and a UI that
shows lossy/unsupported steps before conversion. Numeric code reuse is forbidden.

### Pointer and scroll payloads

Version 2 pointer steps must state their coordinate space and recording display
topology. The macOS backend should store Quartz global desktop points and a
fingerprint of display IDs, bounds, scale factors, and arrangement. Before pointer
playback:

- compare current topology with the recorded topology;
- refuse pointer actions if the mapping is ambiguous or the point is outside all
  active displays;
- for targeted actions, verify the exact target window owns the point;
- set the pointer, read it back, then repeat target and cancellation checks before
  posting the button or scroll event.

The JSON shape is frozen conservatively from public Quartz semantics and the
automated Phase 0 refusal rules. Retina, mixed-scale, negative-origin, and
reordered-display behavior remains explicitly unverified, and macOS pointer
dispatch stays disabled until those live rows pass in the final interactive
validation phase.

For scroll, store axis, unit (`line` or `pixel`), and signed delta. Version 1
Windows wheel steps remain Windows-native. The initial macOS player may accept only
vertical, non-momentum events; it must mark other recorded events unsupported
rather than collapsing them into a vertical integer.

### Compatibility rules

Add fixtures and tests for all of these rules before enabling macOS playback:

- Windows v1 loads and round-trips unchanged on Windows.
- Windows v1 is preserved, inactive, and not rewritten on macOS.
- Windows and macOS v2 profiles round-trip on their owning platform.
- Foreign platform targets and native key steps are readable but not playable or
  trigger-active.
- Imported current-version unknown platform, target, key, pointer-space,
  scroll-unit, step, and trigger values are rejected without store mutation.
- The same unknown values found in existing stored entries are preserved raw and
  excluded from current behavior.
- Import never fills an unknown platform field with the current host platform.
- Saving one supported profile does not mutate an adjacent unsupported profile.
- Downgrading to a v1 app cannot be presented as safe; back up the store before
  first v2 write and document the one-way store upgrade.
- The pre-upgrade backup is created atomically, restore behavior is tested, and a
  failed backup prevents the first v2 write.
- An unknown nested payload makes the containing behavior unsupported; editing a
  sibling field must not drop or normalize that nested value.

## Permissions and Capability State

Add a typed backend capability status to Rust, IPC, the browser mock, and renderer:

```text
recording: available | notGranted | error
inputPosting: available | notGranted | error
targetControl: available | notGranted | error
hotkeys: available | unavailable | error
secureInput: clear | active | unknown | error
userSession: active | inactive | unknown | error
```

IPC serializes each capability as `{ state, detail }`, where `detail` is
diagnostic text and never authorizes native work. The snapshot carries a monotonic
`revision` and a separate `requestAttempts` object for recording, input posting,
and target control. Unknown or malformed states make the complete renderer
snapshot fail closed.

Derive user actions from capabilities instead of a single `isMac` switch.
The listen, post, and AX preflight APIs return Boolean authorization, so
`notGranted` is the only authoritative negative state. Keep local
`requestAttempted` history separately to tune remediation copy, but never present it
as authoritative after a TCC reset, reinstall, signature change, or external
Settings change.

Permission policy:

1. Launch without prompting. Library editing, safe import/export, and settings
   remain usable with no native permissions.
2. Register and verify `Ctrl+Alt+Esc` before enabling Record or Run. A TCC prompt
   must not temporarily bypass this requirement.
3. Request Input Monitoring only from an explicit Record action. Query listen
   access first, request once, then report the asynchronous result accurately.
4. Request posting/Accessibility access only from an explicit Run or target
   action. Query both the API used to post events and the API used to inspect or
   raise the selected window.
5. Provide an action that opens the relevant Privacy & Security pane and state
   when an app restart is required. Do not repeatedly prompt after denial.
6. Recheck immediately before starting, before each input dispatch, and after an
   event-tap disable notification. Permission can change while the app is open.
7. If permission disappears during playback, cancel, enter stopping state, release
   held inputs through the unconditional cleanup path, then report the denial.
8. If permission disappears during recording, tear down the tap and keep the
   recording draft retryable or discardable. Do not finalize an apparently complete
   capture with an unreported gap.

Do not request Screen Recording merely to enumerate targets. Core Graphics owner,
window ID, position, and size information should be used without it; if titles are
redacted, use already-authorized Accessibility metadata or an app name plus a
non-sensitive ordinal/bounds label. Missing titles must never broaden matching.

Test development, ad hoc, Developer ID, and updated builds separately. TCC tracks
signed code identity through its designated requirement, so production permission
acceptance is meaningful only with stable signing. Apple documents `tccutil reset`
for repeatable permission tests in
[resetting protected-resource access](https://developer.apple.com/documentation/xcode/resetting-access-to-protected-resources-in-macos).

## Exact-Window Targeting

### Discovery

Build target candidates from on-screen, normal-layer `CGWindowListCopyWindowInfo`
entries and join them to `NSRunningApplication`. Exclude Auto Macro Clicker,
system-only surfaces, desktop elements, and windows that cannot produce a complete
identity. Present app name, available title, and a disambiguating suffix in the UI,
but key the selection by a platform-neutral opaque renderer ID rather than HWND or
a bare numeric window ID.

### Selection snapshot

On selection, record:

- transient `CGWindowID`;
- owner PID;
- bundle ID;
- canonical bundle and executable paths;
- launch date and, if necessary, a POSIX process-start token;
- an in-memory `NSRunningApplication` identity for the current process lifetime;
- an in-memory retained AX window element and random selection nonce;
- title and bounds for display/diagnostics only.

At selection time, correlate the CG and AX candidates using public observations:
the same PID, membership in the application's current AX window list, compatible
window role/subrole, and exactly matching position/size after tested coordinate
conversion. A title or AX identifier may corroborate a match but cannot replace
those checks. Accept only one candidate; identical-position candidates and every
other ambiguity are a hard refusal. Retain that exact AX object, and on every later
check require the same object still appears in the current AX window list. This
allows a destroyed/recreated same-process window or reused CG ID to fail even when
its process identity is unchanged. For the first safe
release, the nonce-to-AX-window registry is valid only for the
current Auto Macro Clicker process. After Auto Macro Clicker restarts or the login
session changes, a persisted macOS selected-window target is stale and must be
refreshed and reselected before playback. A later release may restore targets only
if a public, unambiguous CG/AX correlation strategy passes the same safety suite.
Bounds, title, role, subrole, or ordinal correlation alone is never sufficient when
more than one candidate matches.

### Focus and pre-dispatch algorithm

For every targeted playback start and every enabled input step:

1. Check cancellation, emergency pending state, app-running state, and required
   permissions.
2. Re-enumerate the saved window ID and require the saved owner PID.
3. Resolve the current running application and require matching bundle ID,
   canonical executable path, and process-start identity. A relaunched process at
   the same path is stale and must be reselected.
4. Resolve the selection nonce to the retained AX window. Require that current CG
   and AX observations still correlate to exactly one window. Refuse absent or
   ambiguous mapping; do not call private `_AXUIElementGetWindow` or similar APIs.
5. Request application activation and exact-window raise on the main thread.
6. Wait only for a short bounded verification period; never assume the request
   succeeded from its return value.
7. Verify the application is frontmost and `kAXFocusedWindowAttribute` equals the
   retained AX window. PID equality alone fails this check.
8. For a pointer action, require the exact saved window at the recorded point,
   excluding overlays, sheets, and another window from the same application unless
   explicitly selected.
9. Enter the existing dispatch gate, repeat cancellation, permission, process,
   exact-window, and pointer checks, then post the event.
10. Treat any mismatch as a hard playback error. Never fall back to Global target
    and never use `postToPid` as background injection.

Window titles may change without invalidating identity. Window replacement,
process relaunch, app update/re-exec, Mission Control/Space unavailability, a
covering window, a modal sheet that changes the actual destination, or focus refusal
must stop targeted playback until the intended target can be verified.

### Deferred Global pre-dispatch policy

Global playback is excluded from the initial macOS implementation. This policy is
retained for any future reconsideration: Global mode does not focus a selected
target, but it still needs a destination safety gate before every input step.
Inside the existing dispatch gate:

1. Require an active, unlocked GUI login session and `secureInput: clear`.
2. For keyboard input, require Accessibility trust, query the current systemwide
   focused application/window/element, and refuse secure text fields,
   authentication/authorization UI, system-owned protected surfaces, missing AX
   metadata, or any ambiguous destination. Treat
   [`kAXSecureTextFieldSubrole`](https://developer.apple.com/documentation/applicationservices/kaxsecuretextfieldsubrole)
   as one signal, not a complete protected-surface detector.
3. For pointer/button/scroll input, hit-test the action point and require a normal
   on-screen application window with a complete current process identity. Refuse
   system layers, the lock/login UI, authorization surfaces, or an unidentifiable
   destination.
4. Repeat session, Secure Input, permission, focus/hit-test, and cancellation checks
   immediately before posting. A destination change between steps is allowed only
   when the new destination independently passes the full gate.
5. Stop playback on session resignation, screen lock, Fast User Switching, Secure
   Input activation, inspection failure, or permission loss. Never auto-resume.

The Phase 0 spike could not prove an authoritative unlocked-session fact, so no
Global category is enabled. Any future proposal must prove which protected
surfaces public AX and Core Graphics identify reliably for each category. If a
category cannot fail closed, omit it rather than relying on a denylist that can
become stale.

## Recorder Backend

Use a listen-only annotated session event tap, whose events name the window under
the pointer, on a dedicated native run-loop thread. Startup
must have the same handshake and timeout semantics as the Windows hook thread:
`start_recording` succeeds only after the tap and run-loop source are active.

The recorder must:

- capture key down/up, modifier `flagsChanged`, mouse move/drag, supported button
  down/up, and supported scroll events;
- preserve physical macOS key codes; treat layout-derived labels as diagnostics,
  ignore autorepeat and Fn transitions, and leave dead-key/media semantics
  unsupported until they have explicit schema and live evidence;
- capture left, right, and middle buttons, but ignore auxiliary buttons; accept
  only finite vertical line-scroll events with no horizontal, precision, gesture,
  or momentum phase rather than coercing unsupported scroll data;
- mark every preview with the existing opaque capture session ID;
- tag Auto Macro Clicker synthetic events and exclude them from recording;
- exclude new presses and pointer actions over Auto Macro Clicker's own windows,
  while retaining a release needed to close a key/button pair that began outside;
- rate-limit/coalesce mouse movement without reordering button events;
- use monotonic event timestamps for delays and clamp only according to documented
  schema bounds;
- stop with a visible error on tap timeout, user disablement, permission loss, run
  loop failure, or callback queue overflow;
- never re-enable a disabled tap after discard, emergency stop, shutdown, or a
  capture-session change;
- remove the run-loop source, invalidate the tap, join the worker, and clear native
  context before reporting discard/shutdown complete.

The spike must test how protected/secure input surfaces affect capture. Missing or
blocked key events must produce a declared limitation or a recorder failure; the
app must not imply password/secure-field recording support.

## Secure Input and Session Transitions

Secure Event Input can prevent other processes from observing keyboard events and
can affect focus transfer. Check the public secure-input state before native work
and during long operations with `IsSecureEventInputEnabled`; invoke the public
Carbon SDK symbol on one serialized thread because the SDK marks it non-thread-safe.
Treat either a true result or a focused `AXSecureTextField` as protected, without
reading the control's value. The conservative first-release policy is to refuse or
stop all recording and playback while Secure Input is active or its state cannot be
determined. Do not tell users to disable protection around password entry, and do
not claim the emergency shortcut overrides Secure Input. The in-app Stop control
and lifecycle cleanup remain required recovery paths. Validate behavior against
Apple's [Secure Keyboard Entry guidance](https://support.apple.com/guide/terminal/use-secure-keyboard-entry-trml109/mac).

Route workspace session-resign, screen lock/Fast User Switching where observable,
system sleep, logout/power-off, and application termination through the same
idempotent stop-and-cleanup policy as emergency stop. Stop triggers must advance
the generation before renderer or main-thread work and must never auto-resume on
wake or session return. Use supported workspace notifications, including
[session resignation](https://developer.apple.com/documentation/appkit/nsworkspace/sessiondidresignactivenotification)
and [will sleep](https://developer.apple.com/documentation/appkit/nsworkspace/willsleepnotification),
plus Tauri termination events; prove each actual quit path on supported OS versions.

## Playback Backend

Use `CGEvent` construction and session event posting for foreground input only.
Every generated event should carry a process/session marker used to prevent
self-recording feedback. Use one long-lived `CGEventSource` created with the public
private-state source ID per playback runtime, so generated events remain tagged and
semantically isolated from combined session state. Do not query private-state key or
button state; observe post-release state through the combined session instead. See
[CGEventSourceStateID](https://developer.apple.com/documentation/coregraphics/cgeventsourcestateid).
Keep the shared scheduler and held-input tracker.

The backend must:

- construct macOS-native key down/up events without layout-unsafe Windows code
  conversion;
- preserve explicit modifier sides and release order;
- construct pointer moves, supported buttons, and vertical scroll with the schema
  v2 unit semantics;
- verify the actual pointer location after moving it;
- perform the exact-window algorithm immediately before a targeted event;
- check cancellation inside any multi-event or duration-producing operation;
- implement `release_step` without target, focus, or ordinary permission preflight
  that could prevent cleanup;
- reserve a `pendingDown` ledger entry before posting a key/button down, promote it
  after issuing the post, and treat either state as requiring release during unwind;
- release entries in reverse order and attempt every held release even if one
  release fails;
- post mouse-button releases at the current cursor position rather than moving back
  to a now-untrusted recorded point;
- query combined-session key/button state after release and use a bounded retry
  before reporting a critical aggregated cleanup error. The Phase 0 signed probe
  found that private-state queries can deadlock inside SkyLight on macOS 26.5.2;
  the event source may remain private, but production cleanup must not depend on
  querying that state;
- wait for release cleanup before stop, emergency stop, shutdown, or playback idle
  is reported;
- fail clearly on protected surfaces, permission refusal, focus refusal, invalid
  topology, unsupported key/scroll data, or any observable posting failure.

Whether macOS will accept a release event after posting permission is revoked must
be measured. If the OS prevents cleanup, the design must add the strongest feasible
fallback and surface a blocking safety limitation; do not ship based on a best-effort
assumption. `CGEvent.post` returning no delivery result means source-state queries
and the native observer harness are required evidence, not proof from the call site.
Runtime status must distinguish `post issued`, `release state observed up`, and
`cleanup unverified`; it must never say an intended application handled an event.
If cleanup cannot be verified after bounded retries, block further native starts
for that process and report a critical recovery action.

Abrupt process death, `SIGKILL`, kernel failure, and power loss cannot run in-process
cleanup and are outside the stop/shutdown guarantee. Measure and document the OS
behavior around a down event followed by process death. An out-of-process watchdog
is not part of the initial design; adding one would require a separate security,
signing, TCC, lifecycle, and failure-mode review. The `pendingDown` reservation
closes ordinary error/cancellation races around the current shared scheduler, but
cannot make hard process termination recoverable.

## Hotkeys and Triggers

The existing Tauri global-shortcut plugin supports macOS, but its callback and
registration behavior must be proven against the current safety state machine
before adoption. A custom backend is preferable only if the plugin cannot provide
the required registration status, failure isolation, ordering, or shutdown
semantics. See the official
[Tauri global-shortcut plugin](https://v2.tauri.app/plugin/global-shortcut/).

Requirements:

- keep emergency registration independent of the recording event tap, because a
  tap can be denied, disabled, or timed out;
- register `Control+Option+Escape` first and keep it reserved as canonical
  `Ctrl+Alt+Esc`;
- do not enable recording or playback until its registration is confirmed;
- never unregister emergency stop while refreshing ordinary macro hotkeys;
- preserve the 256 binding cap unless measurement supports a lower macOS cap;
- allow one ordinary registration failure without disabling unrelated valid
  bindings, while keeping the failure visible;
- preserve trigger revision, emergency epoch, pending-stop, and commit-gate checks
  before emitting `trigger:fired`;
- model Command, Control, Option, Shift, and Function distinctly; do not canonicalize
  Command to Windows/Win in shared storage;
- retain gamepad behavior through `gilrs` only after macOS build, controller,
  disconnect, sleep/wake, and shutdown tests pass;
- unregister all ordinary shortcuts and stop gamepad polling during shutdown, but
  keep emergency stop active until recorder and playback cleanup is complete.

## Renderer and IPC

Keep the Mac macro editor inside the shared app frame. Add capability-driven states without
turning the app into an onboarding page:

- replace `hwnd`-based selection values with opaque target IDs;
- change Windows-only subtitle and field labels according to the active platform;
- show native key identity read-only by default; editing raw key codes should remain
  an advanced, validated operation;
- show a compact permission status and a direct remediation action near disabled
  Record/Run controls;
- distinguish `permission not granted`, `emergency unavailable`,
  `foreign macro`, `stale target`, `focus refused`, and `unsupported step` errors;
- render Mac shortcut glyphs or words for display while preserving canonical IPC
  values;
- keep Record, Run, Stop, and timeline actions visible and non-overlapping at the
  1040x680 minimum;
- preserve keyboard operation, focus visibility, screen-reader status announcements,
  and WCAG 2.2 AA behavior in WKWebView.

Synchronize Rust models, `src/types.ts`, IPC wrappers, `src/ipc.mock.ts`, contract
tests, browser E2E, and accessibility tests in the same change whenever payloads or
capability state change.

## Development and Release Gates

Staged development may proceed from the automated signed Phase 0 evidence. The
following evidence remains required before the affected native capability is
enabled in a supported release:

- one-to-one selected-window CG/AX correlation, activation, focused-window proof,
  and point hit testing, with ambiguity rejected;
- fail-closed protected, secure, inactive-session, and uninspectable destination
  handling for every supported selected-window input category;
- process and window reuse/relaunch refusal;
- independent emergency-hotkey registration and cancellation under event load;
- coherent Input Monitoring, Post Event, Accessibility, and Secure Input state;
- observable release-state evidence for every synthetic hold during ordinary stop,
  permission revocation, session resignation, sleep, and application termination;
- stable TCC recognition across a normally signed update.

If exact selected-window proof fails during implementation, do not substitute an
app-level, frontmost-app, or best-effort target. Global playback is not a fallback.
If held-input cleanup cannot be made reliable in every supported transition, do
not ship native playback. Do not use background `postToPid`, private AX APIs, root
privileges, or weakened identity checks to turn a failed gate into apparent parity.

## Implementation Phases and Exit Criteria

The unfinished work in Phases 3 through 7 uses autonomous development gates. Their
exit criteria cover implementation, deterministic tests, buildable opt-in
harnesses, and conservative capability state; they do not require a person, a live
permission transition, physical hardware, release credentials, or a support claim.
Every such execution is collected in the final phase against the exact candidate
produced by the earlier phases. Deferral does not turn an unexecuted row into a
pass, and native capabilities remain disabled until their required final-phase
evidence succeeds.

Phases 0 through 2 are completed historical work from before this sequencing
policy. Their development-host observations, including the opt-in Windows native
acceptance suite, justify continued implementation and regression coverage only.
They are not current-candidate release evidence, do not satisfy a final-phase row,
and must not be used to enable a native capability or support claim. Their live
Windows and macOS assertions are rerun against the immutable candidate in the
final phase.

### Phase 0: feasibility and product decisions

Deliver:

- choose minimum macOS version and supported architecture policy;
- identify the TCC preflight APIs and demonstrate app-owned signed-update/reinstall
  recognition without prompting on the development host;
- build a throwaway native spike that records and replays into a disposable target;
- prove exact-window discovery, raise, focus verification, pointer ownership, and
  process-relaunch rejection;
- prove public, one-to-one CGWindow-to-AX-window correlation at selection and retain
  it in the session-bound registry described above;
- define canonical display-topology identity and fail-closed mapping/refusal rules;
- validate independent emergency registration health and cancellation ordering;
- prove the public Global session facts are insufficient and exclude Global playback;
- measure posting/release observability for ordinary, emergency, timeout,
  target-death, and catchable-termination paths;
- record App Store as rejected, deferred, or separately feasible based on a sandboxed
  prototype, without blocking direct distribution.

Exit when a signed development build proves foreground-only selected-window
mechanics and fail-closed identity/refusal on Apple Silicon, and the interactive
permission, physical-shortcut, lifecycle, Spaces/display, minimum-version, and
Developer ID matrices are explicitly deferred without being counted as passed.
Those matrices remain release gates for the affected capability. Intel remains a
later release gate; any earlier support claim must say Apple Silicon only.
Phase 0's historical live observations remain inputs to the final matrices, not
substitutes for rerunning them against the immutable release candidate.

### Phase 1: schema v2 and storage safety

Deliver the model, TypeScript types, normalizers, raw unsupported preservation,
fixtures, import/export behavior, backup/upgrade policy, and platform mismatch UI.
Do not add native macOS dispatch in this phase.

Exit when automated tests demonstrate every compatibility rule in this document
and Windows version 1 behavior is unchanged.

### Phase 2: platform-boundary refactor

Separate the supported Windows backend, macOS backend contract, and unsupported
fallback. Add typed permission and platform-capability IPC. Refactor hotkey parsing
so modifier meaning is platform-correct. Keep Windows behavior byte-for-contract
compatible where the schema does not intentionally change.

Exit when all current Windows automated tests and the Windows native acceptance
suite still pass, plus macOS builds with a deliberately unavailable backend.

### Phase 3: permissions, target discovery, and focus safety

Implement capability status, user-initiated permission requests, target listing,
compound selection snapshots, the session-bound AX registry, main-thread
activation/raise, exact-window validation,
and pointer hit testing. Input dispatch remains disabled except in the signed test
harness.

Exit when the implementation and deterministic contracts cover capability state,
target/session invalidation, exact-window/focus/pointer gate ordering, and
production-native disablement; the provenance-bound signed matrix runner builds;
Required CI passes; and a safe non-posting case proves the merged evidence path.
Live TCC transitions, identifier reuse, focus/Space/modal/overlay races, display
topologies, and supported-host execution remain unpassed until the final phase.

### Phase 4: emergency stop and recording

Implement emergency-first hotkey registration and the event-tap recorder with
session isolation, self-input exclusion, modifier pairing, app-window filtering,
tap-disable handling, and deterministic teardown behind disabled native capability
gates.

Exit when injectable native adapters and state-machine tests cover registration
health, emergency ordering, capture translation, app-control exclusion, stale
preview rejection, asynchronous discontinuity delivery into shared safety-stop
handling, truthful retained-draft session identity, and idempotent teardown; the signed
emergency/recording harness builds without running in ordinary CI; and Required CI
plus adversarial review pass. Real shortcut timing, physical capture, event-tap
disablement, TCC/Secure Input changes, sleep/session/quit behavior, and native
resource observation remain unpassed until the final phase.

### Phase 5: playback and cleanup

Implement native key, pointer, button, and supported scroll dispatch through the
shared scheduler behind disabled native capability gates. Add exact selected-window
destination gates, macOS held-input identity, unconditional release, and injectable
post/state observers. Global playback remains excluded; deterministic coverage may
exercise only its fail-closed refusal policy and must never post Global input or
enable a Global category.

Exit when deterministic tests cover event construction, final gate ordering,
cancellation races, destination changes, held-ledger transitions, reverse release,
cleanup-unverified behavior, and every logical terminal path; the signed observer
harness and live matrix are reviewable and build without posting in ordinary CI;
Global attempts are proven to refuse before the dispatch sink; and Required CI plus
adversarial review pass. Live selected-window delivery, focus/pointer/session races,
permission loss while held, process death, and release observation remain unpassed
until the final phase.

### Phase 6: renderer parity and platform QA

Complete capability states, Mac terminology, target controls, step inspector,
stale-target recovery, error recovery, deterministic WKWebView/browser behavior,
automated accessibility, and generated platform-QA matrices.

Exit when browser E2E, deterministic WKWebView smoke, automated accessibility,
keyboard operation, viewport/layout checks, and platform-QA aggregation pass
unattended, with every manual row explicitly unverified. Physical gamepads,
VoiceOver, live prompts, lifecycle/session/display transitions, and human visual
review remain unpassed until the final phase.

### Phase 7: distribution automation and release readiness

Add platform-specific Tauri config, `.icns`, `.app`/DMG builds, stable signing,
hardened-runtime and minimal-entitlement policy, credential-injected signing and
notarization automation, stapling/checksum verification, security triage, and draft
upgrade/rollback/support documentation.

Exit when unsigned/ad-hoc fixtures and deterministic pipeline tests verify bundle
metadata, declared architectures, nested-code traversal, entitlement policy,
secret masking, notarization response handling, staple/checksum verification, and
fail-closed errors; durable documentation distinguishes prepared procedures from
unexecuted release evidence; and Required CI plus adversarial review pass. Actual
Developer ID signing, Apple notarization, Gatekeeper, clean-user installation,
signed-update TCC behavior, Intel hardware, and release approval remain unpassed
until the final phase.

### Final phase: manual, credentialed, hardware, and live validation

Live Apple Silicon development validation can proceed on an exact, reviewed
local ad-hoc build without Apple credentials. Each receipt names its build and
host; unexecuted rows remain unpassed. This evidence is useful for native
safety and accessibility development, but cannot approve public distribution,
signed-update TCC continuity, or clean-user Gatekeeper behavior. The local
build route is described in [macOS distribution](MACOS_DISTRIBUTION.md).

If public macOS distribution is later pursued, first promote the Phase 7 staged inputs into one immutable Developer ID signed,
notarized, and stapled candidate. Record its source commit, configuration,
native-capability gate state, bundle/designated requirement, entitlements,
nested-code identities, and app/DMG checksums. The candidate may expose native
paths only for this controlled validation and must not be distributed until
approval. Production-path checks run through the installed candidate;
fault-injection harness results may supplement but never replace them.

Run every deferred matrix against that exact candidate: TCC grant/deny/revoke/update
identity, exact-window races, Global-mode refusal, displays and pointer ownership,
emergency/recording behavior, selected-window playback delivery and held release,
lifecycle transitions, supported gamepads, production WKWebView behavior, VoiceOver,
manual keyboard-only operation, human visual/layout review at 1040x680 and
representative larger displays, quarantined clean-user installation, and Intel
hardware when Intel support is claimed. Rerun the current-candidate Windows native
recording, playback, targeting, emergency, trigger, cancellation, held-release, and
shutdown acceptance matrix as a separate live gate. Apply the adversarial review
runbook to the complete evidence set and require explicit human release approval.

Exit only when every capability and platform claim has direct evidence for the
exact candidate and supported host matrix. A failure returns to a scoped issue in
the owning implementation phase. Missing evidence keeps the capability, platform
claim, or release disabled; it is never inferred from compilation, simulation,
hosted CI, or a different signed artifact. Any source rebuild, resign, repack,
configuration or entitlement change, capability-gate change, or nested-code change
creates a new candidate and invalidates every prior final-phase result; rerun the
complete final matrix. Release publication must use the exact app and DMG checksums
that passed, without rebuilding or resigning after approval.

## Test and CI Plan

### Automated on every pull request

- Keep TypeScript typecheck, unit tests, browser E2E, and accessibility tests
  platform-neutral and runnable on both developer platforms.
- Split `bun run lint` so PowerShell lint remains a Windows job and shared TypeScript
  and Rust checks can run on macOS.
- Add `macos-latest` Rust check, Clippy, unit, integration, renderer build, and
  unsigned app bundle smoke jobs.
- Include the macOS job in `Required CI` on `main`. To limit cost it does not run
  on pull requests, so a failure on `main` must be fixed before other work.
- Compile the native code for `aarch64-apple-darwin` and `x86_64-apple-darwin`.
  A cross-compile is build evidence, not live Intel runtime evidence.
- Assert bundle metadata, architectures, entitlements, hardened runtime, signature,
  and absence of private signing material in artifacts.
- Keep real event posting disabled on ordinary hosted CI.

### macOS native harness

Use the target-safety runner in `src-tauri/tests/macos_native_input.rs` and the
emergency/recording runner in `src-tauri/tests/macos_emergency_recording.rs`, gated by
`AMC_NATIVE_INTEGRATION=1`, a GUI session, and explicit permission preflight. Use a
disposable signed target helper with multiple windows and machine-readable evidence.
Run serially.

It must cover:

- ordinary and modifier keyboard down/up recording/replay;
- autorepeat, Caps Lock, dead keys, layout changes, and explicit refusal of
  unsupported media/Fn keys;
- left/right/middle/supported auxiliary mouse buttons;
- positive and negative vertical scroll;
- Retina, multiple monitors, negative origins, and topology change refusal;
- exact selected window versus another window in the same app;
- identical-title/bounds ambiguity, title change allowed, window recreation refused,
  same-PID exec refused, process relaunch refused, and app restart requiring target
  reselection;
- overlay and cursor displacement refusal;
- focus refusal and protected/system surface refusal;
- pause and duration accounting;
- hotkey conflict isolation and emergency registration failure;
- trigger immediately before emergency stop;
- emergency during recording start, finalization, playback start, save, and held
  input;
- stop, permission revoke, sleep/wake, last-window close, Dock Quit, `Cmd+Q`, and
  programmatic exit while input is held;
- selected-window refusal during secure-field focus, focus changes, authorization
  UI, lock/unlock, and Fast User Switching;
- permission revocation after preflight but before post, tagged event observation,
  release-state evidence, and process death around down-event issue/tracking;
- TCC reset, reinstall, development-to-Developer-ID transition, and signed update
  against each capability label;
- event-tap timeout/disable and callback queue pressure;
- app UI input exclusion and synthetic replay exclusion;
- gamepad connect, trigger, disconnect, and shutdown when supported.

### Manual release matrix

At minimum, validate:

| Dimension   | Required coverage                                                                                                          |
| ----------- | -------------------------------------------------------------------------------------------------------------------------- |
| OS          | minimum supported macOS and current macOS                                                                                  |
| CPU         | Apple Silicon; Intel before claiming Intel support                                                                         |
| Displays    | single Retina, mixed scale, external left/above, topology change                                                           |
| Permissions | fresh, denied, later granted, revoked while recording, revoked while playing, signed upgrade                               |
| Targets     | TextEdit, browser, Electron/Tauri app, multi-window app, modal sheet, protected/system surface                             |
| Lifecycle   | launch, second instance, close window, Dock Quit, `Cmd+Q`, sleep/wake, Fast User Switching, logout/shutdown where testable |
| Install     | quarantined DMG, `/Applications`, moved app, upgrade, uninstall/reinstall                                                  |

Fork the reusable native input checklist into a platform-neutral core and separate
Windows/macOS appendices. Do not report hosted CI as proof of live TCC, focus,
input, installer, or hardware behavior.

## Packaging and Distribution

Use `tauri.macos.conf.json` for macOS bundle targets and retain the current Windows
NSIS configuration in `tauri.windows.conf.json` or an equivalent merged structure.
The macOS configuration must define:

- `.app` and `.dmg` targets;
- a generated `.icns` icon;
- the chosen minimum system version;
- a stable `com.automacroclicker.desktop` bundle identifier unless product identity
  deliberately changes before the first signed build;
- minimal entitlements established by the signed spike;
- Developer ID signing through CI secrets;
- hardened runtime without unnecessary exceptions;
- notarization through App Store Connect API credentials or an app-specific
  password;
- stapling and verification of the final DMG, app bundle, nested code, and ticket.

Release verification should include `codesign --verify --deep --strict`, inspection
of the designated requirement and entitlements, `spctl --assess`, `stapler validate`,
architecture inspection, launch from a quarantined download, checksum generation,
and installation evidence from a clean standard-user profile. Exact commands belong
in the canonical [macOS distribution guide](MACOS_DISTRIBUTION.md); that guide
keeps every unexecuted live result explicitly unverified.

Do not enable App Sandbox for direct distribution unless the native acceptance suite
passes with it. Do not add broad hardened-runtime exceptions to make a failing build
work; diagnose the API, binding, and signing failure first.

## Security and Privacy Requirements

- Recordings stay local under the Tauri app-data directory as today.
- Explain Input Monitoring and Accessibility access at the point of use, including
  that these permissions can observe or control other apps.
- Never log captured key identities, typed characters, window titles, executable
  paths, or complete macro data in production telemetry or crash reports.
- Mark foreign or unsupported macros inactive before trigger registration.
- Re-triage the macOS Cargo target graph before enabling support; current security
  documentation explicitly scopes dependency triage to Windows.
- Keep release signing keys, App Store Connect credentials, certificates, and TCC
  test profiles out of the repository and artifacts.
- Treat loss of permission, target identity, focus proof, display mapping, or hotkey
  health as a fail-closed runtime condition.

## Adversarial Release Gates

A reviewer should attempt to disprove the port with at least these scenarios:

- a recycled `CGWindowID` points to an unrelated app;
- a recycled PID or relaunched process at the same path is accepted;
- the correct app but wrong window is focused;
- focus changes after validation but before event post;
- a sheet, popover, menu, overlay, or same-app window covers the pointer point;
- the user moves the mouse between move verification and click dispatch;
- display rearrangement or scale change redirects a pointer action;
- permission is revoked while a key or mouse button is held;
- emergency stop registration fails but Record or Run remains enabled;
- an ordinary hotkey or gamepad event queued before emergency stop restarts playback;
- an event tap records synthetic replay, the Stop control, or a stale session;
- event tap timeout creates an unreported gap and still finalizes;
- Windows v1 data is loaded as a Mac key/target or rewritten during an unrelated save;
- an unknown v2 payload is dropped, normalized, or made trigger-active;
- unsigned-to-signed or signed-update identity changes lose TCC permission and the
  app continues partially;
- closing the last window, Dock Quit, `Cmd+Q`, sleep, or logout skips held-input
  cleanup;
- abrupt process death leaves behavior worse than the measured and documented
  residual risk, or public claims imply that in-process cleanup can cover it;
- cleanup refuses to release because the target lost focus or permission changed;
- App Store/sandbox configuration is enabled without re-running native acceptance.

Any credible finding that can misroute input, retain a synthetic hold, restart stale
work, or corrupt unsupported data blocks release. Broad native-input, persistence,
security, and release-candidate changes must also follow the repository's
[adversarial review runbook](reviews/adversarial-review.md).

## Deferred Decisions

Record these in the implementing GitHub issue or an architecture decision when
their implementation or release gate starts, not in a duplicate roadmap:

- final schema v2 pointer, topology, and scroll representation;
- exact TCC split for the chosen focus, window inspection, recording, and posting
  implementation;
- whether the global-shortcut plugin meets emergency latency and refresh guarantees;
- whether auxiliary mouse buttons and line/pixel scroll meet parity on the minimum OS;
- whether Intel delivery is added after real-hardware acceptance.

## Definition of Done

macOS compatibility is complete only when:

- all supported macros have explicit, non-ambiguous platform semantics;
- Windows profiles and unsupported future entries are preserved without coercion;
- the reserved emergency stop is registered and health-checked before native work;
- recording and playback are mutually exclusive and stale events cannot restart work;
- every targeted action proves current process identity, exact window focus, and
  pointer destination immediately before dispatch;
- Secure Input and inactive/sleeping user sessions stop native work without
  automatic resume;
- stop, emergency, permission loss, and every orderly quit path wait for held-input
  release and report whether release state was observed or remained unverified;
- the signed native harness, manual acceptance matrix, accessibility review, and
  adversarial review pass on supported OS/CPU combinations;
- Required CI blocks regressions on both Windows and macOS;
- the delivered DMG and app are signed, hardened, notarized, stapled, and verified;
- public documentation accurately distinguishes Windows, macOS, and unsupported
  behavior without claiming background injection or unverified App Store support.
