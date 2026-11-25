#!/usr/bin/env bash
# Builds Utter.app (release, Metal-accelerated Whisper) into ./dist.
#
#   ./scripts/bundle-macos.sh            # build for this Mac's CPU
#   JOBS=2 ./scripts/bundle-macos.sh     # limit parallel compile jobs (less RAM)
#
# Needs: Xcode command line tools, cmake (brew install cmake).
#
# Signing (macOS ties Microphone/Accessibility permissions to it):
#   - "Utter Local Signing" in your keychain, if present: a self-signed
#     identity, fine on your own Mac, and permissions survive rebuilds.
#   - UTTER_SIGN_IDENTITY="Developer ID Application: …": for sharing. Adds the
#     hardened runtime; set NOTARY_PROFILE too (a `xcrun notarytool
#     store-credentials` profile) to notarize, so other Macs open it cleanly.
#   - Otherwise ad-hoc: runs here, other Macs need right-click → Open.
#   INSTALL=1 also copies the app to /Applications.
set -euo pipefail
cd "$(dirname "$0")/.."

JOBS="${JOBS:-2}"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)"
APP="dist/Utter.app"

echo "▸ Building Utter $VERSION (release, metal, -j $JOBS)…"
cargo build --release --features metal -j "$JOBS"

echo "▸ Assembling ${APP}…"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/utter "$APP/Contents/MacOS/Utter"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>             <string>Utter</string>
    <key>CFBundleDisplayName</key>      <string>Utter</string>
    <key>CFBundleIdentifier</key>       <string>app.utter</string>
    <key>CFBundleExecutable</key>       <string>Utter</string>
    <key>CFBundlePackageType</key>      <string>APPL</string>
    <key>CFBundleVersion</key>          <string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>LSMinimumSystemVersion</key>   <string>12.0</string>
    <key>NSHighResolutionCapable</key>  <true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>NSMicrophoneUsageDescription</key>
    <string>Utter listens while you hold your shortcut or record a meeting, and turns your speech into text.</string>
    <key>NSAudioCaptureUsageDescription</key>
    <string>Utter records your computer's audio during meetings so the other people on a call are in the transcript.</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>Utter shows a notification when your meeting notes are ready.</string>
</dict>
</plist>
PLIST

# Build the .icns from the 1024 px master icon if there isn't one already.
if [[ ! -f assets/Utter.icns && -f docs/icon-1024.png ]]; then
  echo "▸ Making the app icon…"
  ICONSET="$(mktemp -d)/Utter.iconset"
  mkdir -p "$ICONSET" assets
  for s in 16 32 128 256 512; do
    sips -z $s $s docs/icon-1024.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) docs/icon-1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o assets/Utter.icns
fi

if [[ -f assets/Utter.icns ]]; then
  cp assets/Utter.icns "$APP/Contents/Resources/Utter.icns"
  /usr/libexec/PlistBuddy -c "Add :CFBundleIconFile string Utter" "$APP/Contents/Info.plist"
fi

# macOS ties permissions (Accessibility, Microphone) to the signature. An
# ad-hoc signature changes with every build, so they'd have to be granted
# again each time. A signing identity keeps them (see the notes at the top).
IDENTITY="${UTTER_SIGN_IDENTITY:-Utter Local Signing}"
if [[ "$IDENTITY" == Developer\ ID\ Application* ]]; then
  echo "▸ Signing as \"$IDENTITY\" (hardened runtime)…"
  codesign --force --deep --options runtime --timestamp \
    --entitlements scripts/Utter.entitlements --sign "$IDENTITY" "$APP"
  if [[ -n "${NOTARY_PROFILE:-}" ]]; then
    echo "▸ Notarizing (a few minutes)…"
    NOTARY_ZIP="$(mktemp -d)/Utter.zip"
    ditto -c -k --keepParent "$APP" "$NOTARY_ZIP"
    xcrun notarytool submit "$NOTARY_ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$APP"
  fi
elif security find-identity -p codesigning 2>/dev/null | grep -q "\"$IDENTITY\""; then
  echo "▸ Signing as \"$IDENTITY\"…"
  codesign --force --deep --sign "$IDENTITY" "$APP"
else
  echo "▸ Signing (ad-hoc: permissions must be granted again after each build)…"
  codesign --force --deep --sign - "$APP"
fi

# INSTALL=1 copies it to /Applications too.
if [[ "${INSTALL:-0}" == 1 ]]; then
  echo "▸ Installing to /Applications…"
  rm -rf /Applications/Utter.app
  ditto "$APP" /Applications/Utter.app
  APP=/Applications/Utter.app
fi

echo "✓ Done: $APP"
echo "  Open it with:  open $APP"
echo "  First run: allow Microphone, then add Utter under"
echo "  System Settings → Privacy & Security → Accessibility (for pasting)."
