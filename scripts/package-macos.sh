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

# The Liquid Glass icon of macOS 26 (D-041). Only Xcode 26 and later can compile
# it. Earlier systems, and builds without that Xcode, show glimt.icns.
XCODE="" NEWEST=0
for dir in "$(xcode-select -p 2>/dev/null || true)" /Applications/Xcode*.app/Contents/Developer; do
    [ -x "$dir/usr/bin/actool" ] || continue
    major="$(DEVELOPER_DIR="$dir" xcodebuild -version 2>/dev/null | sed -n 's/^Xcode \([0-9]*\).*/\1/p')"
    if [ "${major:-0}" -ge 26 ] && [ "$major" -gt "$NEWEST" ]; then
        XCODE="$dir" NEWEST="$major"
    fi
done
if [ -n "$XCODE" ]; then
    ICON="$(mktemp -d)"
    trap 'rm -rf "$ICON"' EXIT
    DEVELOPER_DIR="$XCODE" xcrun actool "$ROOT/assets/icon/Glimt.icon" \
        --compile "$ICON" --app-icon Glimt --output-partial-info-plist "$ICON/partial.plist" \
        --platform macosx --target-device mac --minimum-deployment-target 12.0 \
        --enable-icon-stack-fallback-generation=disabled --errors --warnings
    [ -s "$ICON/Assets.car" ] || { echo "actool made no Assets.car" >&2; exit 1; }
    cp "$ICON/Assets.car" "$APP/Contents/Resources/Assets.car"
    plutil -insert CFBundleIconName -string Glimt "$APP/Contents/Info.plist"
    echo "compiled the icon for macOS 26 ($(wc -c < "$ICON/Assets.car" | tr -d ' ') bytes, Xcode $NEWEST)"
elif [ -n "${CI:-}" ]; then
    echo "no Xcode 26 or later to compile the icon with" >&2
    exit 1
else
    echo "warning: no Xcode 26 or later; macOS 26 will show the flat icon" >&2
fi
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Ad hoc signature (required on Apple Silicon). One executable, so no --deep.
codesign --force --sign - "$APP"
codesign --verify --strict --verbose=2 "$APP"

# ditto keeps attributes and the signature intact.
(cd "$OUT" && ditto -c -k --keepParent Glimt.app Glimt-macos-arm64.zip)
echo "built $APP and $OUT/Glimt-macos-arm64.zip (version $VERSION)"
