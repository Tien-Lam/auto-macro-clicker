# macOS Distribution

macOS distribution automation is staged but disabled. Windows remains the only
supported release platform. The checked-in macOS path produces test fixtures and
can prepare a private candidate; it does not establish a public support claim or
publish a release. Signing with an Apple Developer account is deferred in
[#224](https://github.com/Tien-Lam/auto-macro-clicker/issues/224), imported as `TIE-265`.

## Intended support envelope

The first candidate is a direct-download, Apple Silicon-only DMG with bundle
identifier `com.automacroclicker.desktop` and minimum system version macOS 14.0.
The configured bundle targets are `.app` and `.dmg`. Intel and universal
binaries, App Store distribution, App Sandbox, background
input injection, protected system surfaces, and automatic conversion of Windows
native input are outside this delivery path.

The platform configuration is split deliberately:

- `src-tauri/tauri.conf.json` contains shared application metadata and keeps
  updater publication disabled.
- `src-tauri/tauri.windows.conf.json` retains the NSIS-only Windows bundle.
- `src-tauri/tauri.macos.conf.json` selects the app/DMG targets, ICNS artwork,
  minimum system version, and macOS entitlements.
- `src-tauri/macos/Entitlements.plist` is an explicit empty dictionary. App
  Sandbox, `get-task-allow`, JIT, unsigned-executable-memory, library-validation,
  executable-page-protection, and DYLD exceptions are not enabled.

## Unsigned fixture build

Use the repository's mise-managed toolchains. This path does not read signing or
notary credentials:

```sh
mise exec bun@1.3.14 -- bun install --frozen-lockfile
MACOSX_DEPLOYMENT_TARGET=14.0 \
  mise exec bun@1.3.14 rust@1.88.0 -- \
  bunx tauri build --target aarch64-apple-darwin --bundles app,dmg --no-sign --ci
```

Expected outputs are:

- `src-tauri/target/aarch64-apple-darwin/release/bundle/macos/Auto Macro Clicker.app`
- `src-tauri/target/aarch64-apple-darwin/release/bundle/dmg/Auto Macro Clicker_<version>_aarch64.dmg`

Required CI validates the app's identifier, version, minimum OS, ICNS, executable,
Apple Silicon architecture, nested-code inventory, system-only dynamic-library
links, DMG layout, Applications symlink, and noninteractive launch/termination.
It then applies a temporary ad-hoc hardened-runtime signature with empty app
entitlements, verifies it, creates and re-verifies `SHA256SUMS`, and uploads only
sanitized evidence. This is unsigned/ad-hoc fixture evidence, not Developer ID,
notarization, Gatekeeper, clean-install, TCC, or support evidence.

The canonical icon source is `src-tauri/icons/app-icon.svg`. Regenerate the ICNS
and runtime PNG with the manifest's pinned Tauri CLI version, then update and test the hashes recorded in
`src-tauri/icons/icon.icns.json`. Do not hand-edit the generated bitmap/container
files.

## Local native development build

On an Apple Silicon Mac, a clean checkout can build an ad-hoc-signed app with the
reviewed native recorder and selected-window playback paths without Apple
credentials. The command installs the locked Bun dependencies before building:

```sh
mise exec bun@1.3.14 -- bun scripts/macos-local-development.ts
```

The command builds only an `.app`; it does not launch it, request permissions,
record, post input, create a DMG, or publish anything. It uses the explicit
`macos-final-candidate` compilation feature for the same native composition,
but embeds the distinct `macos-local-development` gate value. A sealed
`Contents/Resources/amc-local-development.json` marker and
`test-results/macos-local-development/build.json` receipt record the source
commit, build class, architecture, executable digest, ad-hoc CDHash, host OS
build and hardware model, locked configuration digests, and builder-script digest.
The command checks the executable's read-only build-identity probe before
signing; it never starts the GUI or native input runtime. The UI labels this app
as not distributable. The credentialed candidate runner checks the embedded
gate and refuses an app with the local marker. On a rebuild, the prior receipt
is archived before work begins so a failed attempt leaves no current receipt.

Before attaching a local-build receipt to a QA result, verify the current app
and clean source checkout without launching it:

```sh
mise exec bun@1.3.14 -- bun scripts/macos-local-development.ts --verify
```

Verification compares the receipt with the sealed marker, executable's embedded
gate and source commit, app metadata, current host/configuration and builder-script version,
and the current ad-hoc signature. The builder-script digest identifies that
observer version; it does not attest to every installed dependency file. The
check detects a stale or modified local build;
it is not an independent attestation or a live native-input test.

For iteration on uncommitted code, pass `--allow-dirty`. Its receipt is marked
`non-evidence-iteration`; do not use it to close a live matrix row. Each live
receipt must identify the exact clean local build, host, TCC state, observer,
and matrix row. Ad-hoc identity can change between builds, so TCC continuity
and signed-update behavior remain release-only checks. Do not run native input
against non-disposable targets or treat this app as Gatekeeper, clean-install,
or public-support evidence. Ordinary builds remain fail-closed.

## Evidence classes

| Evidence | What it can prove | What it cannot prove |
| --- | --- | --- |
| Simulated notary fixture | Accepted, rejected, timeout, malformed, artifact-mismatch, missing-ticket, and cached-result refusal logic | Any Apple service result |
| Unsigned bundle fixture | Bundle metadata, architecture, layout, icon, linked libraries, launch, and bounded termination | Stable signing identity, TCC continuity, or Gatekeeper acceptance |
| Ad-hoc fixture | Inside-out signing mechanics, hardened-runtime flag, empty entitlements, and signature verification | Developer ID trust, timestamping, notarization, or user installation |
| Credentialed private candidate | Exact Developer ID team, designated requirement, current-process notary response, stapled ticket, Gatekeeper assessment, and checksums | Public release approval, clean-user behavior, minimum-OS hardware, or supported status |

Cached, copied, or simulated notarization output cannot satisfy the credentialed
gate. A current pipeline process must submit the exact DMG digest and receive an
`Accepted` response with a submission ID before stapling. All evidence remains
non-releasable until the Final Phase approval and live matrices pass.

## Credentialed candidate gate

The `macOS Final Candidate (disabled)` workflow is manual, is scoped to the
`macos-final-candidate` environment, and runs only for the exact `main` commit
after that commit's `Required CI` and `Rust macOS compatibility` checks succeed
and its authorization input is
exactly `TIE-265`. Before its Final Phase run, that environment must be
configured with required reviewers and environment-only secrets; it is not a
substitute for environment protection. The workflow never creates a GitHub release, uploads to a public
download location, or enables updater artifacts. Its private workflow artifact
expires after three days and contains the byte-preserving DMG, a `ditto` archive
of the exact signed app, `SHA256SUMS`, and `promotion-manifest.json`. The raw app
directory is intentionally omitted because GitHub artifact archives do not
preserve macOS bundle permissions and symlinks.

The workflow is the only credentialed build path that enables the compile-time
`macos-final-candidate` capability gate. The local development command above
uses the same native composition with a separate embedded build class. That gate composes the reviewed native
recorder and playback cores into the installed app for Final Phase validation.
It permits native recording and playback only after an exact macOS window is
explicitly reselected. Global playback and schema-v2 storage activation remain
disabled, and ordinary builds remain fail-closed.

Configure these as protected environment secrets only during the Final Phase:

- `AMC_MACOS_CERTIFICATE_BASE64`: base64 Developer ID Application PKCS#12
- `AMC_MACOS_CERTIFICATE_PASSWORD`: PKCS#12 password
- `AMC_MACOS_SIGNING_IDENTITY`: exact `Developer ID Application: … (TEAMID)` name
- `AMC_MACOS_TEAM_ID`: matching ten-character team identifier
- `AMC_MACOS_NOTARY_KEY_BASE64`: base64 App Store Connect API private key
- `AMC_MACOS_NOTARY_KEY_ID`: API key identifier
- `AMC_MACOS_NOTARY_ISSUER`: API issuer identifier
- `AMC_MACOS_FINAL_APPROVAL`: exact value `TIE-265`, supplied only after the
  protected-environment reviewer approves the Final Phase candidate run

The workflow creates a temporary keychain, imports the certificate, stores a
named `notarytool` profile, and deletes the credential files and keychain before
any artifact action runs. A final `always()` step repeats cleanup on failure.
The candidate runner accepts only the profile reference; raw notary credentials
are never command arguments or promotion-manifest fields. It also
requires the workflow's exact build commit to match a clean checkout, accepts
only the standard Apple Silicon build output, and requires the candidate output
directory to remain outside the source tree. Every signing command explicitly
selects the ephemeral keychain rather than relying on the runner's keychain
search list.

The candidate pipeline signs nested code deepest-first, then the app, then the
DMG. Nested code and the app use a secure timestamp and hardened runtime; only
the app receives the reviewed empty entitlement file. `codesign --deep` is used
for verification, never signing. Before notarization the runner verifies every
nested signature, the complete app, the observed team, hardened-runtime flag,
empty entitlements, Apple-generic designated requirement, bundle identifier,
and Apple Silicon-only architecture.
Every Mach-O payload in the app—not only its main executable—is included in the
system-library linkage inventory.

It then submits the exact DMG with `notarytool --wait`, rejects cached or
malformed responses, checks that the digest did not change during submission,
staples and validates the ticket, runs Gatekeeper assessment, copies the final
candidate, and verifies that the post-staple, copied, and checksum-manifest DMG
digests are identical. It also records workflow/run identity, exact commit,
dependency-lock and release-configuration hashes, capability-gate state,
bundle/version/architecture, entitlement source and observed keys, and each
nested code identity in the promotion manifest. The app archive and DMG are both
bound by `SHA256SUMS`; approval applies only to those exact bytes and never
authorizes a rebuild. Any missing credential, identity
mismatch, dirty tree, unexpected entitlement, nested-code failure, nonaccepted
notary result, timeout, changed digest, missing ticket, or Gatekeeper failure
stops the pipeline. The resulting manifest still states `releaseEligible: false`;
human release approval is a separate Final Phase decision.

## Installation, upgrade, rollback, and removal

The following procedures are release-candidate instructions, not completed
acceptance evidence. Record them on a clean standard-user profile at the minimum
supported OS and current OS before enabling macOS support.

For installation, obtain the DMG and `SHA256SUMS` from the same approved release,
run `shasum -a 256 -c SHA256SUMS`, open the quarantined DMG, drag the app to
`/Applications`, eject the image, and launch the installed copy through Finder.
Verify the Developer ID identity, stapled ticket, and Gatekeeper result against
the recorded candidate before launch. Do not remove quarantine attributes or
bypass an identity, checksum, ticket, or Gatekeeper failure.

Input Monitoring permits recording keyboard and mouse events from other apps.
Accessibility permits focusing a selected app and posting foreground input.
The app must explain each capability at the point of use and open the matching
Privacy & Security pane only after a user action. Denial or later revocation keeps
the affected controls disabled and triggers safety cleanup; it must never fall
back to global or background dispatch.

Before an upgrade or rollback, stop recording/playback and export the current
macros. The authoritative local store is `macros.json` in Tauri's application
data directory for `com.automacroclicker.desktop`; a protected
`macros.pre-v2.json` may also exist after crossing the schema-v2 boundary. Keep a
separate copy of the full directory. Upgrade only with the same verified bundle
identifier and designated requirement, replace the app in `/Applications`, and
confirm the store and capability status before running input.

Rollback must respect the macro-schema boundary. An older app must not open a
store that has crossed schema v2. Export current data first and use the in-app
protected pre-v2 restore path where available; otherwise restore the entire data
directory from the matching backup before launching the older signed app. Unknown
or unsupported entries remain inactive raw data and must not be rewritten as
current behavior.

Removing `/Applications/Auto Macro Clicker.app` uninstalls the application but
does not remove local recordings, backups, or macOS privacy decisions. Preserve
or delete the app-data directory only as a separate, explicit user choice. Remove
Input Monitoring and Accessibility entries in System Settings when access is no
longer wanted. These uninstall and permission-removal steps remain unverified
until the Final Phase clean-user matrix records them.

## Support and failure boundaries

Checksum, signature, notary, ticket, or Gatekeeper failures are release blockers;
do not recommend a security bypass. A moved, replaced, relaunched, or identity-
changed target requires reselection. Secure input, login/lock/authorization UI,
inactive sessions, unverifiable focus, protected surfaces, and permission loss
must refuse dispatch.

Automated shutdown tests cover orderly termination and the native safety paths
cover catchable lifecycle cleanup. No in-process application can guarantee held-
input cleanup after `SIGKILL`, kernel panic, power loss, or hardware failure. The
release notes and support response must preserve that hard-death boundary rather
than presenting orderly cleanup as universal.

For what the Mac version can and can't do, consult the
[user guide](USER_GUIDE.md#on-a-mac). Live checks that remain are tracked in
[#219](https://github.com/Tien-Lam/auto-macro-clicker/issues/219). For test provenance and
manual boundaries, consult [Testing](TESTING.md).
