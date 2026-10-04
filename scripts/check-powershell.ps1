[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$failed = $false
$scripts = @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' -File -Recurse)

foreach ($script in $scripts) {
    $tokens = $null
    $parseErrors = $null
    [Management.Automation.Language.Parser]::ParseFile(
        $script.FullName,
        [ref]$tokens,
        [ref]$parseErrors
    ) | Out-Null

    foreach ($parseError in $parseErrors) {
        $failed = $true
        Write-Output "$($script.FullName):$($parseError.Extent.StartLineNumber): $($parseError.Message)"
    }
}

if ($failed) {
    exit 1
}

Write-Output "PowerShell syntax: $($scripts.Count) script(s) passed"
