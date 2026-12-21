# packages/editroom-app into a self-contained Windows folder (and optional zip).
#
# STATUS: draft, NOT verified — no Windows machine was available when this was
# written (see docs/PLATFORM.md). It documents the intended steps; treat any
# line below as unrun until it has been executed on Windows.
#
# Prerequisites (x64):
#   - Rust 1.100.0 with the x86_64-pc-windows-msvc target:
#       rustup toolchain install 1.100.0 --component rustfmt clippy
#       rustup target add x86_64-pc-windows-msvc --toolchain 1.100.0
#   - Visual Studio Build Tools 2022 (MSVC linker + Windows SDK).
#   - An LGPL-only FFmpeg shared build (no --enable-gpl / --enable-nonfree):
#     bin/avcodec-*.dll, avformat-*.dll, avutil-*.dll, swscale-*.dll,
#     swresample-*.dll, bin/ffmpeg.exe, bin/ffprobe.exe plus the import
#     libraries and headers. The script checks the CLI's configuration line
#     (fails closed) but does not license-check the DLLs: FFMPEG_DIR must be
#     an LGPL-only build. Point
#     FFMPEG_DIR at the prefix and make pkg-config (or FFMPEG_DIR) visible to
#     ffmpeg-sys-next; e.g. use a vcpkg/msys2 pkg-config with PKG_CONFIG_PATH.
#
# Usage (from the repo root in PowerShell):
#   pwsh -File scripts/package-windows.ps1
#   pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -Jobs 4
#
# Outputs under $env:CARGO_TARGET_DIR\dist (or target\dist):
#   Editroom\Editroom.exe + the FFmpeg DLLs + ffmpeg.exe/ffprobe.exe + LICENSE files
#   + Editroom.ico (crates/editroom-app/assets/app-icon/AppIcon.ico). A native
#   Windows build also embeds the same .ico into Editroom.exe via build.rs
#   (embed-resource); that embedding has NOT been run on a Windows machine.
#   Editroom-<version>-windows-x64.zip

