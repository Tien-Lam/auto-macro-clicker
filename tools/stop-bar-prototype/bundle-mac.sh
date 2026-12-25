#!/bin/sh
# Wraps the built prototype in its own app, signed only for this Mac.
set -eu
cd "$(dirname "$0")"
app="target/Stop Bar Prototype.app"
if [ -e "$app" ]; then
  echo "$app already exists; replacing it would drop its permissions" >&2
  exit 1
fi
mkdir -p "$app/Contents/MacOS"
cp target/release/amc-stop-bar-prototype "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>amc-stop-bar-prototype</string>
  <key>CFBundleIdentifier</key><string>com.automacroclicker.stopbarprototype</string>
  <key>CFBundleName</key><string>Stop Bar Prototype</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
