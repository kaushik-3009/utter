# Builds Utter.exe (release) into .\dist on Windows.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# Needs: Rust (MSVC toolchain), Visual Studio Build Tools (C++), CMake and
# LLVM/clang (for on-device Whisper): winget install Kitware.CMake LLVM.LLVM
# To skip on-device Whisper (cloud engines only), set $env:NO_LOCAL = "1".
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$jobs = if ($env:JOBS) { $env:JOBS } else { "2" }
if ($env:NO_LOCAL -eq "1") {
    cargo build --release --no-default-features -j $jobs
} else {
    cargo build --release -j $jobs
}

New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item target\release\utter.exe dist\Utter.exe -Force
Write-Host "Done: dist\Utter.exe"
