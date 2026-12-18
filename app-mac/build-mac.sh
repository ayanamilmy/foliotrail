#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAC_DIR="$ROOT_DIR/app-mac"
APP_BUNDLE="$ROOT_DIR/target/FolioTrail.app"

echo "==> [1/3] Building Rust core + C-ABI static library (ffi-mac)..."
cd "$ROOT_DIR"
cargo build --locked --release -p ffi-mac -p core-ops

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
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources" "$APP_BUNDLE/Contents/Frameworks"
cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/FolioTrailMac"

DYLIB_REF="$(otool -L "$APP_BUNDLE/Contents/MacOS/FolioTrailMac" | awk '/libfoliotrail_ffi\.dylib/{print $1; exit}')"
if [[ -n "$DYLIB_REF" ]]; then
  cp "$ROOT_DIR/target/release/libfoliotrail_ffi.dylib" "$APP_BUNDLE/Contents/Frameworks/libfoliotrail_ffi.dylib"
  install_name_tool -id "@executable_path/../Frameworks/libfoliotrail_ffi.dylib" "$APP_BUNDLE/Contents/Frameworks/libfoliotrail_ffi.dylib"
  install_name_tool -change "$DYLIB_REF" "@executable_path/../Frameworks/libfoliotrail_ffi.dylib" "$APP_BUNDLE/Contents/MacOS/FolioTrailMac"
fi

if [[ -f "$MAC_DIR/generate-icon.swift" ]] && command -v iconutil >/dev/null 2>&1; then
  ICONSET_DIR="$ROOT_DIR/target/AppIcon.iconset"
  rm -rf "$ICONSET_DIR"
  swift "$MAC_DIR/generate-icon.swift" "$ICONSET_DIR"
  iconutil -c icns "$ICONSET_DIR" -o "$APP_BUNDLE/Contents/Resources/AppIcon.icns"
  rm -rf "$ICONSET_DIR"
fi

cat > "$APP_BUNDLE/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleLocalizations</key>
  <array>
    <string>zh_CN</string>
    <string>en</string>
  </array>
  <key>CFBundleExecutable</key>
  <string>FolioTrailMac</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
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
  <string>4</string>
  <key>FolioTrailVersion</key>
  <string>2.0.0-alpha.4</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST

mkdir -p "$APP_BUNDLE/Contents/Helpers"
cp "$ROOT_DIR/target/release/trail" "$APP_BUNDLE/Contents/Helpers/trail"
cp "$ROOT_DIR/benchmarks/USAGE.md" "$APP_BUNDLE/Contents/Resources/USAGE.md"
codesign --force --sign - "$APP_BUNDLE/Contents/Helpers/trail"
codesign --force --deep --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

echo "Done! Launch with: open \"$APP_BUNDLE\""
