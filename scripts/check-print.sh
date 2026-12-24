#!/usr/bin/env bash
# Prints to PDF files through the system's own printing, looks at the results
# in Glimt, and checks that an organisation can turn it off (D-040).
#
#     scripts/check-print.sh PATH_TO_GLIMT [FOLDER_FOR_PICTURES]
set -euo pipefail
B=$1
pictures=${2:-}
here=$(dirname "$0")
py=$(command -v python3 || command -v python)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
native() { if command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
run() { # SECONDS FILE
  GLIMT_SMOKE_LOOK=light GLIMT_SMOKE_SECONDS=$1 perl -e 'alarm shift; exec @ARGV' 60 \
    "$B" "$(native "$2")" > "$work/run.txt" 2>&1 || { cat "$work/run.txt"; exit 1; }
}
check() { # NAME DOCUMENT PAGES
  GLIMT_SMOKE_PRINT=$(native "$work/$1.pdf") run 6 "$2"
  grep -q '^printed=Ended(Ok(()))' "$work/run.txt" \
    || { cat "$work/run.txt"; echo "::error::$1 was not printed"; exit 1; }
  GLIMT_SMOKE_SCREENSHOT=$(native "$work/$1.bmp") run 5 "$work/$1.pdf"
  grep -q "pages=$3\b" "$work/run.txt" \
    || { cat "$work/run.txt"; echo "::error::$1 has not $3 pages"; exit 1; }
  if [ -n "$pictures" ]; then cp "$work/$1.bmp" "$pictures/print-$1.bmp"; fi
}
data="$here/../crates/glimt-core"
check colour "$data/assets/selftest.pdf" 1
"$py" "$here/check_screenshot.py" "$work/colour.bmp"
check text "$data/tests/data/search.pdf" 3
"$py" "$here/print_frames.py" make "$work/three-sizes.pdf"
check frames "$work/three-sizes.pdf" 3
"$py" "$here/print_frames.py" check "$work/frames.bmp"

GLIMT_SMOKE_LOCK=Print GLIMT_SMOKE_PRINT=$(native "$work/locked.pdf") run 5 "$data/assets/selftest.pdf"
if [ -e "$work/locked.pdf" ]; then echo "::error::printed though it is turned off"; exit 1; fi
echo "print ok"
