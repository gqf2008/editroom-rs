# Packages editroom-app into a self-contained Windows folder and zip.
#
# STATUS: draft, NOT verified — no Windows machine or PowerShell runtime was
# available when this was written/reviewed (see docs/PLATFORM.md §3.3 and
# docs/WINDOWS-VALIDATION.md). No line below has been executed on Windows.
#
# Native Windows x64 prerequisites:
#   - Windows x64 and pwsh (PowerShell 7; Get-FileHash/Compress-Archive).
#   - Visual Studio Build Tools 2022 (MSVC linker, resource compiler, SDK).
#   - Rust 1.100.0 with the x86_64-pc-windows-msvc target:
#       rustup toolchain install 1.100.0 --component rustfmt clippy
#       rustup target add x86_64-pc-windows-msvc --toolchain 1.100.0
#   - LLVM/libclang for ffmpeg-sys-next's bindgen (LIBCLANG_PATH if needed).
#   - An LGPL-only FFmpeg 8.x MSVC shared build and matching CLI, configured
#     with --disable-gpl --disable-nonfree --enable-libopenh264. Its prefix
#     must contain bin\avcodec-*.dll, avformat-*.dll, avutil-*.dll,
#     swscale-*.dll, swresample-*.dll, avfilter-*.dll, avdevice-*.dll,
#     ffmpeg.exe and ffprobe.exe, plus headers/import libraries for the build.
#     All DLLs in bin are bundled so OpenH264 and other CLI dependencies are
#     not silently omitted. Their third-party license obligations still need
#     review; the required FFmpeg license texts are LICENSE or LICENSE.md,
#     COPYING.LGPLv2.1 and COPYING.LGPLv3 in the prefix root, licenses,
#     share\licenses\ffmpeg or share\doc\ffmpeg. Missing files fail closed.
#     Point FFMPEG_DIR at the prefix and make pkg-config (or FFMPEG_DIR)
#     visible to ffmpeg-sys-next; e.g. set PKG_CONFIG_PATH for the chosen
#     MSVC-aware pkg-config installation.
#
# Usage (from the repo root in PowerShell):
#   pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -Jobs 4
#   pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -SkipBuild
#
# Outputs under $env:CARGO_TARGET_DIR\dist (or target\dist):
#   Editroom\Editroom.exe + every DLL from FFmpeg's bin + ffmpeg.exe/ffprobe.exe
#   + LICENSE + AppIcon-LICENSE.txt + FFmpeg license texts
#   + generated FFmpeg-NOTICE.txt + Editroom.ico
#   + MANIFEST-SHA256.csv (bytes and SHA256 for every payload file)
#   Editroom-<version>-windows-x64.zip
#   Editroom-<version>-windows-x64.zip.sha256
#
# Icon: Explorer/taskbar/Alt-Tab use the resource embedded into Editroom.exe
# by crates/editroom-app/build.rs via embed-resource during a NATIVE Windows
# build. The loose Editroom.ico is only for shortcuts/reference and cannot
# substitute for that resource. Cross-compiling from macOS/Linux neither runs
# the Windows resource compiler nor embeds the icon. This is unverified on
# Windows; docs/WINDOWS-VALIDATION.md lists the required visual checks.

param(
    [string]$FfmpegDir = $env:FFMPEG_DIR,
    [int]$Jobs = 4,
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Fail([string]$Message) {
    throw "package-windows: $Message"
}

function Find-FirstFile {
    param(
        [string[]]$Directories,
        [string[]]$Names
    )
    foreach ($directory in $Directories) {
        foreach ($name in $Names) {
            $candidate = Join-Path $directory $name
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                return $candidate
            }
        }
    }
    return $null
}

