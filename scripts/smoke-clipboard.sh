#!/usr/bin/env bash
# Copies and pastes between Glimt and the system, both ways (D-025). Replaces
# what is on the clipboard.
#
#     scripts/smoke-clipboard.sh PATH_TO_GLIMT
set -euo pipefail
B=$1
export LC_ALL=en_US.UTF-8
out=$(mktemp)
trap 'rm -f "$out"' EXIT
if [ "$(uname)" = Darwin ]; then
  put() { printf %s "$1" | pbcopy; }
  get() { pbpaste; }
else
  put() { TEXT=$1 pwsh -NoProfile -Command 'Set-Clipboard -Value $env:TEXT'; }
  get() {
    pwsh -NoProfile -Command \
      '[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); Get-Clipboard -Raw' | tr -d '\r'
  }
fi
put "Från ett annat program"
GLIMT_SMOKE_SECONDS=8 GLIMT_SMOKE_CLIPBOARD="Från Glimt: åäö €" \
  perl -e 'alarm shift; exec @ARGV' 120 "$B" > "$out" 2>&1 || { cat "$out"; exit 1; }
cat "$out"
grep -q "^pasted=Från ett annat program" "$out" || { echo "::error::pasting failed"; exit 1; }
got=$(get)
[ "$got" = "Från Glimt: åäö €" ] || { echo "::error::copying failed, found: $got"; exit 1; }
if [ "$(uname)" != Darwin ]; then
  # Stays on this computer (D-033). Cannot be seen from outside on macOS.
  mark=$(pwsh -NoProfile -STA -Command 'Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::GetDataObject().GetFormats()' | tr -d '\r')
  grep -qx CanUploadToCloudClipboard <<< "$mark" || { echo "::error::the text may be shared with other devices: $mark"; exit 1; }
fi
echo "clipboard ok"
