#!/usr/bin/env bash
# Wraps a release binary into a macOS .app bundle and signs it ad hoc.
#
#   packaging/macos/bundle.sh <binary> <output.app> [version]
#
# The bundle is an agent app (LSUIElement): no Dock icon, menu bar item only.
# An ad hoc signature (`codesign -s -`) is enough to run locally on Apple silicon.
# Distribution needs a Developer ID signature and notarization (docs/ARCHITECTURE.md).
set -euo pipefail

bin="$1"
app="$2"
version="${3:-0.1.0}"

script_dir="$(cd "$(dirname "$0")" && pwd)"
icon_src="$script_dir/../../assets/icon.icns"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/tg-monitor"
chmod +x "$app/Contents/MacOS/tg-monitor"
if [ -f "$icon_src" ]; then
    cp "$icon_src" "$app/Contents/Resources/AppIcon.icns"
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>TG Monitor</string>
    <key>CFBundleDisplayName</key>
    <string>TG Monitor</string>
    <key>CFBundleIdentifier</key>
    <string>com.tgmonitor.widget</string>
    <key>CFBundleExecutable</key>
    <string>tg-monitor</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundleVersion</key>
    <string>${version}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

codesign --force --sign - --timestamp=none "$app"
codesign --verify --verbose=2 "$app"
