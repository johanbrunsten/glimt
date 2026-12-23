#!/usr/bin/env bash
# Copies and pastes between Glimt and the system, both ways (D-025). Replaces
# what is on the clipboard. On Windows it also sets and removes a policy: for CI.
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
  marked() {
    pwsh -NoProfile -STA -Command 'Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::GetDataObject().GetFormats()' \
      | tr -d '\r' | grep -x CanUploadToCloudClipboard > /dev/null
  }
  marked || { echo "::error::the text may be shared with other devices"; exit 1; }
  # With sharing chosen in the settings the mark is gone, unless the
  # organisation has turned it off.
  dir=$(mktemp -d)
  printf 'glimt 1\nshare-copied on\n' > "$dir/glimt.conf"
  copy() {
    GLIMT_CONFIG_DIR=$(cygpath -w "$dir") GLIMT_SMOKE_SECONDS=8 GLIMT_SMOKE_CLIPBOARD=$1 \
      perl -e 'alarm shift; exec @ARGV' 120 "$B" > "$out" 2>&1 || { cat "$out"; exit 1; }
    [ "$(get)" = "$1" ] || { echo "::error::copying failed: $1"; exit 1; }
  }
  copy "delas"
  if marked; then echo "::error::sharing was chosen but is not possible"; exit 1; fi
  policy='HKLM\SOFTWARE\Policies\Microsoft\Windows\System'
  MSYS_NO_PATHCONV=1 reg add "$policy" /v AllowCrossDeviceClipboard /t REG_DWORD /d 0 /f > /dev/null
  copy "delas inte"
  MSYS_NO_PATHCONV=1 reg delete "$policy" /v AllowCrossDeviceClipboard /f > /dev/null
  marked || { echo "::error::shared although the organisation has turned it off"; exit 1; }
fi
echo "clipboard ok"
