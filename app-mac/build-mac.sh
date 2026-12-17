#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAC_DIR="$ROOT_DIR/app-mac"
APP_BUNDLE="$ROOT_DIR/target/FolioTrail.app"

echo "==> [1/3] Building Rust core + C-ABI static library (ffi-mac)..."
cd "$ROOT_DIR"
cargo build --release -p ffi-mac

echo "==> [2/3] Building native Swift + AppKit shell (FolioTrailMac)..."
cd "$MAC_DIR"
swift build -c release

BIN_PATH="$MAC_DIR/.build/release/FolioTrailMac"
if [[ ! -f "$BIN_PATH" ]]; then
  echo "ERROR: Expected Swift binary at $BIN_PATH" >&2
  exit 1
fi

echo "==> [3/3] Packaging macOS bundle at $APP_BUNDLE..."
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"
cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/FolioTrailMac"

cat > "$APP_BUNDLE/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>FolioTrailMac</string>
  <key>CFBundleIdentifier</key>
  <string>dev.foliotrail.mac</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>FolioTrail</string>
  <key>CFBundleDisplayName</key>
  <string>FolioTrail</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>2.0.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST

echo "Done! Launch with: open \"$APP_BUNDLE\""