function Get-CliVersionInfo {
    param([string]$Path)
    try {
        $output = @(& $Path -hide_banner -version 2>$null)
        $status = $LASTEXITCODE
    } catch {
        Fail "cannot execute $Path for the LGPL/configuration check: $($_.Exception.Message)"
    }
    if ($status -ne 0) {
        Fail "$Path -version exited $status; refusing to bundle an unverified CLI"
    }
    $configuration = @($output | ForEach-Object { "$_" } |
        Where-Object { $_ -match '^\s*configuration:' }) -join "`n"
    if ([string]::IsNullOrWhiteSpace($configuration)) {
        Fail "cannot read the configuration line of $Path; GPL check fails closed"
    }
    if ($configuration -match '--enable-gpl|--enable-nonfree') {
        Fail "$Path is a GPL/nonfree FFmpeg build; refusing to bundle it"
    }
    return [PSCustomObject]@{
        Configuration = $configuration
        Output        = $output
    }
}

if ([System.Environment]::OSVersion.Platform -ne [System.PlatformID]::Win32NT) {
    Fail "run on native Windows x64; cross-compilation does not embed the exe icon and cannot validate Windows CLI dependencies"
}
if ($Jobs -lt 1) {
    Fail "Jobs must be at least 1"
}
if ([string]::IsNullOrWhiteSpace($FfmpegDir)) {
    Fail "FfmpegDir/FFMPEG_DIR is required; a package without the FFmpeg runtime and CLI is not self-contained"
}

$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $repo
$ffmpegRoot = (Resolve-Path -LiteralPath $FfmpegDir).Path
$ffmpegBin = Join-Path $ffmpegRoot "bin"
if (-not (Test-Path -LiteralPath $ffmpegBin -PathType Container)) {
    Fail "missing FFmpeg bin directory at $ffmpegBin"
}
$env:FFMPEG_DIR = $ffmpegRoot

# Preflight every required payload before spending time on cargo. The full
# ffmpeg CLI normally needs avfilter/avdevice in addition to the five libraries
# used by ffmpeg-next, so all seven families are mandatory for this package.
$requiredDllPatterns = @(
    "avcodec-*.dll",
    "avformat-*.dll",
    "avutil-*.dll",
    "swscale-*.dll",
    "swresample-*.dll",
    "avfilter-*.dll",
    "avdevice-*.dll"
)
$sourceDlls = @(Get-ChildItem -LiteralPath $ffmpegBin -Filter "*.dll" -File)
foreach ($pattern in $requiredDllPatterns) {
    $familyDlls = @($sourceDlls | Where-Object { $_.Name -like $pattern })
    if ($familyDlls.Count -eq 0) {
        Fail "missing required FFmpeg runtime $pattern in $ffmpegBin"
    }
}
$ffmpegSource = Join-Path $ffmpegBin "ffmpeg.exe"
$ffprobeSource = Join-Path $ffmpegBin "ffprobe.exe"
foreach ($tool in @($ffmpegSource, $ffprobeSource)) {
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) {
        Fail "missing required FFmpeg CLI $tool"
    }
}

# Reject known GPL/nonfree DLL names before any copy. The x264/x265 expressions
# are anchored to the complete library name, so BSD-licensed libopenh264 is not
# matched. This filename check supplements, never replaces, the CLI configure
# check and the requirement to use one LGPL-only FFmpeg prefix.
$forbiddenDlls = @($sourceDlls | Where-Object {
    $_.Name -match '^(?:lib)?x26[45](?:$|[-_.0-9])' -or
    $_.Name -match '^(?:lib)?(?:vmaf|postproc|fdk-aac|xvidcore|vidstab)(?:$|[-_.0-9])'
})
if ($forbiddenDlls.Count -gt 0) {
    $names = @($forbiddenDlls | ForEach-Object { $_.Name }) -join ", "
    Fail "known GPL/nonfree DLL name(s) in ${ffmpegBin}: $names"
}

$ffmpegInfo = Get-CliVersionInfo $ffmpegSource
$ffprobeInfo = Get-CliVersionInfo $ffprobeSource
if ($ffmpegInfo.Configuration -notmatch '(?:^|\s)--enable-libopenh264(?:\s|$)') {
    Fail "ffmpeg configuration lacks --enable-libopenh264; Windows H.264 re-encoding requires libopenh264 because VideoToolbox is unavailable"
}

