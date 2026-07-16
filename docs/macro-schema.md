# Macro Schema

Macro JSON uses `schemaVersion` for compatibility. The current version is `1`.

## Version 1

Version 1 stores:

- macro identity and display name
- target mode, including durable executable-path and process-start identity for selected windows
- trigger settings
- playback configuration
- input timeline steps
- notes
- created and updated timestamps

## Import Rules

- Missing `schemaVersion` is treated as legacy version 1 and normalized before saving.
- `schemaVersion: 1` is accepted and normalized before saving.
- Versions newer than the app supports are rejected with a user-visible import error.
- Imported macros always receive a new local `id`, `createdAt`, and `updatedAt`.
- Imported steps always receive new local step IDs.
- Missing optional sections are filled with schema-version 1 defaults.
- Imported or previously stored window targets without durable identity remain readable but are refused for replay until the user refreshes targets and reselects the intended window. This prevents stale HWND/PID reuse from redirecting input.
- Numeric fields are bounded before save. Integer fields with Rust sizes smaller than JavaScript's safe integer range use the Rust bounds; `u64`-backed millisecond fields are capped at JavaScript's `Number.MAX_SAFE_INTEGER` for JSON precision safety. Imported `scanCode` values outside the Windows `u16` range are rejected instead of clamped to a potentially unrelated key.
- Unsupported step types are rejected instead of silently dropped.
- Unknown target kinds, trigger kinds, and mouse button names are rejected instead of being coerced to Global, Manual, or left-click behavior.
- Empty or unsupported hotkey and gamepad bindings are rejected instead of being saved as dead triggers.
- Supported gamepad button values are trimmed and canonicalized before native registration and dispatch.
- Schema version 1 supports gamepad buttons from any connected controller and writes `device: null`. Imported or previously stored non-null device selectors remain readable but inactive because gilrs IDs are not durable hardware identities; selecting the Gamepad mode or a button replaces the legacy selector without silently broadening it on load.
- Native trigger events carry the registration revision that observed them. Playback rejects an event if trigger registration was refreshed, suspended, or failed before the command executes.
- Native recording preview events carry an opaque capture-session ID. The frontend accepts only events for the active session, so delayed events cannot cross recording boundaries.
- Keyboard steps store the Windows extended-key bit separately from the scan code; legacy keys without this field default to non-extended.

These rules keep exports forward-compatible without letting unknown future data mutate the local macro store.

## Numeric Bounds

- `vk`: `0` to `65535`
- `scanCode`: `0` to `65535`
- `processId`, `repeatCount`: `0` to `4294967295`
- mouse `x`, `y`, and wheel `delta`: `-2147483648` to `2147483647`
- `hwnd`, `delayMs`, `durationMs`, `initialDelayMs`, `repeatDelayMs`, and `fixedStepDelayMs`: `0` to `Number.MAX_SAFE_INTEGER`

## Timing Rules

- `delayMs` means “wait before this action.” In recorded timing it preserves the interval captured before the action; fixed timing replaces it with `fixedStepDelayMs`.
- A key or mouse button remains held from its down action until the matching up action. The waits and actions between those two steps determine the hold time.
- Wait steps use only `durationMs`. Their legacy `delayMs` field is retained as zero for schema-version 1 compatibility and is not added to playback.
- `initialDelayMs` runs once before playback. `repeatDelayMs` runs only between complete runs.
- `repeatCount` is always an explicit count of at least one. Missing or legacy null/zero values run once.
- Optional playback `durationMs` is a hard active-time limit after the initial delay. It includes action waits, Wait steps, and repeat delays, but excludes paused time. A missing or zero value means no limit.

## Stored Unsupported Versions

If the local `macros.json` file already contains a macro with an unsupported explicit `schemaVersion`, the app keeps that raw entry out of the editable macro list and writes it back unchanged on the next save. This applies to future versions and invalid older versions such as `0`. Compatible macros still load normally. This avoids startup failure, trigger registration from unsupported data, and silent data loss.

Malformed current-version entries are also preserved raw without preventing other valid macros from loading. This includes keyboard scan codes above the Windows `u16` range: the app keeps the original JSON but does not load or replay that macro, avoiding silent key substitution or data loss when another valid macro is saved.
