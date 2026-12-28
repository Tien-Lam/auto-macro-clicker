# Native Input Acceptance

This document separates reusable safety assertions from platform-specific live evidence. Hosted CI validates deterministic contracts and build structure; it does not prove that a real desktop accepted recording, focus, event posting, TCC changes, hardware input, or shutdown cleanup.

## Shared safety core

Run the applicable platform appendix whenever recording, playback, targeting, triggers, cancellation, or shutdown changes. Every live run must establish all of these shared properties:

- Recording and playback are mutually exclusive, and edits cannot retarget an active recording session.
- The reserved emergency shortcut wins over queued commands and stale trigger events; nothing restarts after emergency stop.
- A selected destination is revalidated and foreground focus is verified immediately before every dispatched action. Missing, recycled, ambiguous, protected, foreground-refusing targets and covered pointer destinations fail closed without switching to Global. Windows may activate a previously covered window at playback start; later focus loss does not trigger automatic refocusing.
- Stop, interruption, permission loss, session change, and shutdown cancel work before teardown is reported complete.
- Synthetic held keys and mouse buttons are released on every terminal path. Failed or unverified cleanup remains blocking and retryable.
- Unsupported or foreign stored behavior is preserved without coercion, activation, or rewrite.

For each run, record the exact clean commit, build identity, OS version/build, CPU architecture, target application, matrix case and variant, pass/fail result, evidence paths and digests, and any timing, focus, permission, or cleanup issue.

## Visual recognition checks

On a disposable desktop, capture a small opaque reference and check fixed
location, bounded-region, visible-window, and desktop scopes against a known
match and a changed/below-threshold image. Confirm overlays are included, moved
or closed windows cannot redirect target identity. On Windows, have a
script repeatedly bring another window to the front while visible-window captures
run, and confirm each capture either shows the target or fails. During playback
a window condition must stop the run without bringing the target forward; only
testing a condition from the app may do that. Minimize the target, then test a
selected-window condition from the app and run a macro whose first step has one;
confirm both judge the restored window. Confirm disconnected displays or
out-of-bounds regions produce errors. Verify Retina/standard-density and negative
display coordinates without implicit scaling. On Mac, deny Screen Recording and
confirm capture fails without a prompt; only the explicit permission action may
request it. Check a color
at a point and in an area on each display, and read a bar at several levels. A bar
with an empty color must stop the run, and never read 0%, once something in another
color covers a large part of it. Without an empty color, an empty bar must stop the run. Test continue, skip, stop, and forward branches, including repeat,
pause, and emergency stop during capture. Capture errors must never take mismatch
behavior; a condition reached while input is held must fail and release it.

Run a loop of 1,000,000 passes that is empty, one that only changes a variable, and one that
clicks without waits. Pause and resume each one, then stop it with Stop and with
`Ctrl+Alt+Esc`; each must stop at once, and the app must stay usable while it runs. Hold a key
down inside a loop and press `Ctrl+Alt+Esc`; the key must be released. Store a bar's level in a
variable and leave a loop once the variable falls below a value.

Run a macro that waits for a picture and clicks it with an offset. Show the picture
after a few seconds at a new place, and confirm that the press and release both land
there. Repeat with negative display coordinates, with the match covered by another
window, and with an offset outside the target; the last two must send no input. During
a long wait, confirm that Stop, Pause, `Ctrl+Alt+Esc` and the stop-after limit each end
the run promptly, and that the time-out outcome runs when nothing appears. Repeat with a recorded double-click,
once found and once skipped on time-out, and with a Global target and an offset past the
edge of the display, which must be refused.

Open the screen picker from a mouse step on a desktop with several displays, one
at a negative position and with different scaling. Confirm that the app hides,
both when it is maximized and when it is not, a double-click on the button, also a slow one, does
not act on the window behind the app,
the instructions, magnifier and crosshair are readable on every display, and a
picked point matches where playback then clicks. Pick a capture area for a
visual condition and confirm the reference shows exactly that area, also where the app
itself was in front of it. Pick a color for a color condition
and for both colors of a bar condition, and confirm that **Check the screen now** finds them there. Repeat with the arrow keys,
Tab and Enter only. Confirm that Esc, `Ctrl+Alt+Esc`, Alt+Tab and disconnecting a
display each close the picker without changing the step, that the app window
comes back in its earlier size (behind the other window after Alt+Tab), and that a held Enter or Esc does
nothing to the step editor. The picker must refuse to open while a macro records
or plays, and macro triggers must not start a run while it is open.

