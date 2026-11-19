# Builds Utter.exe (release) into .\dist on Windows.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# Needs: Rust (MSVC toolchain), Visual Studio Build Tools (C++), CMake and
# LLVM/clang (for on-device Whisper): winget install Kitware.CMake LLVM.LLVM
# To skip on-device Whisper (cloud engines only), set $env:NO_LOCAL = "1".
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

# The cmake crate overwrites CMake's Release flags when it uses the Visual
# Studio generator, which drops /O2 and leaves whisper.cpp unoptimized (about
# 20x slower). Give it the full Release flags; whisper-rs-sys passes CMAKE_*
# variables through to CMake.
$env:CMAKE_C_FLAGS_RELEASE = "/O2 /Ob2 /DNDEBUG -nologo -MD -Brepro -W0"
$env:CMAKE_CXX_FLAGS_RELEASE = "/utf-8 /O2 /Ob2 /DNDEBUG -nologo -MD -Brepro -W0"
# whisper-rs-sys needs libclang for its bindings.
if (-not $env:LIBCLANG_PATH -and (Test-Path "C:\Program Files\LLVM\bin\libclang.dll")) {
    $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
}

# Graphics-card speed-up for on-device Whisper (about 9x on a GTX 1650 Ti).
# $env:GPU = "vulkan" (default when the Vulkan SDK is installed: any NVIDIA,
# AMD or Intel card), "cuda" (NVIDIA, needs the CUDA Toolkit) or "none".
if (-not $env:VULKAN_SDK) {
    $env:VULKAN_SDK = [Environment]::GetEnvironmentVariable("VULKAN_SDK", "Machine")
}
$gpu = if ($env:GPU) { $env:GPU } elseif ($env:VULKAN_SDK) { "vulkan" } else { "none" }
$features = @()
if ($gpu -eq "vulkan") { $features += "vulkan" }
if ($gpu -eq "cuda") {
    $features += "cuda"
    if (-not $env:CUDA_PATH) { $env:CUDA_PATH = [Environment]::GetEnvironmentVariable("CUDA_PATH", "Machine") }
}
# Telling people on a call apart (sherpa-onnx; downloads its prebuilt DLLs on
# the first build, or set SHERPA_ONNX_ARCHIVE_DIR to a folder that has them).
# Set $env:SPEAKERS = "0" to leave it out.
if ($env:SPEAKERS -ne "0" -and $env:NO_LOCAL -ne "1") { $features += "speakers" }

# The GPU builds nest deep folders; MSBuild fails on paths over 260
# characters, so they build in a short folder at the drive's root.
$target = "target"
if ($env:CARGO_TARGET_DIR) {
    $target = $env:CARGO_TARGET_DIR
} elseif ($features.Count -gt 0) {
    $target = Join-Path (Split-Path -Qualifier (Get-Location)) "utter-build"
}
$env:CARGO_TARGET_DIR = $target

$jobs = if ($env:JOBS) { $env:JOBS } else { "2" }
if ($env:NO_LOCAL -eq "1") {
    cargo build --release --no-default-features -j $jobs
} elseif ($features.Count -gt 0) {
    cargo build --release -j $jobs --features ($features -join ",")
} else {
    cargo build --release -j $jobs
}
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item (Join-Path $target "release\utter.exe") dist\Utter.exe -Force
if ($features -contains "speakers") {
    # Utter loads these from its own folder only (not System32's older
    # onnxruntime.dll); without them speaker detection just stays off.
    Get-ChildItem (Join-Path $target "release\*.dll") | Copy-Item -Destination dist -Force
}
Write-Host "Done: dist\Utter.exe (GPU: $gpu)"
