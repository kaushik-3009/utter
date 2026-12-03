# Releasing Utter

One repository, one version, one GitHub Release with a download for each platform:

| File | Made on | By |
| --- | --- | --- |
| `Utter-macos-arm64.dmg` and `.zip` | a Mac | `scripts/package-macos.sh` |
| `Utter-windows-x64.zip` (Utter.exe plus the speaker DLLs) | Windows | `scripts/build-windows.ps1` |

The version comes from `Cargo.toml`, and the release is tagged `v<version>`. Releases start as **drafts**: nothing is public until you press Publish.

## 1. Get ready

1. Merge the work into `main` and push it.
2. Bump `version` in `Cargo.toml` (and run `cargo check` so `Cargo.lock` follows). Commit and push.
3. Write "What's new" in `scripts/release-notes.md`, or edit the draft on GitHub later.

## 2a. Build by hand (no GitHub Actions minutes)

On the Mac (needs `gh auth login` once):

```bash
./scripts/release.sh
```

On the Windows PC, from the same commit:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1
```

The first one to run creates the draft release, and the second adds its file to it. `DRY_RUN=1` builds and packs without uploading.

## 2b. Or let GitHub Actions build both

```bash
git tag v0.2.0 && git push origin v0.2.0
```

`.github/workflows/ci.yml` tests both platforms, then builds and attaches the files to a draft release. In a private repository, macOS minutes count 10×, so a release uses roughly 150–300 of the free minutes. If GitHub billing blocks Actions, use 2a.

## 3. Publish

Check the draft on GitHub (files, notes), then press **Publish release**, or run `gh release edit v0.2.0 --draft=false`.

While the repository is private, only people with access can download from GitHub.

## 4. Update the website

The landing page (`site/`) serves the downloads itself, so they work while the repository is private. Copy the new files in and redeploy:

```bash
cp dist/Utter-macos-arm64.dmg site/downloads/
cd site && npx -y vercel@latest deploy --prod --yes
```

Put the Windows zip in `site/downloads/` too, and update the version and size lines in `FILES` in `site/index.html`. `site/downloads/` is git-ignored.

## Signing (so other Macs open it without warnings)

Today the Mac app is signed with the self-signed "Utter Local Signing" identity on this Mac, or ad-hoc in CI. Other Macs have to choose Open Anyway in System Settings → Privacy & Security the first time (the release notes and the site say so). To remove that step:

1. Join the Apple Developer Program ($99/year) and create a **Developer ID Application** certificate in Xcode → Settings → Accounts.
2. Store notarization credentials once:
   ```bash
   xcrun notarytool store-credentials utter-notary --apple-id you@example.com --team-id TEAMID
   ```
3. Release with:
   ```bash
   UTTER_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" NOTARY_PROFILE=utter-notary ./scripts/release.sh
   ```
   `bundle-macos.sh` then signs with the hardened runtime and `scripts/Utter.entitlements` (microphone, Apple Events), notarizes and staples the app, and `package-macos.sh` does the same for the DMG.

Windows shows a SmartScreen warning for unsigned apps until a code-signing certificate is used (for example Azure Trusted Signing). The release notes explain how to get past it.
