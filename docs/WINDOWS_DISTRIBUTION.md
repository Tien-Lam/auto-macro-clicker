# Windows Distribution

Auto Macro Clicker V1 is distributed as a Windows-first Tauri desktop app.

## Build Outputs

The Tauri bundle target is configured for an NSIS installer:

```powershell
bun install
bun run build
```

If `bun` is installed but not on PATH for child processes spawned by Tauri, prepend it for the shell running the build:

```powershell
$env:Path = "$env:USERPROFILE\.bun\bin;$env:Path"
bun run build
```

Expected unsigned local outputs:

- `src-tauri/target/release/auto-macro-clicker.exe`
- `src-tauri/target/release/bundle/nsis/Auto Macro Clicker_0.1.0_x64-setup.exe`

The installer is configured as a current-user install so users do not need Administrator access just to install the app. Native input automation still cannot bypass Windows integrity/UIPI restrictions; elevated target apps may require running Auto Macro Clicker elevated and are not guaranteed in V1.

The installer uses Tauri's WebView2 `downloadBootstrapper` mode. On a clean Windows machine without WebView2 already installed, installation requires network access so the bootstrapper can download the runtime.

## Icon Assets

The source icon is `src-tauri/icons/app-icon.svg`.

Regenerate Tauri icon outputs after changing it:

```powershell
bunx tauri icon src-tauri/icons/app-icon.svg --output src-tauri/icons
```

The bundle config references:

- `src-tauri/icons/32x32.png`
- `src-tauri/icons/128x128.png`
- `src-tauri/icons/128x128@2x.png`
- `src-tauri/icons/icon.ico`

## Code Signing

Do not commit private keys, PFX files, certificate passwords, or timestamp service credentials.

Windows distribution uses Authenticode signing rather than Apple-style notarization. For V1, treat a signed executable plus a signed installer, verified with `signtool`, as the Windows release trust gate. Microsoft SmartScreen reputation is separate from signing and can still warn on new publishers until reputation is established.

For a release build, use an Authenticode code-signing certificate from a trusted CA. Configure signing either by local environment/CI secrets and Tauri's Windows signing fields, or by a custom signing command.

Recommended `signtool.exe` flow:

```powershell
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /sha1 <CERT_THUMBPRINT> <PATH_TO_EXE_OR_INSTALLER>
signtool verify /pa /all <PATH_TO_EXE_OR_INSTALLER>
```

If using the Tauri config directly for a release branch, set these Windows bundle fields from secured release automation:

- `bundle.windows.certificateThumbprint`
- `bundle.windows.digestAlgorithm` as `sha256`
- `bundle.windows.timestampUrl`
- `bundle.windows.tsp` when the timestamp provider requires RFC 3161 timestamps

Use `bundle.windows.signCommand` instead when the certificate is only available through a hardware token, cloud HSM, or a signing service wrapper.

## Release Checklist

- Update `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` versions together.
- Run `bun run test`, `cargo test --manifest-path src-tauri/Cargo.toml`, and `bun run build`.
- Record the opt-in Windows native-harness result for V1 and state that the full live-desktop checklist in `docs/native-input-acceptance.md` is deferred to TIE-11 in v1.1. Do not represent automated evidence as a completed manual pass.
- Use the reusable [Windows Installer Acceptance](windows-installer-acceptance.md) document for manual release evidence; do not reuse a Linear issue description as the checklist.
- Run the unsigned `Windows Installer Smoke` workflow for the release tag or by manual dispatch. It installs, launches, checks local-data initialization, uninstalls, and uploads JSON evidence with the candidate installer.
- Run the manual installer checklist on a clean Windows profile. The hosted smoke complements this check; it does not replace ordinary user validation.
- For public distribution, sign both the executable and installer and verify both with `signtool verify /pa /all`. Record that result in the manual installer checklist; the hosted workflow does not manage signing credentials.
- Attach the signed installer, checksum, and release notes to the GitHub release.
- Keep the repo/Linear PR evidence linked for CI, the deferred native-acceptance scope decision, and adversarial review.
