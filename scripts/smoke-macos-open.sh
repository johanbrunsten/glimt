#!/usr/bin/env bash
# Launch Glimt.app through LaunchServices with a PDF, exactly as Finder's
# "Öppna med" does (an Apple Event, not argv), and check the path arrived.
set -euo pipefail
APP="${1:?usage: smoke-macos-open.sh path/to/Glimt.app}"
APP="$(cd "$(dirname "$APP")" && pwd)/$(basename "$APP")"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

tmp=$(mktemp -d)
pdf="$tmp/Öppna med test.pdf"
cp "$ROOT/crates/glimt-core/assets/selftest.pdf" "$pdf"

# Register the bundle so LaunchServices knows its document types.
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true

open -n -W --env GLIMT_SMOKE_SECONDS=3 --stdout "$tmp/out.txt" --stderr "$tmp/err.txt" -a "$APP" "$pdf"
echo "--- stdout"; cat "$tmp/out.txt"; echo "--- stderr"; cat "$tmp/err.txt"

# Compare in NFC: HFS+/APFS may hand back decomposed (NFD) å/ä/ö.
want=$(python3 -I -c 'import sys,unicodedata;print(unicodedata.normalize("NFC",sys.argv[1]))' "$pdf")
got=$(python3 -I -c 'import sys,unicodedata;print(unicodedata.normalize("NFC",open(sys.argv[1],encoding="utf-8").read()))' "$tmp/out.txt")
if grep -qF "received_file=$want" <<< "$got" || grep -qF "received_file=/private$want" <<< "$got"; then
  echo "Apple Event open: OK"
else
  echo "::error::Glimt did not receive the file via Apple Events"; exit 1
fi