These live checks are separate from deterministic matching, storage, scheduler,
and mocked browser tests. An automated pass does not establish native-capture
acceptance or change the existing Mac native-input build gate.

## Hosted CI boundary

Required CI may compile native code, run pure and injected contract fixtures, audit the browser renderer, load the production renderer in an unsigned WKWebView bundle, and validate packaging structure. It must not request TCC access, open System Settings, post native events, move the pointer, focus third-party applications, wait for an operator, use physical hardware, or claim a live OS/CPU result.

Generate the immutable evidence inventory with:

```sh
mise exec bun@1.3.14 -- bun run test:platform:macos
```

The generated `test-results/macos-platform-qa/matrix.json` records automated/simulated coverage separately from manual/live rows. Manual rows remain `unverified`, all platform-support claims remain disabled, and a later live gate consumes the matrix without changing those results; it attaches separate receipts instead.

## Windows appendix

### Environment

- Interactive Windows desktop session with normal user privileges.
- Auto Macro Clicker built from the clean commit under test.
- Notepad or another disposable text editor target with no valuable content.
- One elevated/admin disposable target when validating focus or permission failure.
- A connected disposable gamepad only when validating gamepad behavior.

### Checklist

- [ ] Record a short keyboard sequence and replay it globally.
- [ ] Record and replay extended keys such as right Ctrl and arrow/navigation keys, confirming left/right and navigation behavior is preserved.
- [ ] Record a short mouse click sequence and replay it globally.
- [ ] Run a Type text step with accented letters, Chinese or Japanese text, an emoji and a new line into a disposable editor, with a keyboard layout that lacks them. Leave the wait after each character unset, run it ten times in Notepad, and confirm the text is exact each time. Repeat with a longer wait, and confirm that pausing, changing focus and `Ctrl+Alt+Esc` each stop the typing.
- [ ] Run a double Click step on a word and confirm it is selected. Run a Key press step such as Ctrl+Shift+Left and confirm no modifier stays held, also after `Ctrl+Alt+Esc` during a repeating key press.
- [ ] Record keyboard, short/rapid pointer movement, button, and wheel input over Auto Macro Clicker as well as a disposable external app; confirm supported inputs are present regardless of app focus or injected-event flags. The clicks and keys that end a recording from this app must not become steps; Throw away must still drop the whole recording. Replay only into a disposable destination after reviewing the captured steps.
- [ ] Start recording one macro and confirm that every change stays off until the recording is finished or thrown away, while other macros can still be viewed; confirm the captured steps save only to the macro that started recording.
- [ ] Select a normal disposable window, cover it with another window, and start playback by hotkey while the configurator is unfocused. Confirm the selected destination is brought forward before input, receives the intended sequence, and the previously foreground window receives no ordinary macro actions. This is foreground activation, not background playback.
- [ ] Minimize the selected disposable target before playback. Confirm it is restored and foregrounded before input where Windows permits; if activation or foreground verification fails, confirm no ordinary macro action is dispatched and actionable recovery is shown.
- [ ] Change focus during an initial delay, wait, or pause, then resume playback. Confirm it stops before further ordinary input without automatically refocusing or switching to Global; any synthetic held keys/buttons must still be released.
- [ ] Confirm the text near the start button distinguishes selected-window activation from Global keyboard input to the foreground window and pointer actions at recorded screen coordinates without selected-window protection in idle, running, and paused states. Selecting a different configuration while playback is active must not imply that the in-flight run changed targets.
- [ ] Change the selected window's title without replacing the process and confirm playback remains allowed.
- [ ] Close the selected target, reopen the same executable, and confirm the stale saved target is refused until targets are refreshed and the new window is selected.
- [ ] Cover the recorded mouse point with another window before a targeted click or wheel action and confirm input is refused instead of being routed to the covering window.
- [ ] Move the physical mouse aggressively while a targeted click/wheel macro runs and confirm actions do not land at the displaced cursor position or another window.
- [ ] While Auto Macro Clicker is non-elevated, select or attempt to replay into a known elevated/admin target and confirm the app reports an actionable target, focus, or permission failure.
- [ ] Run the same macro once.
- [ ] Run the same macro with repeat count greater than one.
- [ ] Run the same macro with a duration limit.
- [ ] (Windows only) Create a simple clicker with a 10 ms interval that runs until stopped, over a disposable window. Press `Ctrl+Alt+Esc` while it clicks and confirm that it stops at once and leaves no button held. Repeat with Stop.
- [ ] Run a clicker at the current pointer position while moving the mouse. Confirm that clicks follow the pointer, also when it moves slowly at a 10 ms interval, and that the run does not fail because of the movement. Run a click, scroll, click macro with this setting, move the mouse before the scroll, and confirm that the second click does not jump back. Start it from the app, go to another app by the taskbar and leave the pointer on the taskbar; confirm that nothing is clicked until the pointer leaves it. Choose a target window and start it with the Start button; confirm that it waits until the pointer is in that window instead of failing. Select a target window, move the pointer off it, and confirm that the run stops without clicking another window.
- [ ] Run a double-click clicker with a random wait and a random distance. Confirm that the application receives double-clicks, that the clicks stay within the distance, and that the pointer does not drift away while the mouse is still. Keep the mouse still for at least 5 minutes at a 10 ms interval, with a distance of 20 and of 300 pixels, because drift can begin late. Repeat with the pointer in a screen corner. With a window as the target, jump from it to another window at least 20 times during a run, with no random distance and with one larger than the jump, and confirm that the pointer is not pulled back, that the run stops, and how many presses and releases, if any, reach the other window. Repeat the case with a random distance at least 100 times.
- [ ] (Mac only) Create a clicker over a disposable window. Where the pointer is: confirm that nothing is clicked until the pointer rests over the chosen window, that clicks follow the pointer, that the pointer never jumps, and that the run ends without a click elsewhere when the pointer leaves the window or the window is covered. At a chosen spot: confirm that the clicks land there, and that a changed screen arrangement refuses them. Confirm that a right-click that opens a menu ends the run with nothing held. Confirm that a double-click selects a word in a text window, and that two clicks with a mouse move between them do not, that a number of clicks and a time limit end the run, and that `Control+Option+Escape` and Stop end a 10 ms clicker at once with no button held. Confirm that one press on Pause pauses it, also while it waits for the pointer, that Carry on brings the window back and goes on, and that 10 times a second gives about 10 clicks a second.
- [ ] Pause during an active wait and for longer than the configured duration limit; confirm no input occurs while paused and both the wait and duration resume from active time rather than expiring during the pause.
- [ ] Trigger playback from a global hotkey.
- [ ] Occupy one saved macro hotkey while leaving another available; restart the app and confirm the available hotkey still fires while the unavailable combo is reported in startup/status health.
- [ ] Press a macro trigger immediately before `Ctrl+Alt+Esc` and confirm a delayed trigger event cannot restart playback after emergency stop.
- [ ] Trigger playback from a gamepad button when relevant hardware is available.
- [ ] Use a start and stop hotkey to start and stop a macro, then press it three times quickly. Confirm that a press while playback is stopping never starts a run. Repeat the stop while the macro holds Shift, Ctrl, Alt and Win in turn, with hotkeys with and without modifiers, and start it again with a tap half a second later.
- [ ] Hold a hold-to-run hotkey, with and without modifiers, and release it while the macro holds another key. Repeat with a macro that sends the same key. Confirm that the run ends and nothing stays held.
- [ ] For each hotkey mode, keep the key down past the end of a macro that types a key, and past an emergency stop. Confirm that nothing starts again until the key is released and pressed.
- [ ] Hold a hold-to-run hotkey and save another macro. Confirm that the run ends and does not start again until the key is released and pressed.
- [ ] Hold a hold-to-run gamepad button, release it, then repeat and disconnect the gamepad instead. Confirm that each run ends.
- [ ] Run a macro whose last input is its own hotkey, once for each mode. Confirm that it does not start again. Send a start and stop hotkey in the middle of its own macro and confirm that the macro does not stop. Then end one macro with the plain start hotkey of another, with 0 ms and 80 ms before the key release, and confirm that the other macro starts after the first has finished. Confirm that it does not start if the first is stopped, or if the first sends other input after the hotkey. Let two such macros keep starting each other and confirm that one `Ctrl+Alt+Esc` stops both for good.
- [ ] Let a schedule start a macro, then let it come due during another run and during a recording. Let two schedules come due at the same time, and let the computer sleep through a daily time. Confirm that those starts are skipped and shown.
- [ ] Press `Ctrl+Alt+Esc` during a scheduled run, a toggled run and a held run. Confirm that each stops, that schedules stay paused after a restart, and that they run again only after they are allowed.
- [ ] Use Finish, and in another recording Throw away, and confirm recording stops immediately. Bring the thrown-away recording back from Files and settings.
- [ ] Come back to the app through the taskbar, with Alt+Tab and by clicking its window, and press Finish. Confirm that neither the switch nor the click became a step, and that a switch between two recorded apps did. Record in one window only and confirm that a new macro has that window chosen.
- [ ] While a run in a chosen window works, bring Auto Macro Clicker to the front. Confirm that the run waits, sends nothing and holds nothing, and goes on after you return to the chosen window. Repeat with a long wait, a stop-after limit and no chosen window. A macro that holds a key or button cannot wait: confirm that it lets go at once and that the run ends with the reason, also after a switch from the chosen window to another app. Switch to a third app instead and confirm that the run stops. While it waits, confirm that Stop, Pause and `Ctrl+Alt+Esc` each work.
- [ ] Use the current playback stop control during playback and confirm playback stops immediately.
- [ ] Confirm target/focus/permission failures advise refreshing and reselecting, manually foregrounding the intended window, matching privileges with a normal target, or uncovering/reviewing pointer coordinates as appropriate. They must not recommend Global as a bypass of selected-target protection.
- [ ] Hold a key or drag while a recording reaches the 10,000 step limit. Confirm the reason is shown, finishing saves the captured steps, the draft ends with a release for everything held, and replay leaves nothing held.
- [ ] Refresh targets with a minimized window, a covered window, a suspended Store app and a window on another virtual desktop. Confirm the first two are listed and the others, this app and the desktop are not.
- [ ] Press `Ctrl+Alt+Esc` during recording and confirm that it stops immediately, that the recorded steps are kept with an offer to throw them away, and that the stop keys are not among them.
- [ ] Press `Ctrl+Alt+Esc` during playback and confirm playback stops immediately.
- [ ] Press `Ctrl+Alt+Esc` while Finish is still saving the recording and confirm the result is coherent: the recording was kept or can still be kept, without a hidden active recording or partial macro update.
- [ ] Press `Ctrl+Alt+Esc` while a macro holds Shift, while it holds the Windows key, and while it keeps tapping Ctrl and Alt. Confirm playback stops each time. Hold the shortcut for two seconds and confirm only one emergency stop is reported.
- [ ] Press `Ctrl+Alt+Esc` while a macro key or mouse button is held and confirm no replayed key or mouse button remains held after stop.
- [ ] Close the application while a macro key or mouse button is held, then type/click normally and restart the app; confirm shutdown waited for the release and no replayed input remains held.
- [ ] Attempt to bind `Ctrl+Alt+Esc` as a macro hotkey and confirm it is rejected as reserved.
- [ ] Start a second app instance and confirm it exits without opening the macro store while the original window is shown, restored, and focused.
- [ ] Otherwise occupy `Ctrl+Alt+Esc`; confirm the app reports emergency stop unavailable and disables starting recording or playback while existing stop/discard controls remain usable.

