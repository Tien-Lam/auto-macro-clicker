# macOS Phase 0 feasibility harness

This isolated harness collects the non-content evidence needed by the Phase 0
macOS compatibility gate. It is not linked into the production application and
does not make macOS a supported platform.

The harness currently proves that the pinned Rust bindings compile at the
repository MSRV boundary and can query, without prompting:

- Input Monitoring, event-posting, and Accessibility preflight state;
- registration and cleanup health for the canonical `Ctrl+Alt+Esc` emergency
  shortcut through the same `global-hotkey` runtime family used by Tauri;
- public console/login session facts; because the public dictionary does not
  expose lock state on the tested build, posting also requires the selected app,
  retained window, and destination element to remain exactly frontmost;
- the process-independent Secure Event Input state through the public Carbon SDK;
- active display IDs, Quartz bounds, pixel dimensions, and point/pixel ratios;
- public on-screen layer-zero metadata for the disposable target only; and
- the harness signature and designated requirement.

The repeatable MSRV check uses the repository's installed `mise` toolchain:

```sh
scripts/macos-phase0.sh msrv
```

Install both Rust standard-library targets once, then use the locked cross-check
to compile every harness target for the macOS 14 deployment baseline. This is
compile evidence only; it does not replace live Intel acceptance and does not
expand the Apple Silicon-only beta decision:

```sh
mise exec rust@1.88 -- rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/macos-phase0.sh cross-check
```

The same Rust crate also builds a signed disposable target with two unique
windows and two deliberately ambiguous windows that have the same title and
bounds. The target writes its PID, bundle ID, public window numbers, purposes,
and geometry as JSONL; it does not record input content.

It deliberately does not record keys, characters, complete macro data,
unrelated applications' window metadata, or evidence that would imply an input
event reached an arbitrary application.

## Run the non-prompting preflight

The script requires an Apple Development signing identity. If exactly one is
available, it is selected automatically; otherwise set
`AMC_MACOS_SIGNING_IDENTITY` to the complete identity name.

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh preflight
```

The signed app is staged below `src-tauri/target/macos-phase0/`. Evidence is
written below `test-results/macos-phase0/` unless
`AMC_MACOS_PHASE0_EVIDENCE` names a different JSONL file.

Every harness execution must go through LaunchServices (`open` on the signed
`.app` bundle). Running `Contents/MacOS/amc-macos-phase0` directly can make TCC
attribute Accessibility, Post Event, and Input Monitoring access to the invoking
terminal or automation host instead of `com.automacroclicker.phase0.harness`.
The wrapper therefore owns the LaunchServices wait process, resolves the exact
application PID, and requires a create-new Rust handshake containing the command,
executable, bundle ID, PID, and unique per-run token. It revalidates that handshake
and the current LaunchServices PID immediately before any termination signal.
Inventory workflows fail closed if the app cannot be identified or does not
write a passing evidence envelope. Every key or button down/up path installs
catchable-signal cleanup before its final dispatch boundary and rejects a normal
pass if `INT`, `TERM`, or `HUP` was consumed during dispatch. For an interrupted
F13-capable run, the wrapper queries combined-session state directly. It posts an
emergency F13-up only when this exact run's disposable target retained a marked
F13-down receipt; an unowned down state is never modified. Proven combined-session
up is mandatory before the wrapper may kill an unresponsive F13 harness or
terminate the disposable target. The wrapper will not kill an unresponsive
pointer or recorded-key run because it cannot independently infer and release
that run's possible non-F13 held input. After bounded ordinary retries, those
in-process paths retain their signal guard and live cleanup owner and continue
posting the matching release until combined-session up is observed. Final wrapper
cleanup also requires per-run evidence that no non-F13 down was issued or that its
release was observed up before stopping the target. If release cannot be proven,
both processes remain alive for recovery and that failed run cannot become
acceptance evidence.

An empty active-display inventory is never a valid saved topology. The wrapper
refuses live probes when Core Graphics exposes no active display because an
unlocked, active GUI destination cannot then be established with the public
signals used by this spike.

To prove the registered emergency shortcut delivers callbacks, run the manual
probe and press/release `Control+Option+Escape` within its 15-second window:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh emergency-probe
```

The evidence records press/release receipt, elapsed wait time, the number of
session key-down events during the window, and the interval from the latest
session key-down to callback observation. The latter is explicitly an inferred
latency measurement; a loaded manual run should also record the surrounding
event workload.

