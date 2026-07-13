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
- Run the native input acceptance checklist in `docs/native-input-acceptance.md` before declaring a V1 release candidate.
- For public distribution, sign both the executable and installer and verify both with `signtool verify /pa /all` before the final installer smoke. An unsigned smoke is preliminary evidence only.
- From a disposable Windows user profile or VM with no existing Auto Macro Clicker data, run the guarded installer smoke test. It refuses a dirty profile, verifies install, launch, persistence initialization, uninstall cleanup, and Authenticode state, then writes JSON evidence under `test-results/`:

```powershell
bun run test:installer:windows -- `
  -InstallerPath "src-tauri/target/release/bundle/nsis/Auto Macro Clicker_0.1.0_x64-setup.exe" `
  -BuildCommit (git rev-parse HEAD) `
  -ExpectedInstallerSha256 <SHA256> `
  -DisposableProfile
```

Use `-RequireSigned` for a public distribution candidate. The script checks Windows Authenticode status; retain the separate `signtool verify /pa /all` output as signing evidence. The signed installer tested here must be byte-for-byte the installer attached to the release.

Packaging-sensitive pull requests run the same gate in `.github/workflows/windows-installer-smoke.yml`. A GitHub-hosted `windows-latest` job is a fresh disposable VM; the workflow builds the checked-out commit, runs the smoke script, and retains the JSON evidence plus test-candidate installer as a private Actions artifact for 14 days. Use manual workflow dispatch for a named release commit, and enable `require_signed` only after signing is configured.
- Attach the signed installer, checksum, and release notes to the GitHub release.
- Keep the repo/Linear PR evidence linked for CI, manual native acceptance, and adversarial review.