The canonical Windows emergency identity is `Ctrl+Alt+Esc`; it must never be bindable as a macro trigger.

### Windows harness

Run only in a disposable interactive Windows profile where focus and pointer changes are acceptable:

```powershell
$env:AMC_NATIVE_INTEGRATION = '1'
mise exec rust@1.88.0 -- cargo test --manifest-path src-tauri/Cargo.toml --features native-test-harness --test windows_native_input -- --ignored --test-threads=1
Remove-Item Env:\AMC_NATIVE_INTEGRATION
```

Afterward, close disposable targets, verify normal typing/clicking, remove the environment variable, and retain the test log with the commit and host metadata.

## macOS appendix

### Safe environment and identity

- Use a disposable local macOS account in an unlocked GUI session. Never use a target containing valuable text or controls.
- Use TextEdit with a new unsaved empty document, or the repository's isolated test target, as the only posting destination.
- Start from a clean reviewed commit. Build the exact harness executable once, sign it with the reviewed certificate-backed identity, and do not rebuild after granting TCC access.
- Record macOS product/build version, Apple Silicon or Intel architecture, application bundle identifier, signing identifier, team identifier, designated-requirement digest, executable digest, and source/matrix digests.
- Treat a moved, rebuilt, re-signed, quarantined, or differently installed app as a different TCC/installer identity and rerun the applicable cases.

