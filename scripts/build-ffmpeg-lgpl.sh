#!/usr/bin/env bash
# Builds the redistributable, LGPL-only FFmpeg used by package-macos.sh.
# Both FFmpeg and Cisco OpenH264 are built from pinned upstream source
# archives; no Homebrew library is an input or an output dependency.
#
#   scripts/build-ffmpeg-lgpl.sh --prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64
#   scripts/build-ffmpeg-lgpl.sh --prefix <external-prefix> --jobs 3
#   scripts/build-ffmpeg-lgpl.sh --prefix <external-prefix> --source-dir /path/to/ffmpeg-8.1.4
#
# Options:
#   --prefix DIR             install prefix (required; external disk only)
#   --version X.Y.Z          FFmpeg version (default 8.1.4; another version
#                            also needs --ffmpeg-sha256)
#   --source-dir DIR         use this FFmpeg source tree instead of downloading
#   --openh264-source-dir DIR  use this OpenH264 source tree instead of downloading
#   --ffmpeg-sha256 HEX      expected archive digest for a non-default version
#   --jobs N                 make parallelism (default 3, maximum 8)
#
# Outputs: shared libraries, ffmpeg/ffprobe, headers/pkg-config files, upstream
# license texts, BUILD-INFO.txt and build-logs/ under the prefix. Downloads and
# intermediate sources/build trees live beside the prefix, never in the repo.
# Every binary explicitly targets macOS 13.0 (both the environment and
# compiler/linker flags) and its LC_BUILD_VERSION/minos is asserted after install.
# The install names intentionally contain the prefix at this stage;
# package-macos.sh rewrites them to @rpath in the app bundle.

set -euo pipefail

ffmpeg_version="8.1.4"
ffmpeg_sha256="8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac"
openh264_version="2.7.0"
openh264_sha256="5178775c8b440073e70920e97d195efff721c0e56d0a78cc82c919e95d54924d"
ffmpeg_url=""
openh264_url="https://github.com/cisco/openh264/archive/refs/tags/v${openh264_version}.tar.gz"
prefix=""
source_dir=""
openh264_source_dir=""
jobs=3

usage() {
  sed -n '2,32p' "$0"
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --prefix) prefix="${2:-}"; shift 2 ;;
    --version) ffmpeg_version="${2:-}"; shift 2 ;;
    --source-dir) source_dir="${2:-}"; shift 2 ;;
    --openh264-source-dir) openh264_source_dir="${2:-}"; shift 2 ;;
    --ffmpeg-sha256) ffmpeg_sha256="${2:-}"; shift 2 ;;
    --jobs) jobs="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "build-ffmpeg-lgpl: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ -z "$prefix" ]; then
  echo "build-ffmpeg-lgpl: --prefix is required" >&2
  exit 2
fi
case "$ffmpeg_version" in
  *[!0-9.]* | .* | *. | *..*) echo "build-ffmpeg-lgpl: invalid --version $ffmpeg_version" >&2; exit 2 ;;
esac
case "$jobs" in
  '' | *[!0-9]* | 0) echo "build-ffmpeg-lgpl: --jobs must be a positive integer" >&2; exit 2 ;;
esac
if [ "$jobs" -gt 8 ]; then
  echo "build-ffmpeg-lgpl: --jobs is capped at 8" >&2
  exit 2
fi
case "$ffmpeg_sha256" in
  *[!0-9a-fA-F]*)
    echo "build-ffmpeg-lgpl: --ffmpeg-sha256 must be hexadecimal" >&2; exit 2 ;;
esac
if [ "${#ffmpeg_sha256}" -ne 64 ]; then
  echo "build-ffmpeg-lgpl: --ffmpeg-sha256 must be 64 hexadecimal characters" >&2
  exit 2
fi
if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-ffmpeg-lgpl: this script currently targets macOS" >&2
  exit 1
fi
arch="$(uname -m)"
deployment_target="13.0"
# Keep every produced Mach-O loadable at the app's declared minimum. These are
# environment flags (not make command-line overrides), so OpenH264's platform
# makefile still appends its own required C/C++/link flags.
export MACOSX_DEPLOYMENT_TARGET="$deployment_target"
export CFLAGS="${CFLAGS:+$CFLAGS }-mmacosx-version-min=$deployment_target"
export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-mmacosx-version-min=$deployment_target"
export LDFLAGS="${LDFLAGS:+$LDFLAGS }-mmacosx-version-min=$deployment_target"
case "$arch" in
  arm64 | x86_64) ;;
  *) echo "build-ffmpeg-lgpl: unsupported macOS architecture $arch" >&2; exit 1 ;;
