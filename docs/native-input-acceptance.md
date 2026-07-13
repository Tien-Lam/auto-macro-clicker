# Native Input Acceptance

This is the reusable manual acceptance checklist for Windows native input changes.

Run it when a change touches:

- Recording hooks.
- Playback or `SendInput`.
- Target window focus/discovery.
- Hotkey triggers.
- Gamepad triggers.
- Stop, discard, or cancellation behavior.

## Environment

- Windows desktop session with normal user privileges.
- Auto Macro Clicker built from the branch under test.
- Notepad or another simple text editor available as a target.
- One elevated/admin test target when validating target, focus, permission, or input failure messaging.
- A connected gamepad when validating gamepad trigger behavior.

## Checklist

- [ ] Record a short keyboard sequence and replay it globally.
- [ ] Record and replay extended keys such as right Ctrl and arrow/navigation keys, confirming left/right and navigation behavior is preserved.
- [ ] Record a short mouse click sequence and replay it globally.
- [ ] Stop a recording with Stop Rec and confirm the control click and pointer movement over Auto Macro Clicker are absent from the saved timeline.
- [ ] Start recording one macro and confirm macro selection, create/import/delete, target, timeline, trigger, and inspector edits remain disabled until recording is finalized or discarded; confirm the captured steps save only to the macro that started recording.
- [ ] Select a normal Notepad window target and confirm playback focuses it before input.
- [ ] Change the selected window's title without replacing the process and confirm playback remains allowed.
- [ ] Close the selected target, reopen the same executable, and confirm the stale saved target is refused until targets are refreshed and the new window is selected.
- [ ] Cover the recorded mouse point with another window before a targeted click or wheel action and confirm input is refused instead of being routed to the covering window.
- [ ] Move the physical mouse aggressively while a targeted click/wheel macro runs and confirm actions do not land at the displaced cursor position or another window.
- [ ] While Auto Macro Clicker is non-elevated, select or attempt to replay into a known elevated/admin target and confirm the status bar reports an actionable target, focus, or permission failure.
- [ ] Run the same macro once.
- [ ] Run the same macro with repeat count greater than one.
- [ ] Run the same macro with a duration limit.
- [ ] Pause during an active wait and for longer than the configured duration limit; confirm no input occurs while paused and both the wait and duration resume from active time rather than expiring during the pause.
- [ ] Trigger playback from a global hotkey.
- [ ] Occupy one saved macro hotkey while leaving another available; restart the app and confirm the available hotkey still fires while the unavailable combo is reported in startup/status health.
- [ ] Press a macro trigger immediately before `Ctrl+Alt+Esc` and confirm a delayed trigger event cannot restart playback after emergency stop.
- [ ] Trigger playback from a gamepad button when relevant hardware is available.
- [ ] For a device-specific gamepad trigger, restart the app and confirm the prior-session selector is unavailable until that controller is reselected.
- [ ] When two controllers are available, reconnect or restart with reversed discovery order and confirm neither controller can inherit the other's prior-session binding.
- [ ] Use the current recording stop/discard controls during recording and confirm recording stops immediately.
- [ ] Use the current playback stop control during playback and confirm playback stops immediately.
- [ ] Confirm the elevated/admin target failure message advises a concrete recovery path, such as refreshing targets, bringing the target foreground manually, using matching privileges, selecting a normal foreground target, or switching to Global target.
- [ ] Press `Ctrl+Alt+Esc` during recording and confirm recording is discarded immediately.
- [ ] Press `Ctrl+Alt+Esc` during playback and confirm playback stops immediately.
- [ ] Press `Ctrl+Alt+Esc` while Stop Rec is finalizing and confirm the result is coherent: the recording either saved before the stop or was discarded, without a hidden active recording or partial macro update.
- [ ] Press `Ctrl+Alt+Esc` while a macro key or mouse button is held and confirm no replayed key or mouse button remains held after stop.
- [ ] Close the application while a macro key or mouse button is held, then type/click normally and restart the app; confirm shutdown waited for the release and no replayed input remains held.
- [ ] Attempt to bind `Ctrl+Alt+Esc` as a macro hotkey and confirm it is rejected as reserved.
- [ ] Start a second app instance and confirm it exits without opening the macro store while the original window is shown, restored, and focused.
- [ ] Otherwise occupy `Ctrl+Alt+Esc`; confirm the app reports emergency stop unavailable and disables starting recording or playback while existing stop/discard controls remain usable.

## Emergency Stop

The default global emergency stop hotkey is `Ctrl+Alt+Esc`. It is reserved for system stop behavior and must not be bindable as a macro trigger.

## Evidence

Record the following in the linked Linear issue or PR:

- Build or commit tested.
- Windows version.
- Target application used.
- Pass/fail result for each checklist item.
- Any observed timing, focus, permission, or cleanup issues.