For the loaded gate, rapidly tap at least 20 ordinary keys and then press the
emergency shortcut in the same bounded window. Only an aggregate session event
count is retained—never the ordinary key identities:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh emergency-load-probe
```

## Observe real workspace lifecycle transitions

The signed lifecycle probe subscribes through `NSWorkspace.notificationCenter`,
keeps the emergency shortcut registered throughout the wait, and removes its
observer before completing. It records only the expected notification identity
and callback timing. The default waits for the screens-sleep notification:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh lifecycle-probe
```

Set `AMC_MACOS_PHASE0_LIFECYCLE_EVENT` to `session-resign`, `will-sleep`,
`screens-sleep`, or `will-power-off`. This command proves notification delivery
only; it does not by itself prove held-input cleanup, and the power-off case may
prevent evidence from being flushed on some systems.

The posting companion holds only the otherwise-unused F13 key after all selected-
window gates pass. Its workspace-notification callback posts F13-up immediately,
without target, focus, topology, or permission revalidation, and the harness then
requires combined-session state to report up. If the selected notification is not
observed, the bounded timeout still posts and verifies the release but the command
fails; timeout cleanup is not lifecycle evidence.

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh lifecycle-cleanup-probe
```

The emergency companion expects `Control+Option+Escape` while F13 is held and
passes only when the shortcut triggers unconditional F13-up and combined-session
state reports up before timeout:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh lifecycle-emergency-probe
```

## Request permissions explicitly

This is the only command that may display system permission prompts. Prompt
return values are recorded separately from the subsequent preflight state
because macOS prompts are asynchronous.

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh request-permissions
```

Granting a permission is not enough to pass Phase 0. The harness must be rerun
and the relevant preflight API must report that capability as available.

The read-only revocation monitor requires all three capabilities at baseline,
then samples the same nonprompting public preflight APIs twice per second. Toggle
off exactly one harness permission in System Settings during its bounded window;
each sample is written separately and the command succeeds only after a loss is
observed. It neither records nor posts input:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh permission-monitor
```

Re-enable the permission afterward and rerun `preflight` before any posting probe.

The opt-in held-input companion posts only F13 after the selected-window gates,
then watches the live Post Event preflight API. While F13 is held, toggle off the
harness app in **System Settings > Privacy & Security > Accessibility**, then toggle
it back on promptly. Do not change Input Monitoring; that is the separate
listen-only capability. Permission loss triggers an unconditional F13-up with no
target, focus, topology, or ordinary permission gate, and combined-session state
must report up. If revocation prevents release delivery, the harness stays alive
for a bounded re-grant window and retries cleanup after you restore Accessibility.
Catchable INT, TERM, and HUP signals and the emergency shortcut also enter this
ungated release path. Uncatchable process termination such as SIGKILL cannot run
in-process cleanup and is outside this probe's acceptance claim:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh permission-cleanup-probe
```

The permission-loss window defaults to 60 seconds and the re-grant recovery
window defaults to 120 seconds. For a slower manual run, set
`AMC_MACOS_PHASE0_PERMISSION_LOSS_TIMEOUT_SECONDS` and
`AMC_MACOS_PHASE0_PERMISSION_RESTORE_TIMEOUT_SECONDS`; each accepts 1 through
300 seconds.

Re-enable the permission after the run and rerun `preflight`. A timeout still
releases and verifies F13 for safety but deliberately fails as permission-loss
evidence.

The automated orderly-termination companion uses the same signal-aware held-key
path without changing permissions. After the target records marked F13-down, the
wrapper sends `SIGTERM` by default and requires timestamped combined-session
F13-up before the process may exit. Set
`AMC_MACOS_PHASE0_TERMINATION_SIGNAL=INT` or `HUP` to exercise the other
registered catchable termination paths; any other value is refused before target
launch:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh termination-cleanup-probe
```

