# Windows Distribution

Auto Macro Clicker is distributed as a Windows-first Tauri desktop app.

## Build Outputs

The Tauri bundle target is configured for an NSIS installer:

```powershell
bun install
bun run build
```

The build needs the Visual Studio 2022 C++ build tools and CMake 3.22 or newer on PATH.

Compiling the text reader creates deeply nested files. When the full path of the
repository folder is longer than about 67 characters, the build can stop with
"exceeds the OS max path limit". Move the repository to a shorter path, or put the
build output in a short folder. The outputs listed below are then in that folder
instead of `src-tauri/target`:

```powershell
$env:CARGO_TARGET_DIR = "C:\amc"
bun run build
```

The compiled reader is also kept in `%APPDATA%\tesseract-rs` for later builds.

If `bun` is installed but not on PATH for child processes spawned by Tauri, prepend it for the shell running the build:

```powershell
$env:Path = "$env:USERPROFILE\.bun\bin;$env:Path"
bun run build
```

Expected unsigned local outputs:

- `src-tauri/target/release/auto-macro-clicker.exe`
- `src-tauri/target/release/bundle/nsis/Auto Macro Clicker_<version>_x64-setup.exe`

Non-debug Windows builds use the GUI executable subsystem, so launching the app
does not create an associated console window. Debug builds retain the console
for development diagnostics; other platforms keep their existing entry-point
behavior, including the `--amc-build-identity` probe used by macOS packaging.

The installer is configured as a current-user install so users do not need Administrator access just to install the app. Native input automation still cannot bypass Windows integrity/UIPI restrictions; elevated target apps may require running Auto Macro Clicker elevated and are not guaranteed.

The installer uses Tauri's WebView2 `downloadBootstrapper` mode. On a clean Windows machine without WebView2 already installed, installation requires network access so the bootstrapper can download the runtime.

The app contains the Tesseract engine and its small English model, so reading text
needs no download or Windows language pack. `.cargo/config.toml` selects that
model and links the C++ runtime into the app, because `MSVCP140.dll` is missing
on some clean Windows installations. The installer carries the required notices
from `src-tauri/licenses/text-recognition.txt`; update them with the engine.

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

Windows distribution uses Authenticode signing rather than Apple-style notarization. Treat a signed executable plus a signed installer, verified with `signtool`, as the Windows release trust gate. Microsoft SmartScreen reputation is separate from signing and can still warn on new publishers until reputation is established.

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

- Update the version in `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` together.
- Run `bun run test`, `cargo test --manifest-path src-tauri/Cargo.toml`, and `bun run build`.
- Record the opt-in Windows native-harness result separately from the live-desktop checklist in `docs/native-input-acceptance.md`. Do not represent automated evidence as a completed manual pass.
- Use the reusable [Windows Installer Acceptance](windows-installer-acceptance.md) document for manual release evidence.
- Run the unsigned `Windows Installer Smoke` workflow for the release tag or by manual dispatch. It installs, requires the installed executable's PE subsystem to be Windows GUI (`2`) before launch, checks local-data initialization, uninstalls, and uploads JSON evidence with the candidate installer. This artifact check does not replace visually confirming that shortcut launch opens only the app window on a live Windows desktop.
- Run the manual installer checklist on a clean Windows profile. The hosted smoke complements this check; it does not replace ordinary user validation.
- For public distribution, sign both the executable and installer and verify both with `signtool verify /pa /all`. Record that result in the manual installer checklist; the hosted workflow does not manage signing credentials.
- Publish with the `Publish Release` workflow. Give it the ID of the `Windows Installer Smoke` run on `main` that built the installer, the SHA-256 of the file that passed the manual checks, and the release notes. It refuses any other file, creates the `v<version>` tag on the commit that was built, and attaches the installer and `SHA256SUMS.txt`. An installer signed after that run has a different SHA-256, so attach it by hand. Smoke artifacts are kept for 14 days.
- Keep pull request evidence linked for CI, native acceptance, and adversarial review.