$licenseDirectories = @(
    $ffmpegRoot,
    (Join-Path $ffmpegRoot "licenses"),
    (Join-Path $ffmpegRoot "share\licenses\ffmpeg"),
    (Join-Path $ffmpegRoot "share\doc\ffmpeg")
) | Select-Object -Unique
$licenseSource = Find-FirstFile $licenseDirectories @("LICENSE", "LICENSE.md", "LICENSE.txt")
$lgpl21Source = Find-FirstFile $licenseDirectories @("COPYING.LGPLv2.1")
$lgpl3Source = Find-FirstFile $licenseDirectories @("COPYING.LGPLv3")
if ($null -eq $licenseSource -or $null -eq $lgpl21Source -or $null -eq $lgpl3Source) {
    Fail "FFmpeg LICENSE/LICENSE.md, COPYING.LGPLv2.1 and COPYING.LGPLv3 are all required under one of: $($licenseDirectories -join ', ')"
}
$licenseFiles = @(
    [PSCustomObject]@{ Source = $licenseSource; Destination = "FFmpeg-LICENSE.txt" },
    [PSCustomObject]@{ Source = $lgpl21Source; Destination = "FFmpeg-COPYING.LGPLv2.1" },
    [PSCustomObject]@{ Source = $lgpl3Source; Destination = "FFmpeg-COPYING.LGPLv3" }
)

# Fail fast on repository-owned payload too, before cargo. The root MIT text
# covers editroom-rs; the separate upstream Editroom MIT notice covers the
# bundled AppIcon asset and must remain beside the loose/embedded icon.
$ico = Join-Path $repo "crates\editroom-app\assets\app-icon\AppIcon.ico"
$repoLicense = Join-Path $repo "LICENSE"
$appIconLicense = Join-Path $repo "crates\editroom-app\assets\app-icon\LICENSE-Editroom.txt"
foreach ($requiredSource in @($ico, $repoLicense, $appIconLicense)) {
    if (-not (Test-Path -LiteralPath $requiredSource -PathType Leaf)) {
        Fail "missing repository-owned package input at $requiredSource"
    }
}

# Workspace version from Cargo.toml ([workspace.package] version).
$versionMatch = Select-String -Path (Join-Path $repo "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1
if ($null -eq $versionMatch) {
    Fail "cannot read the workspace version from Cargo.toml"
}
$version = $versionMatch.Matches[0].Groups[1].Value

$targetDir = $env:CARGO_TARGET_DIR
if ([string]::IsNullOrWhiteSpace($targetDir)) {
    $targetDir = Join-Path $repo "target"
}
$env:CARGO_TARGET_DIR = $targetDir

if (-not $SkipBuild) {
    Write-Host "package-windows: building editroom-app release (jobs=$Jobs, target=$targetDir)"
    cargo build --release -p editroom-app --target x86_64-pc-windows-msvc -j $Jobs
    $status = $LASTEXITCODE
    if ($status -ne 0) {
        Fail "cargo build failed (exit $status)"
    }
}

$exe = Join-Path $targetDir "x86_64-pc-windows-msvc\release\editroom-app.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    Fail "missing release binary at $exe"
}

$dist = Join-Path $targetDir "dist"
$stage = Join-Path $dist "Editroom"
if (Test-Path -LiteralPath $stage) {
    Remove-Item -LiteralPath $stage -Recurse -Force
}
New-Item -ItemType Directory -Path $stage -Force | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage "Editroom.exe")
Copy-Item -LiteralPath $ico -Destination (Join-Path $stage "Editroom.ico")
Copy-Item -LiteralPath $repoLicense -Destination (Join-Path $stage "LICENSE")
Copy-Item -LiteralPath $appIconLicense -Destination (Join-Path $stage "AppIcon-LICENSE.txt")
foreach ($dll in $sourceDlls) {
    Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $stage $dll.Name)
}
Copy-Item -LiteralPath $ffmpegSource -Destination (Join-Path $stage "ffmpeg.exe")
Copy-Item -LiteralPath $ffprobeSource -Destination (Join-Path $stage "ffprobe.exe")
foreach ($license in $licenseFiles) {
    Copy-Item -LiteralPath $license.Source -Destination (Join-Path $stage $license.Destination)
}