After all three permissions are visibly granted, the non-prompting update probe
builds two distinct hardened executables at the same stable app path, signs both
with the same identity, requires an unchanged designated requirement, and checks
that every permission remains available after replacement:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh signed-update
```

It refuses to produce update evidence when the baseline permissions are not all
granted; it never opens a permission prompt itself.

The reinstall companion moves only the generated signed harness bundle into its
unique evidence directory, rebuilds the identical hardened artifact at the same
canonical path, and reruns non-prompting preflight. The generated bundle and
evidence directory must be disjoint and on the same filesystem so removal is an
atomic rename. Any failure after removal and before all acceptance checks finish
moves the unaccepted replacement aside and restores the removed bundle. It
requires the same signed CodeDirectory hash, bundle ID, path, designated
requirement, and all three app-owned permissions after reinstall. Whole-file
executable hashes are recorded but not treated as identity because repeated
signing may change CMS signature bytes:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh signed-reinstall
```

This measures same-user recognition after generated-bundle removal/recreation. It
does not claim clean-user, TCC-reset, `/Applications` uninstall, or Developer ID
distribution evidence.

## Measure live display topology changes

The monitor records one signed, non-prompting sample per second and succeeds only
if it observes at least two distinct public display topologies. Connect,
disconnect, or rearrange displays during its bounded 30-second window:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh display-monitor
```

Set `AMC_MACOS_PHASE0_DISPLAY_MONITOR_SECONDS` to an integer from 1 through 300
to change the window. Each sample includes a deterministic topology identity
covering display IDs, Quartz bounds, pixel dimensions, scale, and arrangement.
The identity sorts by public display ID internally rather than trusting API
enumeration order, and rejects duplicate IDs. Synthetic unit coverage proves
enumeration-order stability and sensitivity to origin, scale, and main-display
changes.
Future posting probes must supply and revalidate that identity immediately before
any pointer event.

## Inspect the disposable target

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh target
```

Close all target windows to stop it. The two overlapping ambiguous windows are
intentional: any CG/AX correlation algorithm must return no target when more
than one public candidate matches.

For a bounded, automatically terminated inventory run:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh inventory
```

With Accessibility already granted, the focus probe additionally requires a
one-to-one public CG/AX correlation, requests `AXRaise` and application
activation, then verifies both the frontmost process and the exact retained
`AXFocusedWindow` within a bounded interval. It records a refusal instead of
falling back when permission, identity, correlation, raise, or focus proof fails.

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh focus-target
```

The ambiguous windows are parent/child-coupled and made the initial active group
so their actual CG/AX frames can be tested under the current WindowManager policy.
With Accessibility granted, this command succeeds only when the public correlation
produces multiple eligible `AXStandardWindow` candidates and the focus gate
refuses before activation:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh ambiguity-refusal
```

The target also contains an empty `NSSecureTextField` fixture. This read-only probe
focuses that control, proves exact one-to-one window correlation, and then requires
the destination gate to refuse both the public Secure Event Input state and the
`AXSecureTextField` subrole. It never reads the field value and cannot post input:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh protected-refusal
```

The inventory directory contains separate target and harness JSONL. Harness
evidence includes SHA-256 digests and checked code-signing requirements for both
executables. Join the
records only when the target PID and public window IDs agree. Requested AppKit
frames are labeled as requested geometry; current CG/AX geometry must be read
again after the window server or WindowManager has applied its policy.

## Prove the non-posting Global destination gate

Global mode never focuses a saved target in production, but it still requires a
fresh destination classification before each input category. These probes use the
disposable target only as a known signed fixture; they post no input. The normal
probe requires current Post Event and Accessibility permission, complete process
identity, a unique normal focused CG/AX window, and a systemwide pointer hit owned
by that exact window. The shared point-destination check classifies keyboard and
the pointer-position categories (movement, buttons, and vertical scroll), but the
overall gate must still refuse because the tested public session dictionary does
not prove that the screen is unlocked:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh global-normal-gate
```

The protected probe focuses the fixture's empty `NSSecureTextField` and requires
Secure Event Input and/or the public secure AX subrole to refuse every category:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh global-protected-refusal
```

The overlay probe covers the normal fixture's action point with a separate signed
process. The keyboard destination classification may remain eligible because its
focused destination did not change, but the final gate and the shared point check
for pointer movement, buttons, and vertical scroll must all refuse:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh global-pointer-overlay-refusal
```

The ambiguity probe focuses one of the disposable target's identical-bounds
windows. Both focused-window and pointer correlation must refuse because there is
not exactly one eligible `AXStandardWindow` for the CG bounds:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh global-ambiguity-refusal
```

