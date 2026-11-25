#!/usr/bin/env bash
# Builds the Mac download and adds it to the GitHub Release for this version,
# without GitHub Actions. Run scripts/release-windows.ps1 on a Windows PC for
# the Windows download; both land on the same release.
#
#   ./scripts/release.sh             # build, then upload to release v<Cargo version>
#   DRY_RUN=1 ./scripts/release.sh   # build and pack only, upload nothing
#   SKIP_BUILD=1 ./scripts/release.sh
#
# The release is created as a draft the first time, so nothing is public
# until you press "Publish" on GitHub (or: gh release edit vX.Y.Z --draft=false).
# Needs: gh (logged in), and the commit pushed to GitHub.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)"
TAG="v$VERSION"
ARCH="$(uname -m)"
[[ "$ARCH" == "x86_64" ]] && ARCH="x64"
NAME="Utter-macos-${ARCH}"

if [[ "${DRY_RUN:-0}" != 1 ]]; then
  command -v gh >/dev/null || { echo "Install the GitHub CLI: brew install gh" >&2; exit 1; }
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "There are uncommitted changes. Commit them first, so the release matches a commit." >&2
    exit 1
  fi
  COMMIT="$(git rev-parse HEAD)"
  git fetch -q origin
  if [[ -z "$(git branch -r --contains "$COMMIT" 2>/dev/null)" ]]; then
    echo "Commit ${COMMIT:0:7} isn't on GitHub yet. Push it first (git push)." >&2
    exit 1
  fi
fi

./scripts/package-macos.sh

if [[ "${DRY_RUN:-0}" == 1 ]]; then
  echo "✓ Dry run: dist/$NAME.dmg and dist/$NAME.zip are ready (not uploaded)."
  exit 0
fi

if ! gh release view "$TAG" >/dev/null 2>&1; then
  echo "▸ Creating draft release $TAG…"
  gh release create "$TAG" --draft --target "$COMMIT" --title "Utter $VERSION" \
    --notes-file scripts/release-notes.md
fi
echo "▸ Uploading to $TAG…"
gh release upload "$TAG" "dist/$NAME.dmg" "dist/$NAME.zip" --clobber
echo "✓ Added to $TAG: $(gh release view "$TAG" --json url -q .url)"