The displayed emergency shortcut is `Control+Option+Escape`; IPC and stored identity remain canonically `Ctrl+Alt+Esc`.

### TCC and capability states

- [ ] From fresh, denied, granted, and revoked Input Monitoring states, confirm nonprompting preflight reports the authoritative state and only an explicit Record action may request access.
- [ ] From fresh, denied, granted, and revoked Accessibility states, confirm only an explicit Run/target-remediation action may request access or open the correct Privacy & Security pane.
- [ ] Confirm denial leaves editing, import, and export available while Record/Run remain fail-closed.
- [ ] Confirm request-pending, restart-required, backend-error, and cleanup-unverified states remain distinct and announced without moving focus.
- [ ] Activate and clear Secure Input using a disposable system surface; confirm active or indeterminate state stops native work and never auto-restarts it.

### CG/AX target identity and focus

- [ ] Confirm discovery exposes only opaque renderer IDs and permitted labels; raw CGWindowID/PID/path identity stays in Rust.
- [ ] Exercise stale window ID, recycled ID/PID, relaunch, same-PID exec, window recreation, wrong same-app window, identical candidates, title change, modal sheet/popover/menu, focus refusal, foreign overlay, and protected-system-surface cases.
- [ ] After application restart or GUI-session transition, confirm the saved target requires explicit reselection.
- [ ] Immediately before each post, confirm CG/AX identity, exact focused window, pointer ownership, cancellation generation, permission, Secure Input, session, and display topology are revalidated.
- [ ] Confirm every failure is explicit and never falls back to Global input.