These are classification probes, not Global playback. The unavailable public
unlock signal is itself a fail-closed no-go result. Authorization UI, Fast User
Switching, live permission revocation, category-specific routing, and destination
changes at a real dispatch boundary remain separate gates.

The process identity includes PID, exact bundle ID, canonical executable path,
the saved LaunchServices launch date, and a SHA-256 captured by the launcher
before the target starts. Every live revalidation hashes the executable resolved
from the running application. The signed refusal probes independently change the
expected launch instance and executable hash:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh stale-identity

AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh hash-mismatch-refusal
```

Two process-lifetime probes cover completed transitions at the dispatch boundary;
they do not claim to reproduce a sub-instruction race or abrupt crash. The first
terminates the target orderly before revalidation and requires identity refusal
with no observed input. The second is an explicit posting probe: the target begins
orderly termination as soon as it observes the marked F13 down, while the harness
still posts key-up unconditionally and requires combined-session state to report
up. The target is not required to receive that release after it has exited:

```sh
AMC_MACOS_PHASE0=1 scripts/macos-phase0.sh process-death-before-down

AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh process-death-after-down
```

## Run the selected-window posting probe explicitly

This probe posts one otherwise-unused F13 key down/up pair only after the signed
target's exact process instance, unique public CG/AX window correlation, focused
AX element, posting permission, and an explicitly saved display topology are all
revalidated. It reserves the pending down before posting and issues the release
without repeating ordinary target, focus, topology, or permission gates. It then
queries combined-session key state for bounded release evidence. The private
event source is used to construct the marked events, but private-state queries
are intentionally avoided because the signed spike demonstrated that they can
deadlock inside SkyLight on the tested macOS build.

It has a separate posting opt-in and refuses declared or hosted CI:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh post-key-probe
```

The vertical-scroll companion moves to the verified target point, reads the
cursor back, then repeats exact-window, point-owner, session, topology,
permission, and emergency checks immediately before posting. It refuses if the
pointer is physically displaced during that sequence and does not overwrite the
new physical position. A clean run posts one marked three-line downward scroll,
conditionally restores and reads back the original cursor point, and requires the
target to bind a discrete (non-precise) delta of `-3` to the exact selected window
and global action point:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh post-scroll-probe
```

The first macOS 26.5.2 runs were correctly rejected because the active Mouse
Glide utility intercepted one constructed line event and replaced it with multiple
accelerated, reversed, continuous precise events. That proves incompatibility in
the contaminated host state, not a platform semantic no-go. The wrapper refuses
before posting when that known remapper is active, monitors for it throughout the
target/harness interval, and rechecks after the harness exits. A subsequent clean
run delivered exactly one marked discrete `-3` line event at the selected window
and global action point with zero scroll and momentum phases, and passed the
authoritative wrapper verdict. Pixel-unit and physical record/replay semantics,
plus minimum-macOS hardware coverage, remain separate evidence before vertical
scroll can enter the supported macOS category set.

Every target workflow writes `wrapper-validation.plist` beside `harness.jsonl`.
The wrapper artifact starts fail-closed and becomes `passed=true` only after
target receipt semantics and orderly target termination succeed. Treat it as the
final command verdict; `harnessValidation.passed` covers the signed Rust process,
not the shell's independent target-evidence checks.

This remains a feasibility probe, not production playback. Run it only after the
non-prompting preflight reports Post Event and Accessibility access as granted.
Down and up are issued back-to-back: no state query or fallible operation is
allowed between them. The target's marked receipt proves delivery of the down;
combined-session state is queried only after the unconditional release.

The pointer companion additionally computes a point inside the selected current
CG window, requires that point to map to exactly one current active display,
repeats identity/focus/topology validation, and requires system-wide public AX hit
testing to resolve back to the retained selected window before it issues a marked
left-button down/up pair at that point. A point outside every active display or
inside overlapping/mirrored display bounds is ambiguous and fails closed. It does
not move the cursor before those gates. Cleanup releases first and restores the
original cursor position:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh post-pointer-probe
```

A separate signed helper can place a topmost, separate-process window over that
same point. The negative probe must resolve the foreign PID and refuse without
moving the cursor or issuing mouse down; it fails if any marked click reaches the
target:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh pointer-overlay-refusal
```

The same-process focus fixture changes the target's key window after initial
proof. The final exact-window correlation, frontmost, and `AXFocusedWindow` gates
must refuse before F13-down even though PID and application identity are unchanged:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh same-process-focus-refusal
```