# Generated from the actual CLI output; no copyright holder or build flags are
# invented here. The configuration line identifies the exact build to match
# when obtaining/relinking the corresponding FFmpeg source.
$notice = @(
    "FFmpeg runtime notice",
    "====================",
    "",
    "This package contains FFmpeg shared libraries and command-line tools.",
    "FFmpeg is distributed under the GNU Lesser General Public License,",
    "version 2.1 or later. See FFmpeg-LICENSE.txt, FFmpeg-COPYING.LGPLv2.1",
    "and FFmpeg-COPYING.LGPLv3 in this folder.",
    "",
    "Official source download: https://ffmpeg.org/download.html",
    "Official source repository: https://git.ffmpeg.org/ffmpeg.git",
    "Use the version and configuration below to obtain the corresponding",
    "source and to build replacement shared libraries/CLI tools.",
    "",
    "Version output reported by the bundled ffmpeg.exe:",
    $($ffmpegInfo.Output | ForEach-Object { "$_" }),
    "",
    "Configuration reported by the bundled ffprobe.exe:",
    $ffprobeInfo.Configuration,
    "",
    "Packaging rejected --enable-gpl/--enable-nonfree configurations and",
    "known GPL/nonfree DLL filenames. Other bundled third-party DLLs may",
    "have their own license and source obligations; review them before release."
)
Set-Content -LiteralPath (Join-Path $stage "FFmpeg-NOTICE.txt") -Value $notice -Encoding UTF8

# Post-copy assertions make a missing staged payload a hard failure, not a
# warning that still produces a zip. All bin DLLs were copied above, including
# avfilter/avdevice and non-GPL third-party runtime dependencies such as
# OpenH264 when the FFmpeg build uses them.
foreach ($pattern in $requiredDllPatterns) {
    if (@(Get-ChildItem -LiteralPath $stage -Filter $pattern -File).Count -eq 0) {
        Fail "staged package is missing $pattern"
    }
}
$requiredStagedFiles = @(
    "Editroom.exe",
    "Editroom.ico",
    "ffmpeg.exe",
    "ffprobe.exe",
    "LICENSE",
    "AppIcon-LICENSE.txt",
    "FFmpeg-LICENSE.txt",
    "FFmpeg-COPYING.LGPLv2.1",
    "FFmpeg-COPYING.LGPLv3",
    "FFmpeg-NOTICE.txt"
)
foreach ($requiredFile in $requiredStagedFiles) {
    if (-not (Test-Path -LiteralPath (Join-Path $stage $requiredFile) -PathType Leaf)) {
        Fail "staged package is missing $requiredFile"
    }
}

$manifest = Join-Path $stage "MANIFEST-SHA256.csv"
$manifestRows = @(Get-ChildItem -LiteralPath $stage -File | Sort-Object Name | ForEach-Object {
    $hash = Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256
    [PSCustomObject]@{
        File   = $_.Name
        Bytes  = $_.Length
        SHA256 = $hash.Hash
    }
})
$manifestRows | Export-Csv -LiteralPath $manifest -NoTypeInformation -Encoding UTF8
foreach ($row in $manifestRows) {
    Write-Host "package-windows: payload $($row.File) $($row.Bytes) bytes sha256=$($row.SHA256)"
}

$zip = Join-Path $dist "Editroom-$version-windows-x64.zip"
if (Test-Path -LiteralPath $zip) {
    Remove-Item -LiteralPath $zip -Force
}
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
$zipHash = Get-FileHash -LiteralPath $zip -Algorithm SHA256
$zipHashPath = "$zip.sha256"
Set-Content -LiteralPath $zipHashPath -Value "$($zipHash.Hash)  $([System.IO.Path]::GetFileName($zip))" -Encoding ASCII
Write-Host "package-windows: folder   $stage"
Write-Host "package-windows: manifest $manifest"
Write-Host "package-windows: zip      $zip ($((Get-Item -LiteralPath $zip).Length) bytes)"
Write-Host "package-windows: sha256   $($zipHash.Hash)"
Write-Host "package-windows: hashfile $zipHashPath"
exit 0
