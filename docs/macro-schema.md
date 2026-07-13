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
- Missing optional sections are filled with V1 defaults.
- Imported or previously stored window targets without durable identity remain readable but are refused for replay until the user refreshes targets and reselects the intended window. This prevents stale HWND/PID reuse from redirecting input.
- Numeric fields are bounded before save. Integer fields with Rust sizes smaller than JavaScript's safe integer range use the Rust bounds; `u64`-backed millisecond fields are capped at JavaScript's `Number.MAX_SAFE_INTEGER` for JSON precision safety.
- Unsupported step types are rejected instead of silently dropped.
- Unknown target kinds, trigger kinds, and mouse button names are rejected instead of being coerced to Global, Manual, or left-click behavior.
- Empty or unsupported hotkey and gamepad bindings are rejected instead of being saved as dead triggers.
- Keyboard steps store the Windows extended-key bit separately from the scan code; legacy keys without this field default to non-extended.

These rules keep exports forward-compatible without letting unknown future data mutate the local macro store.

## Numeric Bounds

- `vk`: `0` to `65535`
- `scanCode`: `0` to `65535`
- `processId`, `repeatCount`: `0` to `4294967295`
- mouse `x`, `y`, and wheel `delta`: `-2147483648` to `2147483647`
- `hwnd`, `delayMs`, `durationMs`, `initialDelayMs`, `repeatDelayMs`, and `fixedStepDelayMs`: `0` to `Number.MAX_SAFE_INTEGER`

## Stored Unsupported Versions

If the local `macros.json` file already contains a macro with an unsupported explicit `schemaVersion`, V1 keeps that raw entry out of the editable macro list and writes it back unchanged on the next save. This applies to future versions and invalid older versions such as `0`. Compatible macros still load normally. This avoids startup failure, trigger registration from unsupported data, and silent data loss.