param(
    [string]$FfmpegDir = $env:FFMPEG_DIR,
    [int]$Jobs = 4,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $repo

$targetDir = $env:CARGO_TARGET_DIR
if ([string]::IsNullOrWhiteSpace($targetDir)) {
    $targetDir = Join-Path $repo "target"
}
$env:CARGO_TARGET_DIR = $targetDir
if (-not [string]::IsNullOrWhiteSpace($FfmpegDir)) {
    $env:FFMPEG_DIR = $FfmpegDir
}

# Workspace version from Cargo.toml ([workspace.package] version).
$version = (Select-String -Path (Join-Path $repo "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
if ([string]::IsNullOrWhiteSpace($version)) {
    Write-Error "package-windows: cannot read the workspace version from Cargo.toml"
    exit 1
}

if (-not $SkipBuild) {
    Write-Host "package-windows: building editroom-app release (jobs=$Jobs, target=$targetDir)"
    cargo build --release -p editroom-app --target x86_64-pc-windows-msvc -j $Jobs
    if ($LASTEXITCODE -ne 0) {
        Write-Error "package-windows: cargo build failed (exit $LASTEXITCODE)"
        exit $LASTEXITCODE
    }
}

$exe = Join-Path $targetDir "x86_64-pc-windows-msvc\release\editroom-app.exe"
if (-not (Test-Path $exe)) {
    Write-Error "package-windows: missing release binary at $exe"
    exit 1
}

$dist = Join-Path $targetDir "dist"
$stage = Join-Path $dist "Editroom"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item $exe (Join-Path $stage "Editroom.exe")

# A loose .ico beside the exe does NOT change the Explorer/taskbar icon of
# Editroom.exe (that comes only from the icon resource embedded by build.rs
# in a native Windows build, or from a shortcut / "Change icon"). Ship it as
# the icon file for shortcuts and as a reference copy of the embedded icon.
# Not verified on Windows yet (docs/PLATFORM.md §3.3).
$ico = Join-Path $repo "crates\editroom-app\assets\app-icon\AppIcon.ico"
if (-not (Test-Path $ico)) {
    Write-Error "package-windows: missing app icon at $ico"
    exit 1
}
Copy-Item $ico (Join-Path $stage "Editroom.ico")

# Bundled LGPL FFmpeg runtime DLLs (never GPL libs such as libx264/x265), and
# the ffmpeg/ffprobe command-line tools beside Editroom.exe: locate_ffmpeg()
# looks next to the program first (ffmpeg.exe / ffprobe.exe), then PATH.
if ([string]::IsNullOrWhiteSpace($FfmpegDir)) {
    Write-Warning "package-windows: FFMPEG_DIR is not set; the exe will need FFmpeg DLLs and ffmpeg.exe/ffprobe.exe on PATH"
} else {
    $dlls = @("avcodec-*.dll", "avformat-*.dll", "avutil-*.dll", "swscale-*.dll", "swresample-*.dll")
    foreach ($pattern in $dlls) {
        Get-ChildItem -Path (Join-Path $FfmpegDir "bin") -Filter $pattern -ErrorAction SilentlyContinue |
            ForEach-Object { Copy-Item $_.FullName $stage }
    }
    foreach ($tool in @("ffmpeg.exe", "ffprobe.exe")) {
        $source = Join-Path (Join-Path $FfmpegDir "bin") $tool
        if (Test-Path $source) {
            Copy-Item $source $stage
        } else {
            Write-Warning "package-windows: $tool is missing from $FfmpegDir\bin; media import and export will need it on PATH"
        }
    }
    # A GPL FFmpeg CLI must not ship with the package (ARCHITECTURE.md §8):
    # check the build's own configuration line before bundling the tools.
    # Fail closed: an unreadable line (the exe does not run, or is not
    # ffmpeg) refuses the CLI too. The DLLs copied above from bin\ are NOT
    # license-checked here — point FFMPEG_DIR at an LGPL-only build.
    $ffmpegExe = Join-Path (Join-Path $FfmpegDir "bin") "ffmpeg.exe"
    if (Test-Path $ffmpegExe) {
        $config = @(& $ffmpegExe -hide_banner -version 2>$null |
            Select-String -Pattern '^configuration:') -join "`n"
        if ([string]::IsNullOrWhiteSpace($config) -or $config -match '--enable-gpl|--enable-nonfree') {
            Remove-Item (Join-Path $stage "ffmpeg.exe"), (Join-Path $stage "ffprobe.exe") -ErrorAction SilentlyContinue
            if ([string]::IsNullOrWhiteSpace($config)) {
                Write-Warning "package-windows: cannot read the configuration line of $ffmpegExe (does it run?); ffmpeg.exe/ffprobe.exe were NOT bundled (GPL check fails closed)"
            } else {
                Write-Warning "package-windows: $FfmpegDir is a GPL/nonfree FFmpeg build; ffmpeg.exe/ffprobe.exe were NOT bundled (build an LGPL-only CLI)"
            }
        }
    }
    foreach ($doc in @("LICENSE", "COPYING.LGPLv2.1", "COPYING.LGPLv3")) {
        if (Test-Path (Join-Path $FfmpegDir $doc)) {
            Copy-Item (Join-Path $FfmpegDir $doc) (Join-Path $stage "FFmpeg-$doc")
        }
    }
}
if (Test-Path (Join-Path $repo "LICENSE")) {
    Copy-Item (Join-Path $repo "LICENSE") $stage
}

$zip = Join-Path $dist "Editroom-$version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Write-Host "package-windows: folder $stage"
Write-Host "package-windows: zip    $zip ($((Get-Item $zip).Length) bytes)"
Write-Host "package-windows: sha256 $((Get-FileHash $zip -Algorithm SHA256).Hash)"
exit 0
