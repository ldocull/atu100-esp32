# Build script for ATU100-ESP32 (PIC16F1938, XC8)
# Usage: .\build.ps1 [-Clean] [-Debug]
param(
    [switch]$Clean,
    [switch]$Debug
)

$ErrorActionPreference = 'Stop'
$Root    = $PSScriptRoot
$Device  = '16F1938'
$Name    = 'ATU100-ESP32'
$Out     = Join-Path $Root 'build'
$Xc8     = 'C:\Program Files\Microchip\xc8\v3.00\bin\xc8-cc.exe'

if ($Clean) {
    if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
    Write-Host 'Cleaned build folder.'
    return
}

if (-not (Test-Path $Xc8)) { $Xc8 = 'xc8-cc' }
New-Item -ItemType Directory -Force $Out | Out-Null

Push-Location $Root
try {
$Sources = @(Get-ChildItem (Join-Path $Root 'src') -Recurse -Include *.c, *.s, *.S |
    ForEach-Object { $_.FullName.Substring($Root.Length + 1) -replace '\\', '/' })
if (-not $Sources) { throw 'No source files in src\' }

$CcArgs = @(
    "-mcpu=$Device",
    '-std=c99',
    '-Wall',
    "-Isrc",
    "-Wl,-Map=build/$Name.map",
    '-mstack=compiled:auto:auto',
    "-o", "build/$Name.elf"
)
if ($Debug) { $CcArgs += @('-O0', '-D__DEBUG=1') } else { $CcArgs += @('-O2') }

Write-Host "xc8-cc $($CcArgs -join ' ') <$($Sources.Count) source file(s)>"
& $Xc8 @CcArgs @Sources
if ($LASTEXITCODE -ne 0) { throw "xc8-cc failed (exit $LASTEXITCODE)" }

Write-Host "Build OK: $(Join-Path $Out "$Name.hex")"
} finally { Pop-Location }
