#!/usr/bin/env bash
# Build Glimt.app from a release binary, ad hoc sign it and zip it.
#
#   scripts/package-macos.sh [path/to/glimt] [out-dir]
#
# Defaults: target/release/glimt, dist/. Produces dist/Glimt.app and
# dist/Glimt-macos-arm64.zip.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$ROOT/target/release/glimt}"
OUT="${2:-$ROOT/dist}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

[ -x "$BIN" ] || { echo "binary not found: $BIN" >&2; exit 1; }
lipo -archs "$BIN" | grep -qx arm64 || { echo "expected an arm64-only binary" >&2; exit 1; }

APP="$OUT/Glimt.app"
rm -rf "$APP" "$OUT/Glimt-macos-arm64.zip"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN" "$APP/Contents/MacOS/glimt"
cp "$ROOT/assets/icon/glimt.icns" "$APP/Contents/Resources/glimt.icns"
sed "s/@VERSION@/$VERSION/g" "$ROOT/packaging/macos/Info.plist" > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
# macOS 26 and later show this one, with Liquid Glass (D-041).
if [ -f "$ROOT/assets/icon/Assets.car" ]; then
    cp "$ROOT/assets/icon/Assets.car" "$APP/Contents/Resources/Assets.car"
    plutil -insert CFBundleIconName -string Glimt "$APP/Contents/Info.plist"
elif [ -n "${CI:-}" ]; then
    echo "assets/icon/Assets.car is missing" >&2
    exit 1
else
    echo "warning: flat icon only; run scripts/compile-icon.sh first for the other" >&2
fi
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Ad hoc signature (required on Apple Silicon). One executable, so no --deep.
codesign --force --sign - "$APP"
codesign --verify --strict --verbose=2 "$APP"

# ditto keeps attributes and the signature intact.
(cd "$OUT" && ditto -c -k --keepParent Glimt.app Glimt-macos-arm64.zip)
ls -l "$APP/Contents/Resources" "$OUT/Glimt-macos-arm64.zip"
echo "built $APP and $OUT/Glimt-macos-arm64.zip (version $VERSION)"
