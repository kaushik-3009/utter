#!/usr/bin/env bash
# Builds Utter.app and packs it for download:
#   dist/Utter-macos-arm64.dmg   (open it, drag Utter to Applications)
#   dist/Utter-macos-arm64.zip   (same app, zipped)
#
#   ./scripts/package-macos.sh                 # JOBS=1 by default (8 GB Macs)
#   SKIP_BUILD=1 ./scripts/package-macos.sh    # pack the dist/Utter.app already built
#
# Signing and notarizing are done by bundle-macos.sh (see the notes there).
set -euo pipefail
cd "$(dirname "$0")/.."

ARCH="$(uname -m)"
[[ "$ARCH" == "x86_64" ]] && ARCH="x64"
NAME="Utter-macos-${ARCH}"

if [[ "${SKIP_BUILD:-0}" != 1 ]]; then
  JOBS="${JOBS:-1}" ./scripts/bundle-macos.sh
fi
[[ -d dist/Utter.app ]] || { echo "dist/Utter.app is missing: build it first." >&2; exit 1; }

echo "▸ Zipping…"
rm -f "dist/$NAME.zip"
(cd dist && ditto -c -k --keepParent Utter.app "$NAME.zip")

echo "▸ Making the disk image…"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto dist/Utter.app "$STAGE/Utter.app"
ln -s /Applications "$STAGE/Applications"
rm -f "dist/$NAME.dmg"
hdiutil create -quiet -volname "Utter" -srcfolder "$STAGE" -fs HFS+ -format UDZO "dist/$NAME.dmg"

# Sign the image too when there's a real identity (Gatekeeper checks it).
IDENTITY="${UTTER_SIGN_IDENTITY:-}"
if [[ "$IDENTITY" == Developer\ ID\ Application* ]]; then
  codesign --force --sign "$IDENTITY" --timestamp "dist/$NAME.dmg"
  if [[ -n "${NOTARY_PROFILE:-}" ]]; then
    echo "▸ Notarizing the disk image…"
    xcrun notarytool submit "dist/$NAME.dmg" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "dist/$NAME.dmg"
  fi
fi

echo "✓ dist/$NAME.dmg and dist/$NAME.zip"
