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
- [ ] Record a short mouse click sequence and replay it globally.
- [ ] Select a normal Notepad window target and confirm playback focuses it before input.
- [ ] While Auto Macro Clicker is non-elevated, select or attempt to replay into a known elevated/admin target and confirm the status bar reports an actionable target, focus, or permission failure.
- [ ] Run the same macro once.
- [ ] Run the same macro with repeat count greater than one.
- [ ] Run the same macro with a duration limit.
- [ ] Trigger playback from a global hotkey.
- [ ] Trigger playback from a gamepad button when relevant hardware is available.
- [ ] Use the current recording stop/discard controls during recording and confirm recording stops immediately.
- [ ] Use the current playback stop control during playback and confirm playback stops immediately.
- [ ] Confirm the elevated/admin target failure message advises a concrete recovery path, such as refreshing targets, bringing the target foreground manually, using matching privileges, selecting a normal foreground target, or switching to Global target.

## Future Global Emergency Stop

V1 currently exposes in-app stop/discard controls. A global emergency stop hotkey is expected as a follow-up safety feature before broader release. Until that exists, do not record global emergency-stop behavior as passed; record it as not applicable for current V1 builds or link the issue/PR that implements it.

## Evidence

Record the following in the linked Linear issue or PR:

- Build or commit tested.
- Windows version.
- Target application used.
- Pass/fail result for each checklist item.
- Any observed timing, focus, permission, or cleanup issues.
