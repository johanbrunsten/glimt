#!/usr/bin/env bash
# Cold-start measurement on real hardware: launches Glimt.app N times via
# LaunchServices (like a Dock/Finder launch) and prints per-run phases and
# the median time to first frame. Close other heavy apps first.
#
#   scripts/measure-startup-macos.sh [dist/Glimt.app] [runs=15]
set -euo pipefail
APP="${1:-dist/Glimt.app}"; N="${2:-15}"
APP="$(cd "$(dirname "$APP")" && pwd)/$(basename "$APP")"
tmp=$(mktemp -d)
echo "load: $(uptime | sed 's/.*load averages*: //')"
for i in $(seq 1 "$N"); do
  open -n -W --stdout "$tmp/o" --stderr "$tmp/e" -a "$APP" --args --exit-after-first-frame
  line=$(cat "$tmp/e" "$tmp/o" | grep -E '^(phase|first_frame)' | sed 's/phase //' | tr '\n' ' ')
  echo "$i: $line"
  grep -o 'first_frame_ms=[0-9.]*' "$tmp/o" | cut -d= -f2 >> "$tmp/ff"
done
sort -n "$tmp/ff" | awk '{a[NR]=$1} END {m=(NR%2)?a[(NR+1)/2]:(a[NR/2]+a[NR/2+1])/2; printf "first frame: median %.1f ms, min %.1f, max %.1f (n=%d)\n", m, a[1], a[NR], NR}'