The same-PID exec fixture is the harder process-reuse case. The harness registers
a retained public kqueue `EVFILT_PROC` monitor for `NOTE_EXEC` and `NOTE_EXIT`,
then the disposable target replaces itself with the exact same signed binary and
path. PID, executable hash, and process start/launch observations can all remain
otherwise indistinguishable. The probe passes only when `NOTE_EXEC` is observed
and dispatch is refused before the pending-down reservation; no marked input may
reach the target. Headless unit coverage also requires `NOTE_EXIT` refusal before
a replacement instance is launched and rejects an observed PID different from
the saved selection:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh same-pid-exec-refusal
```

The signed process-relaunch fixture uses a bounded shell coordinator to request
orderly termination of the exact selected target through its app-owned stop
file, then launches the same signed bundle again through LaunchServices into a
separate evidence file. The retained monitor must observe `NOTE_EXIT` and refuse
before pending-down reservation. The wrapper independently requires a live
replacement with a different PID, launch date, and native window ID, verifies
the live executable path and saved binary hash plus the signed bundle, and
rejects any marked input in either process:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh process-relaunch-refusal
```

The window-recreation fixture closes and replaces the selected window inside the
same process with the same title and frame, then acknowledges that the new native
window ID is focused. The retained AX element and saved CG window ID must fail the
final exact-window gate before pending-down reservation; the wrapper independently
checks the old and new IDs and rejects any marked input:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh window-recreation-refusal
```

The record/replay companion creates a public listen-only session event tap and
waits for one physical key down/up pair. It stores only the native key code and
flags—never characters—then applies the same exact-window gates and marked,
immediate-release replay path. Press and release `A` when prompted:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh record-replay-probe
```

To prove the emergency shortcut cancels the listen-only recording before replay,
press and release `Control+Option+Escape` instead of a recording key. The command
requires `emergencyCancelled`, no posting object, and no marked target event:

```sh
AMC_MACOS_PHASE0=1 AMC_MACOS_PHASE0_POST=1 \
  scripts/macos-phase0.sh recording-emergency-probe
```

## Safety boundary

Only `post-key-probe`, `post-pointer-probe`, `post-scroll-probe`, the replay half of
`record-replay-probe`, `lifecycle-cleanup-probe`, `lifecycle-emergency-probe`,
`permission-cleanup-probe`, `termination-cleanup-probe`, and
`process-death-after-down` are expected to post a down event. The overlay and
same-process negative probes must refuse without any pointer move or down. Every
other command remains non-posting. The posting probes require
`AMC_MACOS_PHASE0_POST=1`, reject hosted CI, validate the disposable target's full
process identity, require emergency registration before native work, retain that
registration through dispatch and cleanup, prove the exact focused AX window
in the final gate sequence, poll emergency cancellation, and recheck public posting
and Accessibility permission at the final dispatch boundary. A combined-session
key-down epoch begins before emergency registration and is checked immediately
before dispatch, so any intervening physical key activity—including an emergency
still queued behind application events—refuses dispatch. Record/replay resets that
epoch after the intentionally recorded key pair and before its posting helper's
event pump. A channel-only emergency drain is the last operation before
reserving/posting a down; no event pump or fallible destination work follows it.
Every key/button posting helper also installs catchable `INT`, `TERM`, and `HUP`
cleanup before that boundary. A consumed signal keeps release cleanup alive and
cannot produce an ordinary passing verdict. If combined-session state does not
show the immediate release, the harness posts a second unconditional release and
checks again. An arbitrary-key or pointer path that is still unverified then
retains its live signal guard and cleanup owner and retries until combined-session
up is observed; it does not write failed evidence and exit while input may remain
held. Emergency stop is unregistered only after release cleanup.

Evidence records the registration interval, signal state, each per-dispatch gate,
the input epoch result, and a harness-level pass/error result, including shell-
requested identity and focus expectations. The shell wrapper treats the negative
posting-capable fixtures as potential input owners too. It explicitly runs cleanup
when a LaunchServices harness verdict fails, refuses `SIGKILL` for non-F13 input,
and will not stop the target without per-run evidence proving that no non-F13 down
was issued or that release was observed up. F13 fallback release requires this
run's marked down receipt, combined-session up, and immediate LaunchServices/PID
identity revalidation. File existence alone is never a pass signal.
