# Macro Schema

Macro JSON uses `schemaVersion` for compatibility. The current version is `1`.

## Version 1

Version 1 stores:

- macro identity and display name
- target mode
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
- Numeric fields are bounded to the native Rust field ranges before save.
- Unsupported step types are rejected instead of silently dropped.

These rules keep exports forward-compatible without letting unknown future data mutate the local macro store.

## Stored Future Versions

If the local `macros.json` file already contains a macro with a future `schemaVersion`, V1 keeps that raw entry out of the editable macro list and writes it back unchanged on the next save. Compatible macros still load normally. This avoids both startup failure and silent data loss.
