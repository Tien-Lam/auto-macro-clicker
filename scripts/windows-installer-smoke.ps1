<#
.SYNOPSIS
Runs the Auto Macro Clicker NSIS release smoke test in a disposable Windows profile.

.DESCRIPTION
Refuses profiles with existing product state, verifies install/launch/persistence/uninstall,
and writes machine-readable evidence. Run only in a disposable Windows user profile or VM.

.EXAMPLE
bun run test:installer:windows -- -InstallerPath "src-tauri/target/release/bundle/nsis/Auto Macro Clicker_<version>_x64-setup.exe" -BuildCommit (git rev-parse HEAD) -ExpectedInstallerSha256 <SHA256> -DisposableProfile
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateScript({ Test-Path -LiteralPath $_ -PathType Leaf })]
    [string]$InstallerPath,

    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[0-9a-fA-F]{40}$')]
    [string]$BuildCommit,

    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[0-9a-fA-F]{64}$')]
    [string]$ExpectedInstallerSha256,

    [Parameter(Mandatory = $true)]
    [switch]$DisposableProfile,

    [string]$EvidencePath = 'test-results/windows-installer-smoke.json',

    [switch]$RequireSigned,

    [switch]$PreflightOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'lib/windows-pe.ps1')

$productName = 'Auto Macro Clicker'
$identifier = 'com.automacroclicker.desktop'
$installer = (Resolve-Path -LiteralPath $InstallerPath).Path
$evidenceFile = [IO.Path]::GetFullPath((Join-Path (Get-Location) $EvidencePath))
$roamingData = Join-Path ([Environment]::GetFolderPath('ApplicationData')) $identifier
$defaultInstallDirectory = Join-Path $env:LOCALAPPDATA $productName
$expectedHash = $ExpectedInstallerSha256.ToUpperInvariant()
$startedAt = Get-Date
$launchedProcess = $null
$installedByRun = $false
$installDirectory = $null
$uninstaller = $null
$ownedShortcuts = @()
$checks = [Collections.Generic.List[object]]::new()
$failure = $null
$appSubsystem = $null

function Add-Check {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Name,
        [Parameter(Mandatory = $true)]
        [bool]$Passed,
        [Parameter(Mandatory = $true)]
        [string]$Detail
    )

    $script:checks.Add([ordered]@{
        name = $Name
        passed = $Passed
        detail = $Detail
    })

    if (-not $Passed) {
        throw "$Name failed: $Detail"
    }
}

function Get-ProductRegistration {
    $uninstallRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    if (-not (Test-Path -LiteralPath $uninstallRoot)) {
        return @()
    }

    return @(
        Get-ChildItem -LiteralPath $uninstallRoot |
            ForEach-Object { Get-ItemProperty -LiteralPath $_.PSPath } |
            Where-Object { $_.DisplayName -eq $script:productName }
    )
}

function Get-ProductShortcuts {
    $roots = @(
        [Environment]::GetFolderPath('Desktop'),
        [Environment]::GetFolderPath('Programs')
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }

    return @(
        foreach ($root in $roots) {
            Get-ChildItem -LiteralPath $root -Filter "$script:productName.lnk" -File -Recurse -ErrorAction SilentlyContinue |
                ForEach-Object { $_.FullName }
        }
    )
}

function Get-UninstallerPath {
    param([Parameter(Mandatory = $true)]$Registration)

    $raw = [string]$Registration.UninstallString
    if ($raw -match '^"([^"]+\.exe)"') {
        return $Matches[1]
    }
    if ($raw -match '^([^\s]+\.exe)') {
        return $Matches[1]
    }

    throw "could not parse uninstall executable from '$raw'"
}

function Wait-Until {
    param(
        [Parameter(Mandatory = $true)]
        [scriptblock]$Condition,
        [int]$TimeoutSeconds = 20
    )

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    do {
        if (& $Condition) {
            return $true
        }
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $deadline)

    return $false
}

function Stop-LaunchedProcess {
    if ($null -eq $script:launchedProcess) {
        return
    }

    $process = Get-Process -Id $script:launchedProcess.Id -ErrorAction SilentlyContinue
    if ($null -eq $process) {
        return
    }

    $null = $process.CloseMainWindow()
    if (-not $process.WaitForExit(5000)) {
        Stop-Process -Id $process.Id -Force
        $process.WaitForExit()
    }
}

