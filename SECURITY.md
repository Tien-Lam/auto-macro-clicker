# Security

## Report a problem

Please don't describe a security problem in a public issue. Open the repository's
[Security page](https://github.com/Tien-Lam/auto-macro-clicker/security) and choose
**Report a vulnerability**, which only the maintainer can read. Say which version
you use, what happens, and how to repeat it. Leave out passwords and private macros.

Fixes go into the newest version. Older versions are not updated.

## Supported Targets

Windows is the only supported release target. The macOS implementation and
distribution pipeline are staged but unsupported and unpublished; their security
gates are maintained now so a future support decision cannot inherit an
unreviewed target graph. Linux is not supported.

Cross-platform dependencies can remain in `Cargo.lock` without compiling into a
given target. Never dismiss or accept an alert from lockfile presence alone:
resolve the Windows and Apple Silicon graphs independently and record whether the
affected package is reachable.

## Dependency Alert Triage

For every dependency alert:

- Patch directly when the vulnerable package is active for a release target.
- Run the relevant automated gates after dependency changes: `bun run lint`, `bun run web:build`, `bun run test`, and `cargo test --manifest-path src-tauri/Cargo.toml`.
- If the package is target-specific and outside the Windows execution path, document the evidence in the issue or alert dismissal.
- Reopen or create follow-up work before enabling a platform whose target graph includes the vulnerable package.

Required CI also runs `bun audit` and mise-managed `cargo-audit 0.22.0`. The
macOS evidence generator rejects every vulnerability, every unreviewed warning,
and every change in a warning's Apple Silicon reachability. Informational
maintenance warnings require an explicit disposition; they never authorize a
future vulnerability. The generator also rejects license expressions outside
the reviewed exact allowlist. MPL-2.0 dependencies remain explicit
source-notice obligations; Final Phase legal and notice approval is tracked by
[#224](https://github.com/Tien-Lam/auto-macro-clicker/issues/224) (TIE-265) and is not implied by the automated inventory.

## Known Target-Specific Alerts

### `glib` via Tauri Linux GTK stack

`glib` is present in `src-tauri/Cargo.lock` through Tauri's Linux GTK/WebKit dependency graph. It is not part of the supported Windows or staged macOS target graph.

Evidence:

```powershell
mise exec rust@1.88.0 -- cargo tree --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc -i glib
mise exec rust@1.88.0 -- cargo tree --manifest-path src-tauri/Cargo.toml --target aarch64-apple-darwin -i glib
mise exec rust@1.88.0 -- cargo tree --manifest-path src-tauri/Cargo.toml --target all -i glib
```

The explicit Windows target prints no dependency path. For all targets, Cargo resolves `glib` through `gtk v0.18.2`, which is pulled by Tauri's Linux windowing stack. Attempting to force `glib 0.20.0` fails because that stack requires `glib ^0.18`.

Triage decision: dismiss Windows or macOS Dependabot alerts for this package as
`not_used` only with target-graph evidence. Linux support must re-triage or update
the Tauri/GTK stack before release.

### `unic-*` through Tauri URL-pattern parsing

The locked Apple Silicon graph reaches the unmaintained `unic-char-property`,
`unic-char-range`, `unic-common`, `unic-ucd-ident`, and `unic-ucd-version` 0.9.0
crates through `urlpattern` and `tauri-utils`. No patched release exists in that
dependency chain. The reviewed versions, licenses, repositories, target
reachability, and RUSTSEC identifiers are pinned in
`tests/fixtures/macos-security-policy.json`; CI fails if the advisory set or graph
changes so the decision must be revisited. This maintenance disposition does not
permit a vulnerability or expand macOS support.

## macOS privacy and credentials

Recordings remain local in Tauri's application-data directory. The app does not
include production telemetry or a crash-reporting service. Production safety
diagnostics use fixed categories and must not include captured keys or characters,
window titles, executable paths, full macros, or credential values.

Input Monitoring is used only for recording and Accessibility only for verified
foreground focus/input operations. These permissions are explained at point of
use; refusal or revocation must fail closed. Unsupported stored profiles remain
inactive before trigger registration.

Developer ID certificates, PKCS#12 passwords, App Store Connect private keys,
notary credentials, temporary keychains, provisioning profiles, and live TCC
profiles must not be committed or included in ordinary CI evidence. The dormant
Final Phase workflow accepts protected secrets, uses an ephemeral keychain, emits
sanitized receipts, and never publishes a release. See
[macOS Distribution](docs/MACOS_DISTRIBUTION.md) for its exact trust boundary.
