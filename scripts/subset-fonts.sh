#!/bin/sh
# Makes assets/fonts/Inter-*.ttf from the static fonts of an Inter release
# (https://github.com/rsms/inter/releases, "extras/ttf"), with only what the
# interface can need (D-025). Requires pyftsubset (pip install fonttools).
#
#     scripts/subset-fonts.sh DIRECTORY_WITH_FULL_FONTS
#
# Kept: Latin, Greek and Cyrillic with combining marks (macOS writes "å" in
# file names as "a" and a ring), punctuation, and all symbols, among them the
# keys of a Mac. File names, contents and search hits are shown in this font.
set -eu
from=$1
to=$(dirname "$0")/../assets/fonts
for weight in Regular Medium; do
  pyftsubset "$from/Inter-$weight.ttf" \
    --unicodes='U+0000-052F,U+1E00-1FFF,U+2000-2BFF,U+FB00-FB06,U+FFFD' \
    --layout-features='kern,mark,mkmk,ccmp,locl' \
    --output-file="$to/Inter-$weight.ttf"
done
