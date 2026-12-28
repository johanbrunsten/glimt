#!/usr/bin/env bash
# Compile assets/icon/Glimt.icon to Assets.car, the Liquid Glass icon that
# macOS 26 and later show (D-041), for scripts/package-macos.sh.
#
#   scripts/compile-icon.sh [preview.png]
#
# Needs Xcode 27: earlier ones can't read what Icon Composer 27 saves. With a
# path, it also saves the icon as this Mac shows it.
set -euo pipefail

ICONS="$(cd "$(dirname "$0")/.." && pwd)/assets/icon"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# For macOS 26 and later only: earlier systems get glimt.icns (make_icons.py),
# and pictures for them in here as well would add 2 MB.
xcodebuild -version
mkdir "$TMP/out"
xcrun actool "$ICONS/Glimt.icon" --compile "$TMP/out" --app-icon Glimt \
    --output-partial-info-plist "$TMP/partial.plist" --platform macosx --target-device mac \
    --minimum-deployment-target 26.0 \
    --output-format human-readable-text --errors --warnings --notices
[ -s "$TMP/out/Assets.car" ] || { echo "actool made no Assets.car" >&2; exit 1; }
cp "$TMP/out/Assets.car" "$ICONS/Assets.car"
xcrun assetutil --info "$ICONS/Assets.car" | grep -E '"(AssetType|Appearance|Name|PixelWidth)"' | sort | uniq -c
ls -l "$ICONS/Assets.car"

[ $# -ge 1 ] || exit 0
APP="$TMP/Preview.app/Contents"
mkdir -p "$APP/MacOS" "$APP/Resources"
cp /usr/bin/true "$APP/MacOS/glimt"
cp "$ICONS/Assets.car" "$ICONS/glimt.icns" "$APP/Resources/"
sed "s/@VERSION@/0/g" "$ICONS/../../packaging/macos/Info.plist" > "$APP/Info.plist"
plutil -insert CFBundleIconName -string Glimt "$APP/Info.plist"
swift "$(dirname "$0")/icon-preview.swift" "$TMP/Preview.app" "$1"
