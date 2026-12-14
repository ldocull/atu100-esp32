# Windows version of fetch-upstream.sh. Needs git on PATH.
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $PSScriptRoot
$commit = "430d02127d270eb1737f2c236349884c6dc51c62"
if (Test-Path "$here\upstream") { Remove-Item -Recurse -Force "$here\upstream" }
git clone --quiet https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards "$here\upstream\repo"
git -C "$here\upstream\repo" checkout --quiet $commit
Copy-Item -Recurse "$here\upstream\repo\ATU_100_EXT_board\FirmWare_PIC16F1938\1938_EXT_board_sources_V_3.2" "$here\upstream\fw_3.2"
Copy-Item "$here\upstream\repo\ATU_100_EXT_board\Schematic_ATU-100 7x7.pdf" "$here\upstream\"
Write-Host "Firmware 3.2 sources are in pic\upstream\fw_3.2"
