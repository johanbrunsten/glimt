#!/usr/bin/env bash
# Verify glimt.exe is a single self-contained file: static CRT, and only
# DLLs that ship with every Windows 10/11 install. Needs dumpbin (MSVC env).
set -euo pipefail
EXE="${1:?usage: check-windows-binary.sh path/to/glimt.exe}"

deps=$(dumpbin //nologo //dependents "$EXE" | tr -d '\r' | awk '/Image has the following dependencies/{f=1;next} /Summary/{f=0} f && NF {print $1}')
echo "DLL dependencies:"; echo "$deps" | sed 's/^/  /'

fail=0
while read -r dll; do
  [ -z "$dll" ] && continue
  lower=$(echo "$dll" | tr 'A-Z' 'a-z')
  case "$lower" in
    vcruntime*|msvcp*|ucrtbase*|api-ms-win-crt-*)
      echo "::error::dynamic CRT dependency: $dll (expected static CRT)"; fail=1; continue ;;
    api-ms-win-*|ext-ms-win-*)
      continue ;;  # API sets resolved by the OS loader
  esac
  if [ ! -f "/c/Windows/System32/$lower" ] && [ ! -f "/c/Windows/System32/$dll" ]; then
    echo "::error::$dll is not a Windows system DLL"; fail=1
  fi
done <<< "$deps"

echo "Manifest and resources:"
# The manifest is embedded as RT_MANIFEST; check the asInvoker string is present.
if grep -a -q 'level="asInvoker"' "$EXE"; then echo "  asInvoker manifest: present"; else echo "::error::asInvoker manifest missing"; fail=1; fi
if grep -a -q 'PerMonitorV2' "$EXE"; then echo "  PerMonitorV2: present"; else echo "::error::DPI awareness missing"; fail=1; fi

exit $fail