### Session, lifecycle, and displays

- [ ] Exercise session resign/return, screen sleep/wake, system sleep/wake, Fast User Switching, lock/unlock, and orderly quit.
- [ ] Confirm each unsafe transition advances the stop generation, cancels capture/playback, invalidates selection, and releases held input before completion.
- [ ] Exercise single Retina, mixed-scale, external-left, external-above, display disconnect/reconnect, and topology change during a pointer sequence.
- [ ] Confirm recorded Quartz global points retain their topology fingerprint and mismatched topology refuses playback.
- [ ] Run minimum-supported and current macOS on each claimed CPU architecture. Until every required variant has a receipt, the corresponding support claim stays disabled.

### Signed observer commands

First run the noninteractive contracts; these do not grant live acceptance:

```sh
mise exec rust@1.88.0 -- cargo test --locked --manifest-path src-tauri/Cargo.toml --features native-test-harness --test macos_native_input
mise exec rust@1.88.0 -- cargo test --locked --manifest-path src-tauri/Cargo.toml --features native-test-harness --test macos_emergency_recording
mise exec rust@1.88.0 -- cargo test --locked --manifest-path src-tauri/Cargo.toml --features native-test-harness --test macos_playback_cleanup
```

For one reviewed target-safety matrix case, use an explicit case and optional required variant:

```sh
AMC_NATIVE_INTEGRATION=1 \
AMC_MACOS_ACCEPTANCE_CASE=protected-system-surface \
AMC_MACOS_ACCEPTANCE_EVIDENCE_DIR=test-results/macos-target-safety \
mise exec rust@1.88.0 -- cargo test --manifest-path src-tauri/Cargo.toml \
  --features native-test-harness --test macos_native_input \
  signed_gui_target_safety_case -- --ignored --exact --test-threads=1
```

Set `AMC_MACOS_ACCEPTANCE_VARIANT` when the selected matrix case declares variants. A case with `postsInput: true` additionally requires `AMC_MACOS_PHASE0_POST=1`. Never set posting opt-in until the disposable target is selected and all other applications are closed. Hosted CI refuses live execution.

The recording and playback observers similarly require `AMC_NATIVE_INTEGRATION=1`, an exact matrix case (`AMC_MACOS_PHASE4_CASE` or `AMC_MACOS_PHASE5_CASE`), an explicit receipt path, and the pinned `AMC_MACOS_SIGNING_IDENTIFIER`, `AMC_MACOS_TEAM_IDENTIFIER`, and `AMC_MACOS_DESIGNATED_REQUIREMENT_SHA256` values required by the runner. Read the selected matrix entry and ignored-test guard before setting them.

### Evidence and cleanup

Expected live evidence is a sanitized machine-readable receipt plus adjacent observer logs/plists whose relative paths and SHA-256 digests match the receipt. It must identify the exact clean commit, compiled safety-source set, matrix, runner executable, signing requirement, OS/build, and architecture. Copy the receipt digest into review evidence; a receipt's adjacent `.sha256` file is only an integrity check, not an independent trust anchor.

After every case:

1. Stop the harness and application through their bounded shutdown paths.
2. Verify ordinary typing and clicking to prove no synthetic input remains held.
3. Close and discard the disposable target document.
4. Remove all `AMC_*` opt-in variables from the shell.
5. Revoke temporary TCC grants for the disposable identity when the matrix no longer needs them.
6. Verify the working tree is still clean and archive receipts outside generated build directories.

Physical gamepads, actual prompts, live TCC/System Settings behavior, VoiceOver, human visual review, and real session/display transitions are always manual evidence; automated compilation or fixtures cannot mark them passed.
