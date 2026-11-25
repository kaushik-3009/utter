# Builds the Windows download and adds it to the GitHub Release for this
# version, without GitHub Actions. The Mac side is scripts/release.sh; both
# land on the same release.
#
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1
#   $env:DRY_RUN = "1"   # build and zip only, upload nothing
#
# The release is created as a draft the first time, so nothing is public
# until you press "Publish" on GitHub. Needs: gh (logged in), the commit pushed.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$version"
$zip = "dist\Utter-windows-x64.zip"
$dry = $env:DRY_RUN -eq "1"

if (-not $dry) {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "Install the GitHub CLI: winget install GitHub.cli" }
    if (git status --porcelain) { throw "There are uncommitted changes. Commit them first." }
    $commit = git rev-parse HEAD
    git fetch -q origin
    if (-not (git branch -r --contains $commit)) { throw "Commit $($commit.Substring(0,7)) isn't on GitHub yet. Push it first." }
}

if (Test-Path dist) { Remove-Item dist -Recurse -Force }
& (Join-Path $PSScriptRoot "build-windows.ps1")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Utter.exe plus the speaker-detection DLLs next to it, if any.
Compress-Archive -Path dist\* -DestinationPath $zip -Force
if ($dry) { Write-Host "Dry run: $zip is ready (not uploaded)."; exit 0 }

gh release view $tag *> $null
if ($LASTEXITCODE -ne 0) {
    Write-Host "Creating draft release $tag..."
    gh release create $tag --draft --target $commit --title "Utter $version" --notes-file scripts/release-notes.md
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
gh release upload $tag $zip --clobber
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "Added to $tag."