esac
for tool in curl tar make pkg-config clang clang++ shasum otool; do
  command -v "$tool" > /dev/null 2>&1 || { echo "build-ffmpeg-lgpl: missing tool $tool" >&2; exit 1; }
done

mkdir -p "$(dirname "$prefix")"
prefix_parent="$(cd "$(dirname "$prefix")" && pwd -P)"
prefix="$prefix_parent/$(basename "$prefix")"
case "$prefix" in
  /Volumes/DataExt/*) ;;
  *) echo "build-ffmpeg-lgpl: prefix must be on the external disk (/Volumes/DataExt/...)" >&2; exit 1 ;;
esac
if [ -e "$prefix/.editroom-ffmpeg-lgpl-build" ] || [ ! -e "$prefix/lib/libavcodec.dylib" ]; then
  :
else
  echo "build-ffmpeg-lgpl: refusing to overwrite an unrelated FFmpeg prefix: $prefix" >&2
  exit 1
fi

work_root="$prefix_parent/build"
downloads="$work_root/downloads"
sources="$work_root/sources"
builds="$work_root/build-$arch"
logs="$prefix/build-logs"
mkdir -p "$downloads" "$sources" "$builds" "$logs" "$prefix"
touch "$prefix/.editroom-ffmpeg-lgpl-build"
ffmpeg_url="https://ffmpeg.org/releases/ffmpeg-${ffmpeg_version}.tar.xz"

fetch_checked() { # fetch_checked <url> <archive> <sha256>
  local url="$1" archive="$2" expected="$3" actual
  if [ ! -f "$archive" ]; then
    curl -L --fail --show-error --retry 2 -o "$archive" "$url"
  fi
  actual="$(shasum -a 256 "$archive" | awk '{print $1}')"
  if [ "$actual" != "$expected" ]; then
    echo "build-ffmpeg-lgpl: SHA-256 mismatch for $archive" >&2
    echo "  expected $expected" >&2
    echo "  actual   $actual" >&2
    exit 1
  fi
  printf '%s  %s\n' "$actual" "$(basename "$archive")"
}

ffmpeg_archive="$downloads/ffmpeg-${ffmpeg_version}.tar.xz"
ffmpeg_digest="source directory (no source archive)"
if [ -z "$source_dir" ]; then
  ffmpeg_digest="$(fetch_checked "$ffmpeg_url" "$ffmpeg_archive" "$ffmpeg_sha256" | awk '{print $1}')"
fi
openh264_archive="$downloads/openh264-${openh264_version}.tar.gz"
openh264_digest="source directory (no source archive)"
if [ -z "$openh264_source_dir" ]; then
  openh264_digest="$(fetch_checked "$openh264_url" "$openh264_archive" "$openh264_sha256" | awk '{print $1}')"
fi

ffmpeg_src="$sources/ffmpeg-${ffmpeg_version}"
rm -rf "$ffmpeg_src"
mkdir -p "$ffmpeg_src"
if [ -n "$source_dir" ]; then
  source_dir="$(cd "$source_dir" && pwd -P)"
  cp -R "$source_dir/." "$ffmpeg_src/"
  ffmpeg_url="local source directory: $source_dir"
else
  tar -xf "$ffmpeg_archive" -C "$sources"
fi
[ -x "$ffmpeg_src/configure" ] || { echo "build-ffmpeg-lgpl: no configure in $ffmpeg_src" >&2; exit 1; }

openh264_src="$sources/openh264-${openh264_version}"
rm -rf "$openh264_src"
mkdir -p "$openh264_src"
if [ -n "$openh264_source_dir" ]; then
  openh264_source_dir="$(cd "$openh264_source_dir" && pwd -P)"
  cp -R "$openh264_source_dir/." "$openh264_src/"
  openh264_url="local source directory: $openh264_source_dir"
else
  tar -xzf "$openh264_archive" -C "$sources"
fi
[ -f "$openh264_src/Makefile" ] || { echo "build-ffmpeg-lgpl: no Makefile in $openh264_src" >&2; exit 1; }

# OpenH264 is BSD-licensed. Only its shared library is installed; static
# archives are not needed by the LGPL FFmpeg shared build or by the app.
echo "build-ffmpeg-lgpl: building OpenH264 $openh264_version ($arch, jobs=$jobs)"
make -C "$openh264_src" OS=darwin ARCH="$arch" PREFIX="$prefix" -j"$jobs" \
  > "$logs/openh264-make.log" 2>&1
make -C "$openh264_src" OS=darwin ARCH="$arch" PREFIX="$prefix" install-shared \
  > "$logs/openh264-install.log" 2>&1

# Keep pkg-config away from Homebrew and every other host prefix. OpenH264 is
# the sole enabled external library; --disable-autodetect prevents accidental
# detection of GPL/nonfree/compression/network libraries on the build machine.
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR=""

ffmpeg_build="$builds/ffmpeg-${ffmpeg_version}"
rm -rf "$ffmpeg_build"
mkdir -p "$ffmpeg_build"
cd "$ffmpeg_build"
configure_args=(
  "--prefix=$prefix"
  --disable-gpl
  --disable-nonfree
  --disable-version3
  --enable-shared
  --disable-static
  --disable-doc
  --disable-htmlpages
  --disable-manpages
  --disable-podpages
  --disable-txtpages
  --disable-debug
  --disable-ffplay
  --enable-ffmpeg
  --enable-ffprobe
  --disable-autodetect
  --enable-libopenh264
  --enable-videotoolbox
  --enable-audiotoolbox
  --disable-libx264
  --disable-libx265
  --disable-libxvid
  --disable-libvmaf
  --disable-libfdk-aac
  --disable-libopencore-amrnb
  --disable-libopencore-amrwb
  --disable-libvo-amrwbenc
  --disable-libkvazaar
  "--extra-cflags=-I$prefix/include -mmacosx-version-min=$deployment_target"
  "--extra-ldflags=-L$prefix/lib -mmacosx-version-min=$deployment_target"
)
printf '%q\n' "${configure_args[@]}" > "$logs/ffmpeg-configure-args.txt"
echo "build-ffmpeg-lgpl: configuring FFmpeg $ffmpeg_version"
"$ffmpeg_src/configure" "${configure_args[@]}" > "$logs/ffmpeg-configure.log" 2>&1
echo "build-ffmpeg-lgpl: building FFmpeg $ffmpeg_version (jobs=$jobs)"
make -j"$jobs" > "$logs/ffmpeg-make.log" 2>&1
make install > "$logs/ffmpeg-install.log" 2>&1

ffmpeg="$prefix/bin/ffmpeg"
ffprobe="$prefix/bin/ffprobe"
[ -x "$ffmpeg" ] && [ -x "$ffprobe" ] || { echo "build-ffmpeg-lgpl: ffmpeg/ffprobe missing after install" >&2; exit 1; }
"$ffmpeg" -hide_banner -buildconf > "$logs/ffmpeg-buildconf.txt" 2>&1
"$ffmpeg" -hide_banner -version > "$logs/ffmpeg-version.txt" 2>&1
"$ffmpeg" -hide_banner -encoders > "$logs/ffmpeg-encoders.txt" 2>&1
configuration="$(sed -n 's/^ *configuration: //p' "$logs/ffmpeg-version.txt")"
if [ -z "$configuration" ]; then
  echo "build-ffmpeg-lgpl: no configuration line (LGPL guard fails closed)" >&2
  exit 1
fi
case "$configuration" in
  *--enable-gpl* | *--enable-nonfree* | *--enable-version3* | \
  *--enable-libx264* | *--enable-libx265* | *--enable-libxvid* | *--enable-libvmaf* | \
  *--enable-libfdk-aac* | *--enable-libopencore-amrnb* | *--enable-libopencore-amrwb* | \
  *--enable-libvo-amrwbenc* | *--enable-libkvazaar*)
    echo "build-ffmpeg-lgpl: forbidden configure option survived: $configuration" >&2; exit 1 ;;
esac
grep -q ' libopenh264 ' "$logs/ffmpeg-encoders.txt"
grep -q ' h264_videotoolbox ' "$logs/ffmpeg-encoders.txt"

: > "$logs/otool-L.txt"
: > "$logs/deployment-target.txt"
for macho in "$ffmpeg" "$ffprobe" "$prefix"/lib/*.dylib; do
  [ -f "$macho" ] || continue
  printf '\n== %s ==\n' "$macho" >> "$logs/otool-L.txt"
  otool -L "$macho" >> "$logs/otool-L.txt"
  minos="$(otool -l "$macho" | awk '/^ *minos / { print $2; exit } /^ *version / { print $2; exit }')"
  sdk="$(otool -l "$macho" | awk '/^ *sdk / { print $2; exit }')"
  printf '%s minos=%s sdk=%s\n' "$macho" "$minos" "${sdk:-legacy}" >> "$logs/deployment-target.txt"
  if [ "$minos" != "$deployment_target" ]; then
    echo "build-ffmpeg-lgpl: $macho has minos=$minos, expected $deployment_target" >&2
    exit 1
  fi
done
if grep -E '/opt/homebrew|/usr/local|libx264|libx265|libxvid|libvmaf|libfdk-aac|libkvazaar' "$logs/otool-L.txt"; then
  echo "build-ffmpeg-lgpl: forbidden external dependency found (see $logs/otool-L.txt)" >&2
  exit 1
fi

doc="$prefix/share/doc/ffmpeg"
mkdir -p "$doc"
cp "$ffmpeg_src/COPYING.LGPLv2.1" "$ffmpeg_src/COPYING.LGPLv3" "$ffmpeg_src/LICENSE.md" "$doc/"
cp "$openh264_src/LICENSE" "$doc/OpenH264-LICENSE.txt"
ffmpeg_copyright="$("$ffmpeg" -hide_banner -version 2>&1 | sed -n '1p')"
cat > "$doc/FFmpeg-NOTICE.txt" <<NOTICE
$ffmpeg_copyright

This Editroom bundle contains an unmodified upstream FFmpeg $ffmpeg_version
shared-library and command-line build, plus Cisco OpenH264 $openh264_version.
FFmpeg is distributed under GNU LGPL version 2.1 or later as described in the
accompanying LICENSE.md, COPYING.LGPLv2.1 and COPYING.LGPLv3 files. OpenH264's
BSD license and copyright are in OpenH264-LICENSE.txt.

FFmpeg source archive:
  $ffmpeg_url
  SHA-256: $ffmpeg_digest
OpenH264 source archive:
  $openh264_url
  SHA-256: $openh264_digest

The exact FFmpeg configure arguments are reproduced below. --disable-gpl,
--disable-nonfree and --disable-version3 keep this build in the LGPL
configuration; --disable-autodetect prevents build-host libraries from being
picked up. VideoToolbox and AudioToolbox are Apple system frameworks.
OpenH264 is the explicitly enabled, BSD-licensed H.264 software encoder.
All binaries are built with MACOSX_DEPLOYMENT_TARGET=$deployment_target and
-mmacosx-version-min=$deployment_target; their LC_BUILD_VERSION minos is checked
against that value after installation.

NOTICE
printf '  %s\n' "${configure_args[@]}" >> "$doc/FFmpeg-NOTICE.txt"
cat >> "$doc/FFmpeg-NOTICE.txt" <<'NOTICE'

To replace the bundled FFmpeg, build the corresponding source with compatible
configure options and replace the @rpath libraries and command-line tools in
Editroom.app, preserving their install names and signatures. Source archive
URLs above are the corresponding-source availability contact for this package.
No patent license is granted by this notice; codec patent clearance remains a
distribution responsibility.
NOTICE

cat > "$prefix/BUILD-INFO.txt" <<INFO
ffmpeg_version=$ffmpeg_version
ffmpeg_url=$ffmpeg_url
ffmpeg_sha256=$ffmpeg_digest
openh264_version=$openh264_version
openh264_url=$openh264_url
openh264_sha256=$openh264_digest
architecture=$arch
deployment_target=$deployment_target
configure=${configure_args[*]}
INFO

printf 'build-ffmpeg-lgpl: installed %s\n' "$prefix"
printf 'build-ffmpeg-lgpl: %s\n' "$ffmpeg_copyright"
printf 'build-ffmpeg-lgpl: buildconf %s\n' "$logs/ffmpeg-buildconf.txt"
printf 'build-ffmpeg-lgpl: linkage  %s\n' "$logs/otool-L.txt"
printf 'build-ffmpeg-lgpl: minos    %s\n' "$logs/deployment-target.txt"
