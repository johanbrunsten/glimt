#!/usr/bin/env bash
# What an organisation turns off is off, and what was already kept of it goes
# (D-034). For CI: sets and removes policies for the whole computer, which
# takes an administrator.
#
#     scripts/check-policy.sh PATH_TO_GLIMT
set -euo pipefail
B=$1
work=$(mktemp -d)
names="RecentFiles ReadingPositions ReopenTabs Bookmarks Print"
if [ "$(uname)" = Darwin ]; then
  id=io.github.johanbrunsten.glimt
  managed="/Library/Managed Preferences"
  dir=$work
  # As a profile from a management server leaves them: for the computer and
  # for the user.
  lock() {
    {
      echo '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
      for name in $names; do echo "<key>$name</key><false/>"; done
      echo '</dict></plist>'
    } > "$work/policy.plist"
    plutil -lint "$work/policy.plist"
    for place in "$managed" "$managed/$USER"; do
      sudo mkdir -p "$place"
      sudo install -m 644 "$work/policy.plist" "$place/$id.plist"
    done
    sudo killall cfprefsd || true
    sleep 2
    # What the system itself says, in case Glimt does not see it.
    osascript -l JavaScript -e 'ObjC.import("Foundation");
      "the system: RecentFiles is forced = " +
      $.NSUserDefaults.standardUserDefaults.objectIsForcedForKeyInDomain("RecentFiles", "'"$id"'")'
  }
  unlock() {
    sudo rm -f "$managed/$id.plist" "$managed/$USER/$id.plist"
    sudo killall cfprefsd || true
  }
else
  key='HKLM\SOFTWARE\Policies\Glimt'
  dir=$(cygpath -w "$work")
  lock() { for name in $names; do MSYS_NO_PATHCONV=1 reg add "$key" /v "$name" /t REG_DWORD /d 0 /f > /dev/null; done; }
  unlock() { MSYS_NO_PATHCONV=1 reg delete "$key" /f > /dev/null; }
fi
run() {
  {
    printf 'glimt 1\ntheme dark\nactive 0\ntab /hemlig/rapport.pdf\nrecent /hemlig/rapport.pdf\n'
    printf 'read %032x %032x 1700000000 3 0.00 width 1.0000\n' 1 2
    printf 'bookmark %032x 4 1700000000 Hemlig\n' 1
  } > "$work/glimt.conf"
  GLIMT_CONFIG_DIR=$dir GLIMT_SMOKE_SECONDS=4 perl -e 'alarm shift; exec @ARGV' 120 \
    "$B" > "$work/run.txt" 2>&1 || { cat "$work/run.txt"; exit 1; }
  echo "--- $1"
  cat "$work/glimt.conf"
}
run "without a policy"
grep -q '^recent ' "$work/glimt.conf" && grep -q '^read ' "$work/glimt.conf" \
  && grep -q '^bookmark ' "$work/glimt.conf" \
  || { echo "::error::the history was lost without a policy"; exit 1; }
lock
trap unlock EXIT
run "with a policy"
if grep -E '^(recent|read|tab|bookmark) ' "$work/glimt.conf"; then
  echo "::error::the policy was not followed"
  exit 1
fi
print() {
  GLIMT_CONFIG_DIR=$dir GLIMT_SMOKE_SECONDS=5 GLIMT_SMOKE_PRINT="$dir/out.pdf" perl -e 'alarm shift; exec @ARGV' 120 \
    "$B" "$(dirname "$0")/../crates/glimt-core/assets/selftest.pdf" > "$work/run.txt" 2>&1 || { cat "$work/run.txt"; exit 1; }
}
print
if [ -e "$work/out.pdf" ]; then echo "::error::printed though the policy forbids it"; exit 1; fi
echo "policy ok"
