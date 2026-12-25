#!/usr/bin/env bash
# Glimt must not be able to use the network (D-033). Looks for network code in
# the program, and for connections while a document is open. On macOS also that
# the system refuses the running program the network.
#
#     scripts/check-no-network.sh PATH_TO_GLIMT DOCUMENT.pdf
set -euo pipefail
B=$1
D=$2
export LC_ALL=C
fail=0
bad() { echo "::error::$1"; fail=1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Names that are looked up while running are text in the program, in one or
# two bytes per character.
names() { { cat "$B"; tr -d '\0' < "$B"; } | grep -aoiE "$1" | sort -u || true; }

if [ "$(uname)" = Darwin ]; then
  linked=$(otool -L "$B" | tail -n +2 | grep -iE 'CFNetwork|/Network\.framework|WebKit|libcurl|NetworkExtension|MultipeerConnectivity|CloudKit' || true)
  calls=$(nm -u "$B" | grep -E '^ *_(socket|socketpair|connect|connectx|bind|listen|accept|send|sendto|sendmsg|getaddrinfo|gethostbyname|CFSocket.*|CFStreamCreatePair.*|CFHTTP.*|CFURL(Connection|Request).*|nw_.*)$' || true)
  text=$(names 'NSURL(Session|Connection|Request)|WKWebView|CKContainer|NSUbiquitous[A-Za-z]*')
else
  linked=$(dumpbin //nologo //dependents "$B" | tr -d '\r' | grep -iE '^ *(ws2_32|wsock32|mswsock|winhttp|wininet|urlmon|webio|dnsapi|iphlpapi|httpapi|winrnr|rasapi32|bits.*|qmgr.*)\.dll' || true)
  calls=""
  text=$(names '(ws2_32|wsock32|mswsock|winhttp|wininet|urlmon|webio|dnsapi)\.dll|WSAStartup|WinHttpOpen|InternetOpen[AW]|URLDownloadToFile')
fi
[ -z "$linked" ] || bad "network library linked: $linked"
[ -z "$calls" ] || bad "network functions used: $calls"
[ -z "$text" ] || bad "network names in the program: $text"

GLIMT_SMOKE_SECONDS=8 "$B" "$D" > "$work/run.txt" 2>&1 & pid=$!
sleep 5
if [ "$(uname)" = Darwin ]; then
  python3 - "$pid" <<'P' || bad "the system does not refuse Glimt the network"
import ctypes, os, sys
check = ctypes.CDLL("/usr/lib/libSystem.B.dylib").sandbox_check
check.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int]
name = lambda s: ctypes.c_char_p(s.encode())
for who, pid, expected in (("this script", os.getpid(), 0), ("Glimt", int(sys.argv[1]), 1)):
    found = [check(pid, f"network-{w}".encode(), 0) for w in ("outbound", "bind")]
    print(f"{who}: network refused {found}")
    if found != [expected] * 2:
        sys.exit(1)
# The print service of the computer is the only exception (D-040).
PATH = 1
for path, expected in (("cupsd", 0), ("cupsd2", 1), ("mDNSResponder", 1), ("syslog", 1)):
    found = check(int(sys.argv[1]), b"network-outbound", PATH, name(f"/private/var/run/{path}"))
    print(f"Glimt: {path} refused {found}")
    if found != expected:
        sys.exit(1)
P
  open=$(lsof -nP -a -i -p "$pid" 2>/dev/null || true)
else
  # Git Bash has process numbers of its own.
  win=$(cat "/proc/$pid/winpid")
  open=$(powershell -NoProfile -Command "Get-Process -Id $win | ForEach-Object { 'found ' + \$_.Name }; Get-NetTCPConnection -OwningProcess $win -ErrorAction SilentlyContinue | Out-String; Get-NetUDPEndpoint -OwningProcess $win -ErrorAction SilentlyContinue | Out-String" | tr -d '\r' | grep -v '^ *$' || true)
  grep -qx 'found glimt' <<< "$open" || bad "Glimt was not found running: $open"
  open=$(grep -vx 'found glimt' <<< "$open" || true)
fi
[ -z "$open" ] || bad "connections: $open"
wait "$pid" || { cat "$work/run.txt"; bad "Glimt failed"; }
grep -q '^first_page_ms=' "$work/run.txt" || { cat "$work/run.txt"; bad "no page was shown"; }
if grep 'could not be' "$work/run.txt"; then bad "a protection is missing"; fi
[ $fail = 0 ] && echo "no network: ok"
exit $fail
