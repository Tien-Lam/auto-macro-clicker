# Security

## Supported Target

Auto Macro Clicker is Windows-first. Security triage and release validation must prioritize the Windows desktop build and its active runtime dependency graph.

macOS and Linux dependencies may appear in the lockfile through Tauri's cross-platform stack even when they are not compiled into the Windows target. Do not treat those alerts as automatically exploitable in the supported Windows build; verify the target graph first.

## Dependency Alert Triage

For every dependency alert:

- Patch directly when the vulnerable package is active for the Windows target.
- Run the relevant automated gates after dependency changes: `bun run lint`, `bun run web:build`, `bun run test`, and `cargo test --manifest-path src-tauri/Cargo.toml`.
- If the package is target-specific and outside the Windows execution path, document the evidence in the issue or alert dismissal.
- Reopen or create follow-up work before enabling a platform whose target graph includes the vulnerable package.

## Known Target-Specific Alerts

### `glib` via Tauri Linux GTK stack

`glib` is present in `src-tauri/Cargo.lock` through Tauri's Linux GTK/WebKit dependency graph. It is not part of the supported Windows target graph.

Evidence:

```powershell
cargo tree --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc -i glib
cargo tree --manifest-path src-tauri/Cargo.toml --target all -i glib
```

The explicit Windows target prints no dependency path. For all targets, Cargo resolves `glib` through `gtk v0.18.2`, which is pulled by Tauri's Linux windowing stack. Attempting to force `glib 0.20.0` fails because that stack requires `glib ^0.18`.

Triage decision: dismiss Windows Dependabot alerts for this package as `not_used`, with a note that the vulnerable package is not in the Windows execution path. Linux support must re-triage or update the Tauri/GTK stack before release.
