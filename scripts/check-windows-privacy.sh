#!/usr/bin/env bash
# What Glimt leaves behind on Windows (D-033): which documents were read stays
# out of the folder that may be copied to a server, and a crash gives no
# report with the memory of the program. For CI: changes settings for Windows
# Error Reporting.
#
#     scripts/check-windows-privacy.sh PATH_TO_GLIMT
set -euo pipefail
B=$1
fail=0
bad() { echo "::error::$1"; fail=1; }

work=$(mktemp -d)
mkdir -p "$work/roaming/Glimt" "$work/local"
printf 'glimt 1\ntheme dark\nwindow normal 900 600 40 40\nactive 0\ntab C:\\hemlig\\rapport.pdf\nrecent C:\\hemlig\\rapport.pdf\n' \
  > "$work/roaming/Glimt/glimt.conf"
APPDATA=$(cygpath -w "$work/roaming") LOCALAPPDATA=$(cygpath -w "$work/local") "$B" > "$work/run.txt" 2>&1 & pid=$!
sleep 6
powershell -NoProfile -Command "Stop-Process -Id $(cat "/proc/$pid/winpid")"
wait "$pid" || true
echo "roaming:"; cat "$work/roaming/Glimt/glimt.conf"
echo "local:"; cat "$work/local/Glimt/history.conf"
[ "$(tr -d '\r' < "$work/roaming/Glimt/glimt.conf")" = "$(printf 'glimt 1\ntheme dark')" ] || bad "more than choices in the roaming folder"
grep -q 'rapport' "$work/local/Glimt/history.conf" || bad "the history was lost"
if grep -r hemlig "$work/roaming"; then bad "a document is mentioned in the roaming folder"; fi

wer='HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting'
MSYS_NO_PATHCONV=1 reg add "$wer" /v Disabled /t REG_DWORD /d 0 /f > /dev/null
MSYS_NO_PATHCONV=1 reg add "$wer" /v DontShowUI /t REG_DWORD /d 1 /f > /dev/null
reports() {
  powershell -NoProfile -Command "@(Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='Windows Error Reporting','Application Error'} -ErrorAction SilentlyContinue | Where-Object { \$_.Message -match 'glimt' }).Count" | tr -d '\r'
}
py=$(command -v python3 || command -v python)
for kind in bare fault abort; do
  before=$(reports)
  # Git Bash turns error reports off for all it starts, and that is inherited.
  # The flag is CREATE_DEFAULT_ERROR_MODE: as when started by a user.
  GLIMT_SMOKE_CRASH=$kind "$py" -c '
import subprocess, sys
code = subprocess.run([sys.argv[1], "--version"], creationflags=0x04000000, timeout=60).returncode
print(f"exit code {code & 0xffffffff:#x}")
sys.exit(code == 0)' "$(cygpath -w "$B")" || bad "$kind: did not crash"
  sleep 10
  declare "$kind=$(($(reports) - before))"
  echo "crash $kind: ${!kind} reports"
done
if [ "$bare" = 0 ]; then
  powershell -NoProfile -Command "Get-Service WerSvc | Out-String; Get-WinEvent -LogName Application -MaxEvents 8 | Format-List TimeCreated, ProviderName, Message | Out-String"
fi
# Without protection there must be one, or this shows nothing.
[ "$bare" -gt 0 ] || bad "Windows made no report without protection either"
[ "$fault" = 0 ] || bad "Windows made a report of a crash"
exit $fail
