#!/usr/bin/env bash
# Open PDFs in Glimt.app through LaunchServices, exactly as Finder's "Öppna
# med" does (an Apple Event, not argv): first on a cold launch, then while
# that instance is already running. Checks that both arrive and are shown.
set -euo pipefail
APP="${1:?usage: smoke-macos-open.sh path/to/Glimt.app}"
APP="$(cd "$(dirname "$APP")" && pwd)/$(basename "$APP")"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if pgrep -f "$APP/Contents/MacOS/" > /dev/null; then
  echo "Glimt körs redan från $APP; stäng den först"; exit 1
fi

tmp=$(mktemp -d)
cold="$tmp/Öppna med test.pdf"
warm="$tmp/Redan igång åäö.pdf"
cp "$ROOT/crates/glimt-core/assets/selftest.pdf" "$cold"
cp "$ROOT/crates/glimt-core/assets/selftest.pdf" "$warm"

# Register the bundle so LaunchServices knows its document types.
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true

open -n -W --env GLIMT_SMOKE_SECONDS=8 --stdout "$tmp/out.txt" --stderr "$tmp/err.txt" -a "$APP" "$cold" &
opener=$!
sleep 4
open -a "$APP" "$warm"
wait "$opener"
echo "--- stdout"; cat "$tmp/out.txt"; echo "--- stderr"; cat "$tmp/err.txt"

# Compare in NFC: HFS+/APFS may hand back decomposed (NFD) å/ä/ö.
nfc() { python3 -I -c 'import sys,unicodedata;print(unicodedata.normalize("NFC",sys.stdin.read()),end="")'; }
got=$(nfc < "$tmp/out.txt")
for f in "$cold" "$warm"; do
  want=$(printf %s "$f" | nfc)
  if ! grep -qxF -e "received_file=$want" -e "received_file=/private$want" <<< "$got"; then
    echo "::error::Glimt did not receive $f via Apple Events"; exit 1
  fi
done
shown=$(grep -c '^first_page_ms=' "$tmp/out.txt" || true)
if [ "$shown" -ne 2 ]; then
  echo "::error::expected 2 pages shown, got $shown"; exit 1
fi
echo "Apple Event open, cold and while running: OK"
