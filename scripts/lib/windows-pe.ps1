# Read the PE subsystem without loading or launching the executable.
# Field layout: https://learn.microsoft.com/en-us/windows/win32/debug/pe-format
function Get-WindowsExecutableSubsystem {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    $stream = [IO.File]::OpenRead([IO.Path]::GetFullPath($Path))
    $reader = $null
    try {
        $reader = [IO.BinaryReader]::new($stream)
        if ($stream.Length -lt 64) {
            throw 'Truncated DOS header.'
        }
        if ($reader.ReadUInt16() -ne 0x5A4D) {
            throw 'Invalid DOS signature; expected MZ.'
        }

        $stream.Position = 0x3C
        $peOffset = [long]$reader.ReadUInt32()
        if ($peOffset -lt 64 -or $peOffset -gt $stream.Length - 24) {
            throw 'PE header offset is outside the executable.'
        }
        $stream.Position = $peOffset
        if ($reader.ReadUInt32() -ne 0x00004550) {
            throw 'Invalid PE signature.'
        }

        $stream.Position = $peOffset + 20
        $optionalHeaderSize = $reader.ReadUInt16()
        $optionalHeaderOffset = $peOffset + 24
        if ($optionalHeaderSize -lt 70 -or $optionalHeaderOffset -gt $stream.Length - $optionalHeaderSize) {
            throw 'Truncated PE optional header.'
        }
        $stream.Position = $optionalHeaderOffset
        $magic = $reader.ReadUInt16()
        if ($magic -ne 0x010B -and $magic -ne 0x020B) {
            throw 'Unsupported PE optional-header format; expected PE32 or PE32+.'
        }

        # Both PE32 and PE32+ store the two-byte Subsystem field at offset 68.
        $stream.Position = $optionalHeaderOffset + 68
        return $reader.ReadUInt16()
    } finally {
        if ($null -ne $reader) {
            $reader.Dispose()
        } else {
            $stream.Dispose()
        }
    }
}