function Invoke-Uninstall {
    if (-not $script:installedByRun -or -not $script:uninstaller -or -not (Test-Path -LiteralPath $script:uninstaller)) {
        return
    }

    Stop-LaunchedProcess
    $result = Start-Process -FilePath $script:uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($result.ExitCode -ne 0) {
        throw "uninstaller exited with code $($result.ExitCode)"
    }
}

try {
    Add-Check 'Disposable profile asserted' $DisposableProfile.IsPresent 'The caller explicitly confirmed this is a disposable Windows user profile or VM.'

    $existingProcesses = @(Get-Process | Where-Object { $_.ProcessName -eq 'auto-macro-clicker' })
    Add-Check 'No running product process' ($existingProcesses.Count -eq 0) "Found $($existingProcesses.Count) running product process(es)."

    $existingRegistrations = @(Get-ProductRegistration)
    Add-Check 'No existing product registration' ($existingRegistrations.Count -eq 0) "Found $($existingRegistrations.Count) existing uninstall registration(s)."

    $existingShortcuts = @(Get-ProductShortcuts)
    Add-Check 'No existing product shortcuts' ($existingShortcuts.Count -eq 0) "Found $($existingShortcuts.Count) existing product shortcut(s)."

    Add-Check 'No existing install directory' (-not (Test-Path -LiteralPath $defaultInstallDirectory)) "Existing path: $defaultInstallDirectory"
    Add-Check 'No existing roaming app data' (-not (Test-Path -LiteralPath $roamingData)) "Existing path: $roamingData"

    $installerHash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToUpperInvariant()
    Add-Check 'Installer checksum' ($installerHash -eq $expectedHash) "Expected $expectedHash; actual $installerHash."

    $installerSignature = Get-AuthenticodeSignature -LiteralPath $installer
    if ($RequireSigned) {
        Add-Check 'Installer Authenticode signature' ($installerSignature.Status -eq 'Valid') "Status: $($installerSignature.Status); signer: $($installerSignature.SignerCertificate.Subject)"
    }

    if ($PreflightOnly) {
        Add-Check 'Preflight only' $true 'No installer process was started.'
    } else {
        $installResult = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
        Add-Check 'Installer exit code' ($installResult.ExitCode -eq 0) "Exit code: $($installResult.ExitCode)"
        $installedByRun = $true

        $registrations = @(Get-ProductRegistration)
        Add-Check 'Single product registration created' ($registrations.Count -eq 1) "Found $($registrations.Count) uninstall registration(s)."
        $registration = $registrations[0]

        $installDirectory = ([string]$registration.InstallLocation).Trim().Trim('"')
        Add-Check 'Install location recorded' (-not [string]::IsNullOrWhiteSpace($installDirectory)) "InstallLocation: '$($registration.InstallLocation)'"
        $installDirectory = [IO.Path]::GetFullPath($installDirectory)
        $localRoot = [IO.Path]::GetFullPath($env:LOCALAPPDATA).TrimEnd('\') + '\'
        Add-Check 'Current-user install location' $installDirectory.StartsWith($localRoot, [StringComparison]::OrdinalIgnoreCase) "Install directory: $installDirectory; expected under $localRoot"
        Add-Check 'Install directory created' (Test-Path -LiteralPath $installDirectory -PathType Container) "Install directory: $installDirectory"

        $appExecutable = Join-Path $installDirectory 'auto-macro-clicker.exe'
        Add-Check 'Installed executable created' (Test-Path -LiteralPath $appExecutable -PathType Leaf) "Executable: $appExecutable"
        $appHash = (Get-FileHash -LiteralPath $appExecutable -Algorithm SHA256).Hash.ToUpperInvariant()
        $appSignature = Get-AuthenticodeSignature -LiteralPath $appExecutable
        if ($RequireSigned) {
            Add-Check 'Application Authenticode signature' ($appSignature.Status -eq 'Valid') "Status: $($appSignature.Status); signer: $($appSignature.SignerCertificate.Subject)"
        }

        $uninstaller = Get-UninstallerPath -Registration $registration
        Add-Check 'Uninstaller created' (Test-Path -LiteralPath $uninstaller -PathType Leaf) "Uninstaller: $uninstaller"

        $appSubsystem = Get-WindowsExecutableSubsystem -Path $appExecutable
        Add-Check 'Application GUI subsystem' ($appSubsystem -eq 2) "PE subsystem: $appSubsystem; expected IMAGE_SUBSYSTEM_WINDOWS_GUI (2), not a console executable."

        $ownedShortcuts = @(Get-ProductShortcuts)
        Add-Check 'Product shortcut created' ($ownedShortcuts.Count -gt 0) "Found $($ownedShortcuts.Count) product shortcut(s)."

        $launchedProcess = Start-Process -FilePath $appExecutable -PassThru
        $windowReady = Wait-Until -TimeoutSeconds 30 -Condition {
            $candidate = Get-Process -Id $script:launchedProcess.Id -ErrorAction SilentlyContinue
            if ($null -eq $candidate) {
                return $false
            }
            $candidate.Refresh()
            return $candidate.Responding -and
                $candidate.MainWindowHandle -ne 0 -and
                $candidate.MainWindowTitle -eq $script:productName
        }
        Add-Check 'Responsive main window' $windowReady "Expected a responsive top-level window titled '$productName'."
        $persistenceReady = Wait-Until -Condition { Test-Path -LiteralPath $script:roamingData -PathType Container }
        Add-Check 'Roaming persistence initialized' $persistenceReady "Expected directory: $roamingData"

        Stop-LaunchedProcess
        Invoke-Uninstall

        $registrationRemoved = Wait-Until -Condition { @(Get-ProductRegistration).Count -eq 0 }
        $installDirectoryRemoved = Wait-Until -Condition { -not (Test-Path -LiteralPath $script:installDirectory) }
        Add-Check 'Uninstall registration removed' $registrationRemoved 'The current-user uninstall registration must be absent.'
        Add-Check 'Install directory removed' $installDirectoryRemoved "Install directory still exists: $installDirectory"

        $remainingOwnedShortcuts = @($ownedShortcuts | Where-Object { Test-Path -LiteralPath $_ })
        Add-Check 'Product shortcuts removed' ($remainingOwnedShortcuts.Count -eq 0) "Remaining shortcuts: $($remainingOwnedShortcuts -join ', ')"
        Add-Check 'Roaming persistence retained by uninstall' (Test-Path -LiteralPath $roamingData -PathType Container) "Expected retained app data: $roamingData"
    }
} catch {
    $failure = $_.Exception.Message
    try {
        Stop-LaunchedProcess
        Invoke-Uninstall
    } catch {
        $failure = "$failure Cleanup also failed: $($_.Exception.Message)"
    }
} finally {
    $os = Get-CimInstance Win32_OperatingSystem
    $installerSignature = Get-AuthenticodeSignature -LiteralPath $installer
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $result = [ordered]@{
        schemaVersion = 1
        passed = ($null -eq $failure)
        preflightOnly = $PreflightOnly.IsPresent
        startedAt = $startedAt.ToUniversalTime().ToString('o')
        finishedAt = (Get-Date).ToUniversalTime().ToString('o')
        buildCommit = $BuildCommit.ToLowerInvariant()
        machine = [ordered]@{
            computerName = $env:COMPUTERNAME
            windowsCaption = $os.Caption
            windowsVersion = $os.Version
            windowsBuild = $os.BuildNumber
            user = $identity.Name
            sid = $identity.User.Value
            userProfile = $env:USERPROFILE
            disposableProfileAsserted = $DisposableProfile.IsPresent
        }
        installer = [ordered]@{
            path = $installer
            sizeBytes = (Get-Item -LiteralPath $installer).Length
            sha256 = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToUpperInvariant()
            authenticodeStatus = [string]$installerSignature.Status
            signer = if ($null -eq $installerSignature.SignerCertificate) { $null } else { $installerSignature.SignerCertificate.Subject }
        }
        installedApplication = [ordered]@{
            installDirectory = $installDirectory
            peSubsystem = $appSubsystem
            sha256 = if (Get-Variable appHash -Scope Script -ErrorAction SilentlyContinue) { $appHash } else { $null }
            authenticodeStatus = if (Get-Variable appSignature -Scope Script -ErrorAction SilentlyContinue) { [string]$appSignature.Status } else { $null }
            signer = if ((Get-Variable appSignature -Scope Script -ErrorAction SilentlyContinue) -and $null -ne $appSignature.SignerCertificate) { $appSignature.SignerCertificate.Subject } else { $null }
        }
        checks = @($checks)
        failure = $failure
    }

    $evidenceDirectory = Split-Path -Parent $evidenceFile
    $null = New-Item -ItemType Directory -Path $evidenceDirectory -Force
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $evidenceFile -Encoding utf8
    $result | ConvertTo-Json -Depth 8
}

if ($null -ne $failure) {
    exit 1
}
