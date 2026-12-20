#!/bin/sh
# Checks that vendor/mupdf-sys is the published crate plus the patch beside it,
# and nothing else. Needs the network.
set -eu
cd "$(dirname "$0")/.."
version=0.8.0
sum=$(sed -n 's/^sha256 //p' vendor/mupdf-sys.sha256)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sSfL "https://static.crates.io/crates/mupdf-sys/mupdf-sys-$version.crate" -o "$tmp/crate"
echo "$sum  $tmp/crate" | shasum -a 256 -c - >/dev/null
tar -xzf "$tmp/crate" -C "$tmp"
rm -f "$tmp/mupdf-sys-$version/.cargo_vcs_info.json"
patch -s -d "$tmp/mupdf-sys-$version" -p1 <vendor/mupdf-sys.patch
diff -r "$tmp/mupdf-sys-$version" vendor/mupdf-sys
echo "vendor/mupdf-sys is mupdf-sys $version plus vendor/mupdf-sys.patch"
