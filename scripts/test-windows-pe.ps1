[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib/windows-pe.ps1')

# These minimal header fixtures are inert bytes, never loadable applications.
function New-PeFixture {
    param(
        [uint16]$Magic = 0x020B,
        [uint16]$Subsystem = 2
    )

    $bytes = [byte[]]::new(256)
    $stream = [IO.MemoryStream]::new($bytes)
    $writer = [IO.BinaryWriter]::new($stream)
    try {
        $writer.Write([uint16]0x5A4D)
        $stream.Position = 0x3C
        $writer.Write([uint32]128)
        $stream.Position = 128
        $writer.Write([uint32]0x00004550)
        $stream.Position = 148
        $writer.Write([uint16]70)
        $stream.Position = 152
        $writer.Write($Magic)
        $stream.Position = 220
        $writer.Write($Subsystem)
        return ,$bytes
    } finally {
        $writer.Dispose()
    }
}

$fixtureDirectory = Join-Path ([IO.Path]::GetTempPath()) ('amc-pe-contract-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $fixtureDirectory
$fixturePath = Join-Path $fixtureDirectory 'header-fixture.exe'
$passed = 0

function Test-PeFixture {
    param(
        [string]$Name,
        [byte[]]$Bytes,
        [uint16]$ExpectedSubsystem = 2,
        [string]$ExpectedError
    )

    [IO.File]::WriteAllBytes($script:fixturePath, $Bytes)
    $actual = $null
    $failure = $null
    try {
        $actual = Get-WindowsExecutableSubsystem -Path $script:fixturePath
    } catch {
        $failure = $_.Exception.Message
    }
    if ($ExpectedError) {
        if (-not $failure -or $failure -notlike $ExpectedError) {
            throw "$Name expected error '$ExpectedError'; actual error '$failure'."
        }
    } elseif ($failure -or $actual -ne $ExpectedSubsystem) {
        throw "$Name expected subsystem $ExpectedSubsystem; actual '$actual'; error '$failure'."
    }
    $script:passed += 1
}

try {
    Test-PeFixture 'PE32 GUI' (New-PeFixture -Magic 0x010B)
    Test-PeFixture 'PE32+ GUI' (New-PeFixture)
    Test-PeFixture 'PE32 console is not GUI' (New-PeFixture -Magic 0x010B -Subsystem 3) -ExpectedSubsystem 3
    Test-PeFixture 'PE32+ console is not GUI' (New-PeFixture -Subsystem 3) -ExpectedSubsystem 3

    Test-PeFixture 'Empty file' ([byte[]]::new(0)) -ExpectedError 'Truncated DOS header.*'
    Test-PeFixture 'Truncated DOS header' ([byte[]]::new(63)) -ExpectedError 'Truncated DOS header.*'
    $bytes = New-PeFixture
    $bytes[0] = 0
    Test-PeFixture 'Invalid DOS signature' $bytes -ExpectedError 'Invalid DOS signature*'
    $bytes = New-PeFixture
    $bytes[60] = 0
    Test-PeFixture 'Overlapping PE header' $bytes -ExpectedError 'PE header offset*'
    $bytes = New-PeFixture
    $bytes[60] = 255
    Test-PeFixture 'PE header beyond file' $bytes -ExpectedError 'PE header offset*'
    $bytes = New-PeFixture
    $bytes[63] = 255
    Test-PeFixture 'Large unsigned PE offset' $bytes -ExpectedError 'PE header offset*'
    $bytes = New-PeFixture
    $bytes[128] = 0
    Test-PeFixture 'Invalid PE signature' $bytes -ExpectedError 'Invalid PE signature*'
    $bytes = New-PeFixture
    $bytes[148] = 69
    Test-PeFixture 'Declared optional header misses subsystem' $bytes -ExpectedError 'Truncated PE optional header*'
    $bytes = New-PeFixture
    $bytes[148] = 255
    Test-PeFixture 'Declared optional header beyond file' $bytes -ExpectedError 'Truncated PE optional header*'
    $bytes = New-PeFixture
    Test-PeFixture 'Actual file truncated before subsystem' ([byte[]]$bytes[0..220]) -ExpectedError 'Truncated PE optional header*'
    Test-PeFixture 'Unsupported optional magic' (New-PeFixture -Magic 0x0107) -ExpectedError 'Unsupported PE optional-header format*'

    Write-Output "Windows PE subsystem contracts: $passed fixture(s) passed; no application launched."
} finally {
    Remove-Item -LiteralPath $fixtureDirectory -Recurse -Force
}
