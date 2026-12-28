# Macro Schema

Macro JSON uses `schemaVersion` for compatibility. The current version is `1`.

Schema version 2 platform contracts and strict inactive storage are defined
below, but the storage-activated editable/runtime schema remains version 1.
On a Mac, local Mac v2 profiles can also be edited as validated drafts, saved in
place, renamed, and deleted. Before the first valid v2 entry
can change the store, the backend protects the exact pre-upgrade file.

## Visual-condition companion data

Visual conditions do not add fields to version-1 or version-2 macro profiles.
They live in `visual-conditions.json`, a strict companion store keyed
by platform and macro ID. Each condition attaches to a stable timeline step ID.
Ordinary macro JSON export remains unchanged. A complete macro bundle transfers
saved visual conditions with their macro profiles; the separate condition export
is still available for explicitly importing/saving conditions against a destination
macro. If ordinary macro import regenerates step IDs, a separately imported condition bundle opens as an
unsaved repair draft: retarget each attachment and branch destination before
saving. Missing or disabled attachments block playback until repaired. Only
forward branches to enabled steps are accepted. Conditions are reevaluated on
every run, before the attached action, after its configured delay.
Deleting a macro also deletes its saved conditions, unless the pre-v2 backup could
restore that macro or the entry cannot be read by this version.
Pausing during evaluation invalidates the match and aborts that run; it cannot
be reused after resume. A `variable` or `chance` rule without `wait` looks at nothing that can
change, so pausing there only pauses. Start a new run to evaluate the current screen again.
The renderer saves the steps and their conditions together, so conditions never point
at steps that are not saved yet. The editor for Mac macros still keeps condition drafts
until its explicit **Save checks** action. Session recovery after a restart is described
[below](#unsaved-session-recovery) and never authorizes native work. Preview commands carry the caller's emergency
generation; stale commands and operations interrupted by shutdown are cancelled.

Each entry has its own version. In version 1, which 1.1.0 writes, every rule is an
image rule with its fields beside `id`. In version 2 each rule has a `detector`
object instead, whose `kind` decides its other fields:

| `kind` | Fields | Matches when |
| --- | --- | --- |
| `image` | `scope`, `reference`, `thresholdPercent` | the picture is found in the scope |
| `chance` | `percent` (1–100) | a new random draw falls within that percentage |
| `variable` | `name`, `comparison`, `value` | the variable compares that way with the value |
| `pixel` | `scope`, `color`, `tolerance` | a visible pixel in the scope is within the tolerance of the color |
| `bar` | `scope`, `direction`, `color`, optional `emptyColor`, `tolerance`, `comparison`, `percent` | the filled percentage is `atLeast` or `atMost` the given one |
| `text` | `scope`, `text`, `wholeWords` | the words are read in the scope |
| `number` | `scope`, optional `position`, `decimalMark`, `comparison`, `value` | the number compares with `value` as asked |

Colors are written as `#rrggbb` in lowercase. A tolerance from 0–255 is the most
that red, green and blue may each differ. A `pixel` location scope is one point, so
it is always 1 × 1; the match is the first qualifying pixel, row by row. Wider scopes include
this app when it is visible there.

A `bar` scope is always a region that covers the inside of the bar. `direction`
(`right`, `left`, `up` or `down`) is the way the filled part grows. A line across the
bar counts as filled or empty when at least half of it has that color, and the
percentage is where the filled part ends, as a whole number. Rounding never
gives 0% or 100%, and a bar with any filled line never reads 0%. A bar is unreadable, never
0%, when over 10% of its lines do not fit one filled part followed by one empty
part, or when part of it is not on a display. Without `emptyColor` any other color
counts as empty, so a bar with no fill at its start is unreadable, and a cover
over the bar goes unnoticed and can make the level read too low. With `emptyColor`, a bar
showing that color from its start reads 0%, and a cover in any other color is
unreadable once it hides more than that 10%. A cover in the empty color cannot be told from an empty bar. The two
colors must differ, and a pixel within reach of both belongs to the nearer one.

Text is read on the PC and only on Windows; a macOS entry with either kind is
refused. The match is the rectangle around the words or the number, in desktop
pixels.

`text` holds 1–200 English letters, digits and common symbols on one line, and
its scope is never a location. Letter case, spaces and the kind of quote or dash
make no difference, and the words must be on one line. With `wholeWords`, `full` does not
match `fullness`. Words that the reader misses count as not found, so very small text, or
small text beside much larger text, can select the mismatch outcome.

A `number` scope is always a region, of up to about 1920 × 1080 pixels. `position` (1–99, from the top left) picks one
of several numbers; without it the area must show exactly one. `decimalMark` is `point` or `comma`, and `comparison` is
`above`, `atLeast`, `equal`, `atMost` or `below`. `value` is between −10¹⁵ and 10¹⁵. The
number is read at two sizes, and is unreadable, never a mismatch, when the two
differ or when it is missing, split or doubtful. A misread that looks the same
at both sizes is not noticed; this is most likely with text of 13 pixels or less.
Zeros with a slash or dot, as in Consolas, are cleaned before reading, but are
still refused or misread more often than plain ones.

An entry, condition export, bundle entry or unsaved recovery draft that uses only
image rules is still written as version 1, so 1.1.0 can read it. Anything else is written as version 2,
which 1.1.0 refuses and keeps unchanged. The same goes for a rule with one of the
optional fields below. A recovery snapshot is read as a whole,
so one version 2 draft makes 1.1.0 refuse, and keep, the entire snapshot. Both versions are read. Mixed fields and
unknown kinds are refused. A check that cannot tell, such as unreadable text, stops
the run with an error. It never selects the match or mismatch outcome.

Three optional fields say what a rule does with its answer. They are left out when unset:

| Field | Contents | Meaning |
| --- | --- | --- |
| `wait` | `until` (`match` or `noMatch`), `timeoutMs`, `intervalMs`, `onTimeout` | check again until the wanted answer |
| `matchPosition` | `offsetX`, `offsetY` (−32767 to 32767) | use the centre of the match plus this offset for the attached action |
| `storeAs` | a variable name | keep what the check read, whatever the outcome |

A wait checks at once, then `intervalMs` (50 or more) after each check ends, and one
last time when `timeoutMs` (at most 24 hours) is reached. `onTimeout` is an outcome of
its own. The outcome that a wait never takes, `onMismatch` for `match` and `onMatch` for
`noMatch`, must be `stop`. A `text` rule can overlook words for a moment, so its wait for `noMatch` needs
two checks in a row without them; the second can come just after the time limit. A check that cannot tell does not end a wait, because the thing
to read may not be there yet, but a wait whose last check could not tell stops the run
with an error. A check under way at the time limit still counts, and reading text can take
several seconds. A capture failure, a reading that takes over 10 seconds, pausing, stopping, the emergency stop and the macro's
time limit all end a wait and the run.

`matchPosition` needs a kind that reports a place (`image`: the found picture, `pixel`: the
first qualifying pixel, `bar`: the whole bar area, `text`: the first place where the words
are found, `number`: the number that is compared; both are estimated when only part of a joined word
matches, such as `Decline` in `Accept/Decline`), an attached pointer move, button press,
click or wheel step, and the Windows platform. It cannot run together with
`useCurrentPosition`, and `randomRadiusPx` counts from the matched place. Only a match may continue, so any other
outcome that continues is refused, as is waiting for `noMatch`. After such a button
press, the rest of the click uses the same place: every pointer action until that button
is released, and a double-click's next press: the same button within 500 ms by the macro's
timings, staying within 4 pixels of the recorded position. A place that is not on any display is
refused. On Windows, when a rule with either field skips a button press, that same rest of the click
is skipped too. In other rules `skip` leaves out only the attached action, as in 1.1.0, so the release
is still sent; `skipClick` leaves out the rest of the click with any rule. The
target window and the place are checked immediately before each action.

`storeAs` needs a kind that reads something: `pixel` keeps the color as text, `text` keeps
the words that were read, at most 200 characters, and `bar` and `number` keep a
number. A number beyond ±1,000,000,000 cannot be kept and stops the run with an error. When a check ends without a reading, the variable
loses its value, so a later step cannot act on an old one. A stored value stays through a pause, even
when the screen has changed since; check the screen again before an action that depends on it.

A `variable` rule has a `comparison` of `equal`, `notEqual`, `above`, `atLeast`, `below`,
`atMost` or `contains`. Text compares exactly, including upper and lower case. A variable
without a value, or one that holds text where `value` is a number or the reverse, cannot
be compared and stops the run with an error. A `variable` rule cannot have `wait`. An
enabled step or rule must set the variable, or the macro does not start.

The outcome `exitLoop` goes on after the innermost loop around the attached step. On a loop
end this makes the loop repeat until the condition matches. Skipping a loop start skips the
whole loop, and skipping a loop end does not go back. A branch may leave loops, but may not
lead into one from outside; the loop start itself is allowed.

The outcome `skipClick` skips a button press with the rest of its click, as described for
`matchPosition`. On any other step it is the same as `skip`. `storeAs`, `variable`, `exitLoop` and
`skipClick` are version 2 only and need the Windows platform. 1.3.0 and older refuse `skipClick`.

An image rule contains one opaque RGBA reference (base64, at most 262,144 pixels),
a similarity threshold from 1–100 and a search scope. Every rule has match and
mismatch outcomes.
Scopes are a fixed location, bounded region, selected visible window, or visible
desktop. Outcomes are continue, stop, skip the attached action, or jump forward.
Similarity is `100 × (1 − mean absolute RGB difference / 255)`, without scaling
or color-invariant recognition. A search matches when any translation qualifies.
Its place and similarity are the best among the translations that overlap the first
qualifying one, row by row, so an equally good or better picture elsewhere is not
considered. For very large pictures at a low threshold this last step may stop early
at the best place so far. A negative result does not claim a best score.
Search work and capture memory are bounded; exhausting a bound is an error.

Native capture uses visible desktop pixels, including occlusion. Mac capture
requires macOS 14+ and explicit Screen Recording access, with one output pixel
per Quartz screen point; Windows uses virtual-desktop pixels. Cursor pixels are
excluded on Mac. Windows window search uses visible DWM frame bounds clipped to
the connected displays, excluding invisible resize borders and offscreen pixels.
Capture failures, stale window identities, permission loss,
timeouts, and cancellation abort evaluation; they never select mismatch behavior.
Conditions cannot run while a synthetic key or button is held. Existing target
revalidation and focus-before-input remain authoritative after recognition.

Unsupported companion versions/entries are preserved, not coerced or overwritten.
An affected macro is blocked rather than silently running without its conditions.
Deleting or editing macro steps does not rewrite companion entries automatically.

## Complete macro bundles

The complete-bundle format is separate from ordinary macro JSON:

```json
{
  "format": "auto-macro-clicker-bundle",
  "bundleVersion": 1,
  "entries": [
    {
      "entryId": "portable-entry-id",
      "macro": { "schemaVersion": 1 },
      "visualConditions": { "schemaVersion": 1 },
      "metadata": { "tags": ["Work"], "favorite": true }
    }
  ]
}
```

The abbreviated macro and condition objects above must contain their complete
strict contracts in a real file. Every entry requires a condition plan, including
an empty plan when there are no saved guards. Metadata is optional. Bundles are
limited to 32 MiB, 128 entries, and 10,000 steps per macro. Unknown fields, duplicate
JSON fields, unsupported behavior, invalid references, and missing condition
attachments are errors. Validation covers the whole file, including entries not
selected for import. Arbitrary unsupported stored profiles stay outside bundles;
**Export raw data** remains their byte-preserving recovery path.

Import previews expose identity/name conflicts before an explicit selection.
Imports always create new copies: macro, step, and condition IDs are regenerated,
and guard attachments and forward branches are remapped together. Existing
profiles are not overwritten. Triggers become Manual, schema-v2 profiles remain
inactive, and window targets keep their mode but require fresh selection before
native use. Importing does not grant permissions or start native work.

The backend journals the exact previous macro and companion files before
publishing guards and then macro copies. An interrupted transaction is rolled
back before startup loads either store. Unfinished or unreadable journals block
mutation instead of accepting an uncertain partial import. The protected pre-v2
backup remains independent and is not overwritten by bundle recovery. Optional
organization is applied to this device only when selected in the UI; a renderer
storage failure is reported as session-only organization, not a failed native
macro/guard transaction.

## Unsaved session recovery

Recovery snapshots are versioned, bounded device-local renderer data, not macro
store entries. Restore and Discard are explicit. Restored changes to a Windows macro
are saved like any other change; restored local Mac drafts remain unsaved. Restoring
never restores native target authorization or resumes an input session. Source revisions and saved companion plans are checked first.
Changed or missing sources produce detached export-only recovery rather than
overwriting the current store. Invalid, corrupt, or future recovery data is
preserved with a visible warning; new drafts remain session-only in that case.
Recovery storage failures likewise require keeping the session open or exporting
drafts. Already saved timeline edits do not depend on this cache.

## Version 1

Version 1 stores:

- macro identity and display name
- target mode, including durable executable-path and process-start identity for selected windows
- trigger settings
- playback configuration
- input timeline steps
- notes
- created and updated timestamps as RFC 3339 text; an entry with any other form is kept but not loaded

### Typing, click and key press steps

These steps were added after 1.1.0 and keep `schemaVersion: 1`. A macro without
them is still written in the 1.1.0 form. Version 1.1.0 keeps a stored macro that
has one, but does not load it, and refuses to import it.

```json
{ "type": "typeText", "id": "a", "enabled": true, "delayMs": 0, "text": "Hello", "charDelayMs": 20 }
{ "type": "click", "id": "b", "enabled": true, "delayMs": 0, "button": "left", "clicks": 2, "x": 40, "y": 60 }
{ "type": "keyPress", "id": "c", "enabled": true, "delayMs": 0, "vk": 83, "scanCode": 0, "extended": false, "label": "S", "modifiers": ["ctrl"] }
```

- `text` has 1 to 10,000 characters. A line feed presses Enter and a tab presses
  Tab; any other control character is refused.
- `charDelayMs` is the wait after each character, including the last. It is
  optional and left out when unset, which means 50 ms. Shorter waits, down to
  `0`, are accepted, but some apps then lose or repeat characters. Fixed timing
  does not replace this wait.
- `clicks` is `1` or `2`.
- `modifiers` lists `ctrl`, `shift`, `alt` and `win` in the order they go down,
  each at most once. Playback uses the left keys. A modifier that an earlier step
  already holds is not pressed again and stays held afterwards.
- `Ctrl+Alt+Esc` is refused, also with more modifiers.
- Every other field is required, and unknown fields are refused. An import does
  not correct a value; it only gives each step a new `id`.

Playback splits each step into single inputs. Every input gets its own target
check, stop check and held-input tracking. A character is pressed and released in
one call. Pausing and the stop-after limit take effect between characters, not
between the inputs of one click or key press.

### Loops and variables

These steps were added after 1.1.0 under the same rules as the steps above, and send no input.

```json
{ "type": "loopStart", "id": "a", "enabled": true, "delayMs": 0, "count": 10 }
{ "type": "setVariable", "id": "b", "enabled": true, "delayMs": 0, "name": "lives", "change": { "kind": "set", "value": 3 } }
{ "type": "setVariable", "id": "c", "enabled": true, "delayMs": 0, "name": "lives", "change": { "kind": "add", "amount": -1 } }
{ "type": "loopEnd", "id": "d", "enabled": true, "delayMs": 0 }
```

- A `loopEnd` belongs to the nearest open `loopStart` before it, so loops nest and cannot
  overlap. A macro with a start or end that has no partner is refused, even when it is disabled.
- `count` is the number of passes, from 1 to 1,000,000. It is also the limit of a loop that a
  condition can leave. When the limit is reached, playback goes on after the loop.
- A loop repeats only when its start and end are both enabled. Otherwise its steps run once.
- The start's `delayMs` runs once and the end's in every pass. Fixed timing does not apply to
  loop and variable steps. Playback waits at least 1 ms between two passes, so a loop without
  waits still pauses, stops and answers the emergency stop.
- A condition on a `loopStart` is checked once, before the first pass.
- A value is a number or text. Numbers are between -1,000,000,000 and 1,000,000,000 with at most
  6 decimals; text has at most 10,000 characters. A name has 1 to 40 characters, no spaces
  around it, and is case-sensitive.
- `add` to a variable without a value counts from 0. Adding to text, or past the limit, stops
  the run with an error.
- Variables start without values each time the macro starts, and carry over between its
  repeats. They are never saved, run as code or used as a file path.

## Import Rules

- Missing `schemaVersion` is treated as legacy version 1 and normalized before saving.
- `schemaVersion: 1` is accepted and normalized before saving.
- Versions newer than the app supports are rejected with a user-visible import error.
- Imported editable schema-version 1 macros always receive a new local `id`,
  `createdAt`, and `updatedAt`.
- Imported editable schema-version 1 steps always receive new local step IDs.
- A JSON list, as written by **Export raw data**, is imported one entry at a time. An
  entry with missing, unknown or duplicate fields is refused and reported by name
  without blocking the others. Editable copies get a Manual trigger, and the list
  carries no visual conditions; use a complete macro bundle to keep them.
- Legacy snake_case spellings of step and window-target fields, such as
  `delay_ms`, keep their values.
- Missing optional sections are filled with schema-version 1 defaults.
- Imported or previously stored window targets without durable identity remain readable but are refused for replay until the user refreshes targets and reselects the intended window. This prevents stale HWND/PID reuse from redirecting input.
- Numeric fields are bounded before save. Integer fields with Rust sizes smaller than JavaScript's safe integer range use the Rust bounds; `u64`-backed millisecond fields are capped at JavaScript's `Number.MAX_SAFE_INTEGER` for JSON precision safety. Imported `scanCode` values outside the Windows `u16` range are rejected instead of clamped to a potentially unrelated key.
- Unsupported step types are rejected instead of silently dropped.
- Unknown target kinds, trigger kinds, and mouse button names are rejected instead of being coerced to Global, Manual, or left-click behavior.
- Empty or unsupported hotkey and gamepad bindings are rejected instead of being saved as dead triggers.
- Hotkey and gamepad triggers accept an optional `mode`: `toggle` starts and
  stops the macro, `hold` runs it while the key or button is held. The field is
  left out for a trigger that only starts the macro. Any other value, including
  `null` and `start`, is rejected.
- A `schedule` trigger carries one `schedule` object: `{ "kind": "every",
  "intervalMs": 60000 }` from 1,000 to 86,400,000, or `{ "kind": "daily", "time":
  "09:30" }` with a local 24-hour time. Importing a macro file replaces it with a
  Manual trigger, because a file must not start sending input by itself.
- Version 1.1.0 keeps macros with a `mode` or a schedule as unsupported raw
  entries and does not load them. Schema version 2 does not define either.
- Supported gamepad button values are trimmed and canonicalized before native registration and dispatch.
- Schema version 1 supports gamepad buttons from any connected controller and writes `device: null`. Imported or previously stored non-null device selectors remain readable but inactive because gilrs IDs are not durable hardware identities; selecting the Gamepad mode or a button replaces the legacy selector without silently broadening it on load.
- Native trigger events carry the registration revision that observed them. Playback rejects an event if trigger registration was refreshed, suspended, or failed before the command executes.
- Toggle, hold and scheduled trigger events also carry a run ID. Playback starts only while that run is still wanted: a release, a second press, or a delay of more than five seconds for a toggle or schedule ends it first.
- A safety stop pauses schedules and records that in `schedules-paused` next to `macros.json`. Only the user's explicit permission removes the pause.
- Native recording preview events carry an opaque capture-session ID. The frontend accepts only events for the active session, so delayed events cannot cross recording boundaries.
- Keyboard steps store the Windows extended-key bit separately from the scan code; legacy keys without this field default to non-extended.

These rules keep exports forward-compatible without letting unknown future data mutate the local macro store.

## Numeric Bounds

- `vk`: `0` to `65535`
- `scanCode`: `0` to `65535`
- `processId`, `repeatCount`: `0` to `4294967295`
- `charDelayMs`: `0` to `Number.MAX_SAFE_INTEGER`
- mouse `x`, `y`, and wheel `delta`: `-2147483648` to `2147483647`
- `randomRadiusPx`: `0` to `1000`
- `hwnd`, `delayMs`, `durationMs`, `initialDelayMs`, `repeatDelayMs`, `fixedStepDelayMs`, and `randomDelayMs`: `0` to `Number.MAX_SAFE_INTEGER`

## Timing Rules

- `delayMs` means “wait before this action.” In recorded timing it preserves the interval captured before the action; fixed timing replaces it with `fixedStepDelayMs`.
- A key or mouse button remains held from its down action until the matching up action. The waits and actions between those two steps determine the hold time.
- Wait steps use only `durationMs`. Their legacy `delayMs` field is retained as zero for schema-version 1 compatibility and is not added to playback.
- `initialDelayMs` runs once before playback. `repeatDelayMs` runs only between complete runs.
- `repeatCount` is always an explicit count of at least one. Missing or legacy null/zero values run once.
- Optional playback `durationMs` is a hard active-time limit after the initial delay. It includes action waits, Wait steps, and repeat delays, but excludes paused time. A missing or zero value means no limit.

## Optional Run Settings

Version-1 `playback` can also hold these fields. The app leaves out each one that
is off (`false`, zero or missing), so a macro that uses none of them keeps the
exact form that version 1.1.0 wrote. Version 1.1.0 keeps a macro that does use
one as an unsupported entry. Schema version 2 has only the first two, with
[Mac rules for the pointer](#strict-version-2-import-boundary).

- `runUntilStopped`: repeat with no end. `repeatCount` stays in the file but is
  not used. `durationMs` still ends the run. `repeatDelayMs` must be at least 10.
  It is a wait between runs, and the checks before each input add time, so short
  intervals run slower than the number suggests.
- `useCurrentPosition`: button and wheel steps act where the pointer is, not at
  their `x` and `y`. They are sent without a position, so without a random
  distance the app never moves the pointer. As with a real mouse, a release goes
  where the pointer is, even if the user moved it after the press. The click is
  then a small drag, which can move or select something in the target. A selected
  target is checked at the pointer just before each input, and the run stops when
  the pointer is off it. A button that is down is then released where the pointer
  is, which can be another window. If the pointer jumps to another window in the
  instant after a check, or if Windows reports the jump late, one press can go
  there too, followed by its release.
  Enabled `mouseMove` steps cannot run together with this setting.
- `randomDelayMs`: the longest random extra wait, drawn again before each new key
  or button press. There is none before a release, while any input is held, or
  before the next press of a double-click. A `typeText`, `keyPress` or `click` step
  gets at most one, before the step. The extra wait counts as active time.
- `randomRadiusPx`: the furthest that a click can land from its position, drawn
  again for each click. A press, its release and any drag between them use the
  same offset, and so do the presses of a double-click. Other moves and wheel
  steps stay exact. With `useCurrentPosition` the pointer is still off by the last
  distance when the user moves it, so the next click can land up to twice the
  distance from where the user leaves it. This does not add up. Touch, a pen,
  remote desktop or another program can set an exact position instead of moving
  the pointer from where it is. The clicks are then centred up to the distance
  away from that position, until the pointer moves again.
  The app moves the pointer right before each such press. A jump by touch, pen or
  another program at that moment can occasionally be undone while clicking goes
  on at the old place. Moving the pointer off the target again or pressing
  `Ctrl+Alt+Esc` ends the run.

Presses of the same button count as one double-click when they are in the same
run and the same pass of a loop, at most 500 ms apart and at most 4 pixels apart. A third press starts a new
click.

Values outside these limits are refused on save, import and playback. Settings
that do not fit the enabled steps are refused when playback starts. Target checks
use the final position, so a random position outside a selected window stops the
run.

## Stored Unsupported Versions

If the local `macros.json` file already contains a macro with an unsupported explicit `schemaVersion`, the app keeps that raw entry out of the editable macro list and writes it back unchanged on the next save. This applies to future versions and invalid older versions such as `0`. Compatible macros still load normally. This avoids startup failure, trigger registration from unsupported data, and silent data loss.

Malformed current-version entries are also preserved raw without preventing other valid macros from loading. This includes keyboard scan codes above the Windows `u16` range: the app keeps the original JSON but does not load or replay that macro, avoiding silent key substitution or data loss when another valid macro is saved.

Stored profiles are classified against the host before they enter the editable or
triggerable list. Schema version 1 is Windows-native, so a macOS build preserves
v1 profiles raw and inactive and refuses to save a v1 profile. It never fills a
missing platform from the macOS host. Version 2 remains inactive on every host
until migration and renderer activation explicitly make it current.

Known stored objects are strict at every profile, target, trigger, playback, and
step boundary. An unknown nested field or discriminator makes the whole stored
profile unsupported; the app does not deserialize the known subset and later
drop the unknown data. Saving, partially editing, or deleting a supported sibling
retains the unsupported profile's original JSON values, including nested values.
Opening the store alone never rewrites or normalizes the file. Import validation
remains a separate strict boundary and must reject unsupported behavior without
mutating the store.

Known foreign Windows-v1 entries are listed read-only on a Mac. Their page
receives a validated canonical view (including known legacy aliases/defaults),
while exporting one still returns the retained raw JSON. They are never loaded
into the active editor or native trigger/runtime list. Complete bundle export can
transfer them using an explicit current v1 contract without rewriting the source.

The **Export raw data** action is the recovery path for arbitrary inactive entries. It asks the
backend to serialize the complete ordered store rather than rebuilding an export
from the editable list. Unsupported entries are emitted from retained raw JSON
fragments, preserving numeric lexemes even when they are outside the integer or
floating-point domains understood by the current application.

A stored entry that passes the complete strict schema-v2 validator is also shown
in the library through display-only metadata: name, ID, schema, platform, and the
reason it is inactive. Foreign-platform profiles remain read-only. On a Mac,
**Record what I do** stores an empty v2 Mac profile through the same strict import
path, because the store refuses Windows v1 profiles there.
Explicit inspection of a known local Mac profile opens a validated
draft with input editing, undo/redo, duplication/copy/paste, and bulk timing
previews. Draft changes reach the store only through **Save**, which replaces
that one entry. The storage key names the exact stored bytes, so a stale draft is
refused instead of overwriting a newer version. The ID and creation time never
change, and every other entry keeps its bytes. **Delete** removes the entry and
its visual conditions. Entries stored by earlier versions need no conversion.
Editing does not enable ordinary playback, recording, or triggers.
Native development validation uses separate explicit capability gates, not
storage activation or permission inferred from an edit.

The per-profile export command addresses the entry through a verified opaque
storage key and returns its retained raw JSON exactly; draft export is a separate
action that serializes validated in-memory changes. Entries with unknown or
malformed behavior never become renderer profile objects and can only be exported
as raw data.

## Pre-v2 Backup and Recovery

The first accepted schema-v2 write is a one-way storage boundary. While holding
the store write lock, the backend copies the exact current `macros.json` bytes to
`macros.pre-v2.json`. It writes and syncs a staging file first, then publishes the
backup without replacement: an atomic link plus directory sync on Unix, and a
write-through atomic move on Windows. If the protected file already exists,
it must parse as a pre-v2 store, its directory entry is synced, and it is retained
unchanged; a corrupt or already-v2 backup blocks the write. A missing active file
is represented by a valid empty store backup.

If an active store already contains v2 data but has no protected backup, the app
offers no restore. It refuses to create a
backup from those already-upgraded bytes; raw data export is the remaining recovery
path.

Backup failure aborts the v2 write before the active-store staging file is
created. Failure after backup creation or while replacing `macros.json` leaves
the in-memory sequence and original active file unchanged; the completed backup
remains available, and a later retry may replace stale staging data. Automated
fault tests cover all three interruption points.

When the backup exists, **Files and settings** offers to restore it. Recovery requires confirmation, is refused
while recording or playback is active, validates the backup before mutation,
atomically replaces the active file, reloads memory, and refreshes trigger
registrations. The protected backup is never consumed or overwritten. Export
current data before recovery: restoring the pre-v2 file removes v2 entries from
the active store and does not claim that older app versions can safely interpret
or downgrade them.

## Version 2 Platform Contracts

Every version 2 macro must carry a top-level `platform` discriminator. Version 1
is always Windows-native even though its historical JSON has no platform field.
Missing platform must never be filled from the host operating system.

The only currently defined origins are:

```json
{ "schemaVersion": 2, "platform": "windows" }
{ "schemaVersion": 2, "platform": "macos" }
```

Unknown future platform values in an existing store are retained as unsupported
raw JSON. A current-version import with an unknown platform remains an error.
The version and platform keys are reserved top-level fields; the eventual v2
profile body cannot redefine or shadow them.

### Window targets

Version 2 window targets use a second platform discriminator so native identity
fields cannot be numerically reinterpreted by another backend:

```json
{
  "kind": "window",
  "platform": "windows",
  "hwnd": 123,
  "processId": 456,
  "exeName": "editor.exe",
  "exePath": "C:\\Apps\\editor.exe",
  "processStartedAt": "133700000000000001",
  "title": "Draft"
}
```

```json
{
  "kind": "window",
  "platform": "macos",
  "windowId": 789,
  "processId": 456,
  "bundleId": "com.example.Editor",
  "executablePath": "/Applications/Editor.app/Contents/MacOS/Editor",
  "processStartedAt": "2026-07-20T00:00:00Z",
  "userSessionId": "opaque-session-provenance",
  "title": "Draft"
}
```

`hwnd` and `windowId` are distinct fields and types. A Windows backend rejects
the macOS variant and a macOS backend rejects the Windows variant. `title` and
`exeName` are display metadata, not durable dispatch identity.

Global targets are also platform tagged. The schema can preserve a known Global
target without claiming that a backend supports it; initial macOS Global playback
is unavailable because the public Phase 0 session evidence cannot prove an
unlocked safe destination.

### Native keys

Version 2 key down/up steps embed one of these native key identities:

```json
{
  "platform": "windows",
  "vk": 65,
  "scanCode": 30,
  "extended": false,
  "label": "A"
}
```

```json
{ "platform": "macos", "keyCode": 0, "label": "A" }
```

The numeric fields are never converted by reuse. `label` is display-only and
must not participate in dispatch. Unknown future key variants in an existing
store make their containing behavior unsupported and raw-preserved; imports
reject them without mutation.

Known variants are strict as well: an extra native identity field, such as
`windowId` inside a Windows target or `vk` inside a macOS key, makes the containing
stored value unsupported and raw-preserved rather than being dropped.

### Numeric bounds

Rust and TypeScript use the same unsigned integer domains:

- `vk`, `scanCode`, and macOS `keyCode`: `0` through `65535`;
- `processId` and macOS `windowId`: `0` through `4294967295`;
- Windows `hwnd`: `0` through JavaScript's `Number.MAX_SAFE_INTEGER`.

TypeScript constructors reject negative, fractional, unsafe, or oversized values
before they can inhabit the branded v2 identity types. Rust uses `u16`/`u32` and a
JSON-safe `u64` wrapper with the same upper bounds. Strict import validation is a
separate Phase 1 boundary, but existing stored values outside these domains are
already representable as unsupported raw JSON.

The Rust and TypeScript contracts intentionally exist before schema v2 is made
current. Backup, strict import, and read-only foreign-profile identification are
enabled without activating v2. Local Mac macros can be saved and deleted;
full-profile migration and storage activation remain future work. The ordinary
storage-backed runtime profiles are still version 1 and Windows-native.

### Pointer topology

A macOS pointer position uses Quartz global desktop points and carries the exact
display snapshot observed at recording time:

```json
{
  "space": "macosQuartzGlobalPoints",
  "x": -640.5,
  "y": 300.25,
  "topology": {
    "fingerprint": "sha256:e4023db1efb9ee841a17b4f0b1df9acf14af2153f6b91e0236214ee22b08a3e0",
    "displays": [
      {
        "displayId": 10,
        "main": true,
        "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "pixelsWide": 3024,
        "pixelsHigh": 1964,
        "pointsToPixelsX": 2,
        "pointsToPixelsY": 2
      },
      {
        "displayId": 20,
        "main": false,
        "bounds": { "x": -1920, "y": -200, "width": 1920, "height": 1080 },
        "pixelsWide": 1920,
        "pixelsHigh": 1080,
        "pointsToPixelsX": 1,
        "pointsToPixelsY": 1
      }
    ]
  }
}
```

Every topology has at least one display, exactly one main display, unique
`displayId` values, positive point and pixel dimensions, and positive scale
ratios. Coordinates, bounds, and ratios must be finite JSON numbers. Display
order is canonicalized by `displayId`.

The fingerprint algorithm begins with the literal `amc-display-topology-v1`.
For each display in canonical order it appends this ASCII record with no spaces
or trailing delimiter:

```text
|<displayId>:<0-or-1-main>:<x-bits>:<y-bits>:<width-bits>:<height-bits>:<pixelsWide>:<pixelsHigh>:<scale-x-bits>:<scale-y-bits>
```

Integer values use base-10. Floating-point fields use exactly 16 lowercase hex
digits containing their big-endian IEEE-754 binary64 bit pattern. Negative zero
is normalized to positive zero. The stored value is `sha256:` followed by the 64
lowercase hex digits of the complete ASCII string's SHA-256 digest. Rust and
TypeScript compute and verify the same value. A stored fingerprint that does not
match its display snapshot is invalid rather than trusted.

Mapping uses half-open display bounds. It produces one of `exact`,
`outOfBounds`, `ambiguous`, or `topologyChanged`; a changed fingerprint is checked
first, and only a point contained by exactly one active display is exact. These
states are refusal inputs, not coordinate-conversion instructions. The schema
does not authorize pointer dispatch, and live topology semantics remain
unverified until the final interactive validation gate passes.

### Scroll semantics

Schema-v2 scroll data retains its signed finite delta without integer rounding:

```json
{
  "axis": "horizontal",
  "unit": "pixel",
  "delta": -0.75,
  "precise": true,
  "directionInvertedFromDevice": true,
  "phase": "changed",
  "momentumPhase": "changed",
  "support": {
    "status": "unsupported",
    "reason": "horizontal momentum scroll is outside the initial macOS support envelope"
  }
}
```

`axis` is `vertical` or `horizontal`; `unit` is `line` or `pixel`; `precise`
retains the platform's precise-delta observation; and
`directionInvertedFromDevice` retains the device-direction fact without silently
reversing the already-signed stored delta. `phase` and `momentumPhase` are each
`none`, `began`, `changed`, `ended`, `cancelled`, or `mayBegin`. Unit, precision,
axis, direction, scroll phase, and momentum remain independent so transformed or
unsupported input cannot be collapsed into an apparently equivalent vertical
integer wheel event.

Support metadata is `supported`, `unverified` with a reason, or `unsupported`
with a reason. It is diagnostic only and never bypasses backend capability,
topology, focus, destination, cancellation, or lifecycle checks. Until final live
validation, macOS scroll variants are recorded as unverified or unsupported.
Unknown spaces, units, axes, phases, statuses, or nested fields make an import
invalid and an existing stored containing entry raw-preserved and inactive.

Version-1 mouse coordinates and wheel deltas remain signed Windows integers in
the unchanged `mouseMove`, `mouseDown`, `mouseUp`, and `wheel` payloads. They are
never reinterpreted as Quartz points or schema-v2 scroll units.

### Strict version-2 import boundary

A complete version-2 profile has exactly these top-level fields:

```text
schemaVersion, platform, id, name, target, trigger, playback, steps,
notes, createdAt, updatedAt
```

All are required, and unknown fields are rejected. `schemaVersion` must be `2`;
`platform` must be `windows` or `macos`; IDs and names must be nonempty; and
timestamps must be RFC 3339 values. Window targets require nonzero native window
and process IDs plus every documented durable identity string. Target and native
key platforms must match the profile platform.

Version-2 playback requires explicit `repeatCount`, `durationMs`,
`initialDelayMs`, `repeatDelayMs`, `timingMode`, and `fixedStepDelayMs` fields.
Repeat count is at least one, an optional duration is positive, and millisecond
values must fit the shared JSON-safe unsigned integer range.

Two more playback fields are optional and left out when off: `runUntilStopped`,
which needs a `repeatDelayMs` of at least 10, and `useCurrentPosition`. App
versions without them keep a macro that uses one as an unsupported entry. On a Mac,
`useCurrentPosition` ignores the stored positions and their display snapshot. The
run starts once the pointer rests over the chosen window. Each press is checked
where the pointer is and is tried again if the pointer moved during the check, so
presses wait for the mouse to rest. A release does not wait and goes where the
pointer is. The run ends when the pointer is off the window at a press. Enabled
`pointerMove` steps cannot run together with this setting.

The Mac simple clicker is an ordinary v2 macro with one or two pairs of
`buttonDown` and `buttonUp` at one position and no delays. On a Mac, presses of the
same button within 500 ms of planned waits, 1.5 seconds of real time and 4 points
are posted as one double-click, because macOS does not count posted presses itself.

The defined step discriminators are `keyDown`, `keyUp`, `pointerMove`,
`buttonDown`, `buttonUp`, `scroll`, and `wait`. Every step requires a nonempty
`id`, `enabled`, and a JSON-safe `delayMs`. Key steps carry `key`; pointer and
button steps carry `position`; scroll carries both `position` and `scroll`; and
wait carries `durationMs`. Known trigger discriminators are `manual`, `hotkey`,
and `gamepadButton`; their required bindings must be nonempty, and gamepad
buttons must use the current supported-button vocabulary. Every object and
variant is strict, including nested pointer, topology, key, scroll, support, and
trigger payloads. Duplicate object fields are rejected recursively before any
discriminator is interpreted, so a later key cannot hide an unknown earlier
value.

Hotkey storage uses the platform-neutral tokens `Ctrl`, `Alt`, `Shift`, `Cmd`,
`Win`, and `Fn`. On macOS, `Control`/`Ctrl`, `Option`/`Alt`,
`Command`/`Cmd`, `Shift`, and `Function`/`Fn` retain distinct identities; on
Windows, `Control`/`Ctrl`, `Alt`, `Shift`, and `Windows`/`Win` retain their
existing meanings. `Meta` means Command on macOS and Win on Windows. Foreign
modifier names are rejected rather than coerced. The emergency shortcut has the
single canonical storage identity `Ctrl+Alt+Esc`, displays as
`Control+Option+Escape` on macOS, and matches only with exactly Control and
Option/Alt—extra or missing modifiers are ordinary shortcuts. A parsed shortcut
may still fail registration when the platform backend cannot safely register its
modifier combination; that failure remains visible instead of changing the
stored shortcut.

Schema version 2 is still storage/runtime-inactive. A strictly valid known v2 import,
whether native or foreign to the current host, is appended as an exact raw entry
with `active: false`; it is excluded from storage-backed editing, ordinary
playback, recording, and triggers. Library summaries expose display-only metadata;
local Mac draft inspection is a separate strict boundary, not activation. Its
original ID and JSON are retained because this
boundary does not normalize inactive data. Per-profile export returns the exact
raw object, and export-all emits it as a retained raw entry, including numeric
lexemes. Import rejects an ID already used by either an editable profile or a
well-formed inactive/raw entry, preventing hidden profiles and ambiguous future
activation. A malformed JSON value, duplicate field, missing/unknown platform,
unknown discriminator, mixed platform, invalid durable identity, out-of-range
number, or unknown nested field is rejected before persistence. Rejection leaves
the in-memory sequence and the on-disk file byte-for-byte unchanged, and the host
platform is never used to fill a missing value.
