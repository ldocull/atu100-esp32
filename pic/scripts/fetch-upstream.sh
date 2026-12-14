#!/usr/bin/env sh
# Downloads N7DDC's original ATU-100 firmware 3.2 sources (PIC16F1938, Extended board) into
# pic/upstream/ for reference while porting. The folder is git-ignored: the original has no
# license file, so this repo does not redistribute it.
set -e
here="$(cd "$(dirname "$0")/.." && pwd)"
commit=430d02127d270eb1737f2c236349884c6dc51c62
rm -rf "$here/upstream"
git clone --quiet https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards "$here/upstream/repo"
git -C "$here/upstream/repo" checkout --quiet "$commit"
cp -r "$here/upstream/repo/ATU_100_EXT_board/FirmWare_PIC16F1938/1938_EXT_board_sources_V_3.2" "$here/upstream/fw_3.2"
cp "$here/upstream/repo/ATU_100_EXT_board/Schematic_ATU-100 7x7.pdf" "$here/upstream/"
echo "Firmware 3.2 sources are in pic/upstream/fw_3.2"
