#!/usr/bin/env bash
# Packages a Linux release build of editroom-app into an AppDir and a tar.gz,
# and — when `appimagetool` is available — an AppImage.
#
#   scripts/package-linux.sh
#   CARGO_JOBS=4 CARGO_TARGET_DIR=$HOME/editroom-linux/target scripts/package-linux.sh
#   APPIMAGETOOL=/path/to/appimagetool scripts/package-linux.sh
#
# Parameters (environment):
#   CARGO_JOBS     cargo parallelism (default 4)
#   CARGO_TARGET_DIR  build/output root (default: $repo/target on Linux; on
#                  macOS the external-disk target from scripts/lib/target-dir.sh)
#   APPIMAGETOOL   path to appimagetool (default: `appimagetool` on PATH).
#                  Verified pinned aarch64 tool (AppImageKit `continuous` release
#                  asset, 2023-03-08; the script never downloads it — see
#                  docs/PLATFORM.md §3.2):
#                    https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-aarch64.AppImage
#                  6,115,712 bytes; sha256
#                  a48972e5ae91c944c5a7c80214e7e0a42dd6aa3ae979d8756203512a74ff574d
#                  (SHA-1 17d08c58364207033e1874ea9c0023041d720162 from the release
#                  .zsync; reports "appimagetool, continuous build (commit
#                  5735cc5), build <local dev build> built on 2023-03-08
#                  22:51:59 UTC"). The last fixed tag (release 12, 2019) links
#                  the unversioned libz.so in its runtime, so its AppImages do
#                  not start on a stock Ubuntu without zlib1g-dev; `continuous`
#                  links libz.so.1 instead (see REPORT.md).
#   APPIMAGETOOL_SHA256  REQUIRED whenever APPIMAGETOOL is set or an
#                  `appimagetool` is found on PATH: expected 64-hex SHA-256 of
#                  the APPIMAGETOOL file. The tool is never run unverified; a
#                  missing/malformed/mismatching value fails closed.
#   REQUIRE_APPIMAGE=1  fail if appimagetool is absent (default: produce the
#                  AppDir + tar.gz and print how to make the AppImage)
#   FFMPEG_CLI_PREFIX  FFmpeg prefix whose bin/ffmpeg + bin/ffprobe are bundled
#                  into the package (default: the prefix the linked FFmpeg
#                  libraries came from, e.g. /opt/ffmpeg when libavcodec
#                  resolves to /opt/ffmpeg/lib). Only an LGPL build is
#                  bundled: a GPL/nonfree one is refused. The CLI is what
#                  locate_ffmpeg() finds first (next to the executable); for
#                  H.264 export on Linux it must carry libopenh264 (the
#                  planner refuses libx264/libx265; see editroom-export
#                  plan.rs), so build the prefix with --enable-libopenh264.
#   FFMPEG_LICENSE_DIR  directory containing FFmpeg's LICENSE/LICENSE.md and
#                  COPYING.LGPLv2.1 (default: the LGPL CLI prefix's
#                  share/licenses/ffmpeg, share/doc/ffmpeg, licenses or root)
#   OPENH264_LICENSE_FILE  Ubuntu copyright/license file for libopenh264
#                  (default: /usr/share/doc/libopenh264-7/copyright)
#   STRIP          strip executable used on the packaged app copy (default:
#                  `strip`; the release target keeps its debuginfo)
#   PATCHELF       patchelf executable (default: `patchelf`; required to rewrite
#                  packaged CLI/library RUNPATHs to $ORIGIN)
#   SKIP_VERIFY=1  skip the AppDir verification step (step 6)
#
# Outputs under $CARGO_TARGET_DIR/dist:
#   Editroom-<version>-<arch>.AppDir/          AppRun, editroom-app.desktop,
#                                              editroom-app.png, usr/bin, usr/lib,
#                                              usr/share/icons/hicolor/256x256/apps/,
#                                              usr/share/licenses/editroom/
#   Editroom-<version>-linux-<arch>.tar.gz     the AppDir archived
#   Editroom-<version>-<arch>.AppImage         when appimagetool runs (after AppDir
#                                              verification; validated ELF + size/sha256
#                                              + --appimage-extract-and-run export)
#   ldd-<arch>.txt                         source ldd for app/CLI/bundled libs
#   ldd-bundled-<arch>.txt                  packaged resolution records
#   bundled-libraries-<arch>.txt            bundled soname -> source manifest
#
# Notes:
# - A Linux build needs the FFmpeg development packages (libavcodec-dev,
#   libavformat-dev, libavutil-dev, libswscale-dev, libswresample-dev) and the
#   GPUI window libraries (libxkbcommon-dev, libwayland-dev, libxkbcommon-x11-dev,
#   plus the X11 dev packages). See docs/PLATFORM.md.
# - Shared libraries are selected by soname, not by source directory: only
#   the loader, libc/libm/libpthread/libdl/librt, libgcc_s/libstdc++ and the
#   other small base-system libraries listed in trusted_system_library below
#   stay external. Everything else found by ldd (including a system-prefix
#   libopenh264.so.7) is copied into usr/lib; newly copied libraries are
#   scanned recursively. AppRun adds usr/lib to LD_LIBRARY_PATH. For
#   redistribution FFmpeg must be an LGPL build (ARCHITECTURE.md §8);
#   GPL/nonfree codec libraries (x264/x265/xvid/vmaf/postproc/fdk-aac/xavs/
#   vidstab/...) are rejected by soname. Both the bundled CLI configuration
#   and the app-linked FFmpeg prefix/libavcodec configuration must be LGPL-2.1:
#   missing, GPL/nonfree/version3 or forbidden-codec configurations fail the package.
# - License payload under usr/share/licenses/editroom/: Editroom MIT LICENSE and
#   AppIcon license, FFmpeg COPYING.LGPLv2.1/LICENSE/source offer, OpenH264
#   copyright/source offer, a generated THIRD-PARTY-NOTICES inventory, and
#   third-party/<pkg>/copyright full texts for every bundled library (host
#   package resolved with `dpkg -S` + `dpkg-query -W`; FFmpeg libraries come
#   from the pinned LGPL source build and point at the FFmpeg texts) with a
#   third-party/INDEX.txt mapping soname -> package/version/file. Missing/empty
#   files, an unmapped bundled-library license or a bundled library without a
#   readable copyright file fail closed before tar. This is a packaging
#   inventory, not a substitute for legal review of upstream copyright notices.
# - The packaged editroom-app copy is stripped with `strip --strip-debug`
#   (the release build in the target keeps debuginfo). patchelf rewrites the
#   packaged CLI RUNPATH to $ORIGIN/../lib and every bundled library's RUNPATH
#   to $ORIGIN so usr/bin/ffmpeg and usr/bin/ffprobe (including transitive
#   dependencies such as libxcb -> libXau/libXdmcp) work without AppRun.
# - Runtime baseline: built on Ubuntu 24.04 (glibc 2.39). glibc/loader,
#   libstdc++/libgcc_s/libmvec and other base-system libraries stay external;
#   x86_64 packaging and older-glibc distributions need separate validation.
# - Verification (step 6, skipped with SKIP_VERIFY=1):
#     1. no unresolved shared library in the bundled binary or CLIs, and
#        every non-base-system library resolves inside the AppDir (`ldd`
#        with the AppDir's usr/lib);
#     2. headless export through AppRun (`--new --import <clip> --append
#        --export <mp4>`) producing a video stream, with the fixture encoded by
#        the bundled ffmpeg (libopenh264) and probed by the bundled ffprobe;
#     3. when `xvfb-run` + x11-utils (xwininfo) + imagemagick (import) are
#        present: the packaged window opens under Xvfb and the X root grab is
#        non-blank (scripts/lib/x11-capture.sh — gpui 0.3.0 cannot read a frame
#        back on Linux).
#   Release tar.gz/AppImage are only written after this AppDir verification
#   passes (SKIP_VERIFY=1 skips verification explicitly).
# - The icon is the bundled Editroom AppIcon (MIT;
#   crates/editroom-app/assets/app-icon/): the 256 px PNG is installed as
#   the AppDir root editroom-app.png and as
#   usr/share/icons/hicolor/256x256/apps/editroom-app.png for the .desktop
#   entry's Icon=editroom-app.

set -uo pipefail
umask 022

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
jobs="${CARGO_JOBS:-4}"

if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  if [ "$(uname -s)" = "Darwin" ]; then
    . "$repo/scripts/lib/target-dir.sh"
  fi
fi
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  export CARGO_TARGET_DIR="$repo/target"
fi

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
if [ -z "$version" ]; then
  echo "package-linux: cannot read the workspace version from Cargo.toml" >&2
  exit 1
fi
arch="$(uname -m)"

echo "package-linux: building editroom-app release (jobs=$jobs, target=$CARGO_TARGET_DIR)"
cargo build --release -p editroom-app -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-linux: cargo build failed (exit $status)"
  exit "$status"
fi

# Make CARGO_TARGET_DIR absolute so AppDir/AppRun paths stay valid after cd in step 6.
CARGO_TARGET_DIR="$(cd "$CARGO_TARGET_DIR" && pwd -P)" || exit 1
export CARGO_TARGET_DIR

bin="$CARGO_TARGET_DIR/release/editroom-app"
if [ ! -x "$bin" ]; then
  echo "package-linux: missing release binary at $bin"
  exit 1
fi

dist="$CARGO_TARGET_DIR/dist"
mkdir -p "$dist" || exit 1
# Never leave release-named archives from an earlier run behind a failed build.
rm -f "$dist/Editroom-$version-$arch.AppImage" "$dist/Editroom-$version-linux-$arch.tar.gz" || exit 1
appdir="$dist/Editroom-$version-$arch.AppDir"
rm -rf "$appdir" || exit 1
mkdir -p "$appdir/usr/bin" "$appdir/usr/lib" || exit 1
cp "$bin" "$appdir/usr/bin/editroom-app" || exit 1
chmod 755 "$appdir/usr/bin/editroom-app"

file_sha256() { # file_sha256 <file>
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

# Strip only the staged copy; the target/release binary keeps its debuginfo.
strip_tool="${STRIP:-strip}"
if ! command -v "$strip_tool" > /dev/null 2>&1; then
  echo "package-linux: required strip tool not found: $strip_tool" >&2
  exit 1
fi
binary_before_size="$(stat -c %s "$appdir/usr/bin/editroom-app")"
binary_before_sha="$(file_sha256 "$appdir/usr/bin/editroom-app")" || exit 1
"$strip_tool" --strip-debug -- "$appdir/usr/bin/editroom-app"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-linux: strip failed (exit $status)" >&2
  exit "$status"
fi
binary_after_size="$(stat -c %s "$appdir/usr/bin/editroom-app")"
binary_after_sha="$(file_sha256 "$appdir/usr/bin/editroom-app")" || exit 1
echo "package-linux: stripped editroom-app copy: bytes $binary_before_size -> $binary_after_size; sha256 $binary_before_sha -> $binary_after_sha"

# Only these base-system libraries remain external. In particular, do not
# exclude everything under /lib or /usr/lib: Ubuntu installs libopenh264 there,
# and a machine without FFmpeg development packages does not necessarily have
# it. Versioned loader spellings cover aarch64 and x86_64.
trusted_system_library() { # trusted_system_library <soname>
  case "$1" in
    ld-linux*.so* | ld64.so* | \
      libc.so.* | libm.so.* | libpthread.so.* | libdl.so.* | librt.so.* | \
      libgcc_s.so.* | libstdc++.so.* | libresolv.so.* | libnsl.so.* | \
      libutil.so.* | libanl.so.* | libatomic.so.* | libmvec.so.* | libBrokenLocale.so.* | \
      libthread_db.so.*)
      return 0
      ;;
    *) return 1 ;;
  esac
}

forbidden_codec_library() { # forbidden_codec_library <soname>
  case "$1" in
    libx264.so* | libx265.so* | libxvidcore.so* | libvmaf.so* | \
      libpostproc.so* | libfdk-aac.so* | libxavs*.so* | libvidstab.so* | \
      libfaac.so* | libaacplus.so* | libmpeg2.so*)
      return 0
      ;;
    *) return 1 ;;
  esac
}

is_ffmpeg_runtime_library() { # is_ffmpeg_runtime_library <soname>
  case "$1" in
    libavcodec.so* | libavdevice.so* | libavfilter.so* | libavformat.so* | libavutil.so* | \
      libswresample.so* | libswscale.so*)
      return 0
      ;;
    *) return 1 ;;
  esac
}

bundle_manifest="$dist/bundled-libraries-$arch.txt"
: > "$bundle_manifest"
: > "$dist/ldd-$arch.txt"

# Pure-bash ldd line parser: sets ldd_lib to the path after " => " (or a leading
# absolute path) with the trailing " (0x...)" load address removed, preserving
# paths that contain spaces and spawning no processes.
ldd_parse_line() { # ldd_parse_line <line> (sets global ldd_lib)
  local trimmed
  case "$1" in
    *" => "*) ldd_lib="${1#* => }" ;;
    *)
      trimmed="${1#"${1%%[![:space:]]*}"}"
      case "$trimmed" in
        /*) ldd_lib="$trimmed" ;;
        *) ldd_lib="" ;;
      esac ;;
  esac
  case "$ldd_lib" in
    *" (0x"*) ldd_lib="${ldd_lib% *}" ;;
  esac
}

# Newline-delimited set of already-verified (soname|source) pairs (bash 3.2+).
bundle_verified=$'\n'

# Copy every non-base-system library named by an ldd file. A destination
# collision with different bytes is an error, not something to overwrite.
# The LGPL CLI prefix carries the same FFmpeg ABI plus OpenH264. Use its
# libraries for the app too, rather than mixing two same-soname builds: a
# missing soname in that prefix fails closed instead of silently keeping a
# different FFmpeg build.
bundle_libs() { # bundle_libs <ldd_file> <label>
  local ldd_file="$1" label="$2" line lib name dest pair nl
  nl=$'\n'
  while IFS= read -r line; do
    ldd_parse_line "$line"
    lib="$ldd_lib"
    [ -n "$lib" ] || continue
    name="${lib##*/}"
    if trusted_system_library "$name"; then
      continue
    fi
    if forbidden_codec_library "$name"; then
      echo "package-linux: FAILED: $label resolves forbidden GPL codec library $lib" >&2
      return 1
    fi
    if is_ffmpeg_runtime_library "$name"; then
      if [ ! -f "$cli_prefix/lib/$name" ]; then
        echo "package-linux: FAILED: $label needs FFmpeg library $name, which is missing from CLI prefix $cli_prefix/lib (refusing to mix FFmpeg builds)" >&2
        return 1
      fi
      lib="$cli_prefix/lib/$name"
    fi
    if [ ! -f "$lib" ]; then
      echo "package-linux: FAILED: $label library does not exist: $lib" >&2
      return 1
    fi
    pair="$name|$lib"
    case "$bundle_verified" in
      *"$nl$pair$nl"*) continue ;;
    esac
    dest="$appdir/usr/lib/$name"
    if [ -f "$dest" ]; then
      if ! cmp -s "$lib" "$dest"; then
        echo "package-linux: FAILED: different libraries want the same usr/lib/$name ($lib)" >&2
        return 1
      fi
      bundle_verified="$bundle_verified$pair$nl"
      continue
    fi
    cp -L "$lib" "$dest" || return 1
    printf '%s\t%s\t%s\n' "$name" "$lib" "$label" >> "$bundle_manifest"
    bundle_verified="$bundle_verified$pair$nl"
    echo "package-linux: bundled $name <- $lib ($label)"
  done < "$ldd_file"
}

# Record one executable's direct dependencies. The per-root file is retained
# for diagnosis; ldd-<arch>.txt is the combined source-resolution log.
record_ldd() { # record_ldd <binary> <label>
  local binary="$1" label="$2"
  local ldd_file="$dist/ldd-$label-$arch.txt"
  printf '== %s: %s ==\n' "$label" "$binary" >> "$dist/ldd-$arch.txt"
  ldd "$binary" > "$ldd_file" 2>&1
  status=$?
  cat "$ldd_file" >> "$dist/ldd-$arch.txt"
  if [ "$status" -ne 0 ]; then
    echo "package-linux: FAILED: ldd $label exited $status" >&2
    return "$status"
  fi
  if grep -q 'not found' "$ldd_file"; then
    echo "package-linux: FAILED: unresolved source libraries for $label:" >&2
    grep 'not found' "$ldd_file" >&2
    return 1
  fi
}

record_and_bundle() { # record_and_bundle <binary> <label>
  record_ldd "$1" "$2" || return 1
  bundle_libs "$dist/ldd-$2-$arch.txt" "$2"
}

# ldd the app now to locate its FFmpeg prefix, but defer copying until the LGPL
# CLI guard has selected one consistent FFmpeg runtime prefix.
record_ldd "$bin" editroom-app || exit 1
app_ffmpeg_libavcodec=""
while IFS= read -r ldd_line; do
  ldd_trimmed="${ldd_line#"${ldd_line%%[![:space:]]*}"}"
  case "${ldd_trimmed%% *}" in
    libavcodec.so*)
      case "$ldd_line" in
        *" => "*)
          ldd_parse_line "$ldd_line"
          app_ffmpeg_libavcodec="$ldd_lib"
          break ;;
      esac ;;
  esac
done < "$dist/ldd-editroom-app-$arch.txt"
ffmpeg_lib_dir=""
if [ -n "$app_ffmpeg_libavcodec" ]; then
  ffmpeg_lib_dir="$(dirname "$app_ffmpeg_libavcodec")"
fi

check_ffmpeg_configuration() { # check_ffmpeg_configuration <label> <configuration>
  local label="$1" config="$2"
  if [ -z "$config" ]; then
    echo "package-linux: FAILED: cannot read the configuration line of $label; GPL guard fails closed" >&2
    return 1
  fi
  case "$config" in
    *--enable-gpl* | *--enable-nonfree* | *--enable-version3* | \
    *--enable-libx264* | *--enable-libx265* | *--enable-libxvid* | *--enable-libvmaf* | \
    *--enable-libfdk-aac* | *--enable-libopencore-amrnb* | *--enable-libopencore-amrwb* | \
    *--enable-libvo-amrwbenc* | *--enable-libkvazaar*)
      echo "package-linux: FAILED: $label is a GPL/nonfree/version3 or forbidden-codec FFmpeg build: $config" >&2
      return 1
      ;;
  esac
}

# The app may link another FFmpeg prefix than the CLI. Check both that prefix's
# runnable CLI (when present) and the libavcodec binary's embedded configure
# markers, so a GPL libavcodec cannot slip into the app half of the package.
if [ -n "$app_ffmpeg_libavcodec" ]; then
  if grep -aFq -- '--enable-gpl' "$app_ffmpeg_libavcodec" ||
      grep -aFq -- '--enable-nonfree' "$app_ffmpeg_libavcodec" ||
      grep -aFq -- '--enable-version3' "$app_ffmpeg_libavcodec"; then
    echo "package-linux: FAILED: app-linked $app_ffmpeg_libavcodec contains GPL/nonfree/version3 configuration" >&2
    exit 1
  fi
  if [ -n "$ffmpeg_lib_dir" ]; then
    app_ffmpeg_prefix="$(dirname "$ffmpeg_lib_dir")"
    if [ -x "$app_ffmpeg_prefix/bin/ffmpeg" ]; then
      app_ffmpeg_version="$("$app_ffmpeg_prefix/bin/ffmpeg" -hide_banner -version 2>/dev/null)"
      app_ffmpeg_rc=$?
      if [ "$app_ffmpeg_rc" -ne 0 ]; then
        echo "package-linux: FAILED: app-linked FFmpeg CLI failed its version check (exit $app_ffmpeg_rc)" >&2
        exit 1
      fi
      app_ffmpeg_config="$(printf '%s\n' "$app_ffmpeg_version" | sed -n 's/^ *configuration: //p')"
      check_ffmpeg_configuration "app-linked $app_ffmpeg_prefix/bin/ffmpeg" "$app_ffmpeg_config" || exit 1
    fi
  fi
fi

# Bundle an LGPL-only ffmpeg/ffprobe CLI next to the binary: locate_ffmpeg()
# looks next to the executable first, and a clean machine has no system
# ffmpeg. Missing, non-runnable or GPL/nonfree builds are hard failures.
cli_prefix="${FFMPEG_CLI_PREFIX:-}"
if [ -z "$cli_prefix" ] && [ -n "$ffmpeg_lib_dir" ]; then
  cli_prefix="$(dirname "$ffmpeg_lib_dir")"
fi
if [ -z "$cli_prefix" ] || [ ! -x "$cli_prefix/bin/ffmpeg" ]; then
  echo "package-linux: FAILED: an LGPL ffmpeg CLI with libopenh264 is required (missing ${cli_prefix:-<unknown>}/bin/ffmpeg)" >&2
  exit 1
fi
cli_version_output="$("$cli_prefix/bin/ffmpeg" -hide_banner -version 2>/dev/null)"
cli_version_rc=$?
if [ "$cli_version_rc" -ne 0 ]; then
  echo "package-linux: FAILED: $cli_prefix/bin/ffmpeg -version exited $cli_version_rc" >&2
  exit 1
fi
cli_version_line="${cli_version_output%%$'\n'*}"
cli_config="$(printf '%s\n' "$cli_version_output" | sed -n 's/^ *configuration: //p')"
check_ffmpeg_configuration "$cli_prefix/bin/ffmpeg" "$cli_config" || exit 1
case "$cli_version_line" in
  *"ffmpeg version 8.1.4"*) ;;
  *)
    echo "package-linux: FAILED: source offer requires FFmpeg 8.1.4, got: $cli_version_line" >&2
    exit 1
    ;;
esac
case "$cli_config" in
  *--enable-libopenh264*) ;;
  *)
    echo "package-linux: FAILED: $cli_prefix/bin/ffmpeg lacks --enable-libopenh264" >&2
    exit 1
    ;;
esac
if [ ! -x "$cli_prefix/bin/ffprobe" ]; then
  echo "package-linux: FAILED: $cli_prefix/bin/ffprobe is missing or not executable (self-contained package requires ffprobe next to ffmpeg)" >&2
  exit 1
fi
cp "$cli_prefix/bin/ffmpeg" "$appdir/usr/bin/ffmpeg" || exit 1
chmod 755 "$appdir/usr/bin/ffmpeg" || exit 1
cp "$cli_prefix/bin/ffprobe" "$appdir/usr/bin/ffprobe" || exit 1
chmod 755 "$appdir/usr/bin/ffprobe" || exit 1
echo "package-linux: bundled ffmpeg/ffprobe CLI from $cli_prefix/bin (LGPL, OpenH264)"

bundle_libs "$dist/ldd-editroom-app-$arch.txt" editroom-app || exit 1

# The CLI links more of FFmpeg than the app (libavfilter/libavdevice) and can
# use system-prefix OpenH264. Record both CLIs independently before scanning
# the closure of all copied libraries.
for cli in ffmpeg ffprobe; do
  record_and_bundle "$appdir/usr/bin/$cli" "$cli" || exit 1
done
app_libavcodec_soname="$(awk '$1 ~ /^libavcodec\.so/ && $2 == "=>" { print $1; exit }' "$dist/ldd-editroom-app-$arch.txt")"
cli_libavcodec_soname="$(awk '$1 ~ /^libavcodec\.so/ && $2 == "=>" { print $1; exit }' "$dist/ldd-ffmpeg-$arch.txt")"
if [ -z "$app_libavcodec_soname" ] || [ "$app_libavcodec_soname" != "$cli_libavcodec_soname" ]; then
  echo "package-linux: FAILED: app links libavcodec '$app_libavcodec_soname' but bundled CLI links '$cli_libavcodec_soname'; refusing to mix FFmpeg ABIs" >&2
  exit 1
fi
scanned_libs="$dist/.scanned-libraries-$arch"
: > "$scanned_libs"
scan_more=1
while [ "$scan_more" -eq 1 ]; do
  scan_more=0
  for bundled_lib in "$appdir"/usr/lib/*.so*; do
    [ -f "$bundled_lib" ] || continue
    if grep -F -x -q "$bundled_lib" "$scanned_libs"; then
      continue
    fi
    printf '%s\n' "$bundled_lib" >> "$scanned_libs"
    lib_name="$(basename "$bundled_lib")"
    lib_ldd="$dist/ldd-bundled-source-$arch.tmp"
    printf '== bundled: %s ==\n' "$bundled_lib" >> "$dist/ldd-$arch.txt"
    LD_LIBRARY_PATH="$appdir/usr/lib" ldd "$bundled_lib" > "$lib_ldd" 2>&1
    status=$?
    cat "$lib_ldd" >> "$dist/ldd-$arch.txt"
    if [ "$status" -ne 0 ] || grep -q 'not found' "$lib_ldd"; then
      echo "package-linux: FAILED: cannot resolve dependencies of bundled $lib_name" >&2
      cat "$lib_ldd" >&2
      exit 1
    fi
    bundle_libs "$lib_ldd" "dependency of $lib_name" || exit 1
    scan_more=1
  done
done
rm -f "$scanned_libs" "$dist/ldd-bundled-source-$arch.tmp"

# The manifest and usr/lib must describe exactly the same regular libraries.
manifest_names="$(cut -f1 "$bundle_manifest" | LC_ALL=C sort)"
actual_names="$(for lib in "$appdir"/usr/lib/*.so*; do
  [ -f "$lib" ] && basename "$lib"
done | LC_ALL=C sort)"
if [ "$manifest_names" != "$actual_names" ]; then
  echo "package-linux: FAILED: bundle manifest does not match usr/lib contents:" >&2
  printf '%s\n' "manifest:" "$manifest_names" "usr/lib:" "$actual_names" >&2
  exit 1
fi

# Rewrite RUNPATHs in packaged copies only. The FFmpeg CLI must work directly
# (without AppRun's LD_LIBRARY_PATH), and FFmpeg shared libraries must find
# their siblings in usr/lib through $ORIGIN.
patchelf_tool="${PATCHELF:-patchelf}"
if ! command -v "$patchelf_tool" > /dev/null 2>&1; then
  echo "package-linux: FAILED: patchelf is required to rewrite packaged RUNPATHs (missing: $patchelf_tool)" >&2
  exit 1
fi
for cli in ffmpeg ffprobe; do
  cli_path="$appdir/usr/bin/$cli"
  [ -f "$cli_path" ] || continue
  "$patchelf_tool" --set-rpath '$ORIGIN/../lib' "$cli_path" || exit 1
  runpath="$("$patchelf_tool" --print-rpath "$cli_path")" || exit 1
  if [ "$runpath" != '$ORIGIN/../lib' ]; then
    echo "package-linux: FAILED: unexpected RUNPATH for $cli: $runpath" >&2
    exit 1
  fi
  echo "package-linux: patched RUNPATH usr/bin/$cli -> $runpath"
done
for bundled_lib in "$appdir"/usr/lib/*.so*; do
  [ -f "$bundled_lib" ] || continue
  lib_name="$(basename "$bundled_lib")"
  "$patchelf_tool" --set-rpath '$ORIGIN' "$bundled_lib" || exit 1
  runpath="$("$patchelf_tool" --print-rpath "$bundled_lib")" || exit 1
  if [ "$runpath" != '$ORIGIN' ]; then
    echo "package-linux: FAILED: unexpected RUNPATH for usr/lib/$lib_name: $runpath" >&2
    exit 1
  fi
done

# Compliance payload: upstream licenses/source offers plus an inventory of every
# bundled repository library. Missing/empty/unmapped entries fail before tar.
license_dir="$appdir/usr/share/licenses/editroom"
mkdir -p "$license_dir"
repo_license="$repo/LICENSE"
app_icon_license="$repo/crates/editroom-app/assets/app-icon/LICENSE-Editroom.txt"
for required_source in "$repo_license" "$app_icon_license"; do
  if [ ! -s "$required_source" ]; then
    echo "package-linux: FAILED: missing repository license input $required_source" >&2
    exit 1
  fi
done
cp "$repo_license" "$license_dir/Editroom-LICENSE" || exit 1
cp "$app_icon_license" "$license_dir/AppIcon-LICENSE.txt" || exit 1

ffmpeg_license_src=""
ffmpeg_lgpl_src=""
for candidate_dir in "${FFMPEG_LICENSE_DIR:-}" "$cli_prefix/share/licenses/ffmpeg" \
    "$cli_prefix/share/doc/ffmpeg" "$cli_prefix/licenses" "$cli_prefix"; do
  [ -n "$candidate_dir" ] || continue
  if [ -z "$ffmpeg_license_src" ]; then
    for candidate_name in LICENSE.md LICENSE LICENSE.txt; do
      if [ -s "$candidate_dir/$candidate_name" ]; then
        ffmpeg_license_src="$candidate_dir/$candidate_name"
        break
      fi
    done
  fi
  if [ -z "$ffmpeg_lgpl_src" ] && [ -s "$candidate_dir/COPYING.LGPLv2.1" ]; then
    ffmpeg_lgpl_src="$candidate_dir/COPYING.LGPLv2.1"
  fi
done
if [ -z "$ffmpeg_license_src" ] || [ -z "$ffmpeg_lgpl_src" ]; then
  echo "package-linux: FAILED: FFmpeg LICENSE/LICENSE.md and COPYING.LGPLv2.1 not found in CLI prefix or FFMPEG_LICENSE_DIR" >&2
  exit 1
fi
cp "$ffmpeg_license_src" "$license_dir/FFmpeg-LICENSE" || exit 1
cp "$ffmpeg_lgpl_src" "$license_dir/FFmpeg-COPYING.LGPLv2.1" || exit 1

openh264_license_src="${OPENH264_LICENSE_FILE:-}"
if [ -n "$openh264_license_src" ]; then
  [ -s "$openh264_license_src" ] || {
    echo "package-linux: FAILED: OPENH264_LICENSE_FILE is missing or empty: $openh264_license_src" >&2
    exit 1
  }
else
  for candidate_dir in /usr/share/doc/libopenh264-7 /usr/share/doc/libopenh264-dev; do
    if [ -s "$candidate_dir/copyright" ]; then
      openh264_license_src="$candidate_dir/copyright"
      break
    fi
  done
fi
if [ -z "$openh264_license_src" ] || [ ! -s "$openh264_license_src" ]; then
  echo "package-linux: FAILED: OpenH264 copyright/license file not found (set OPENH264_LICENSE_FILE)" >&2
  exit 1
fi
cp "$openh264_license_src" "$license_dir/OpenH264-COPYING" || exit 1
openh264_meta="$(dpkg-query -W -f='${Source}\t${Version}' libopenh264-7 2>/dev/null || true)"
openh264_source=""
openh264_version=""
IFS=$'\t' read -r openh264_source openh264_version <<< "$openh264_meta"
if [ -z "$openh264_source" ] || [ -z "$openh264_version" ]; then
  echo "package-linux: FAILED: cannot read Ubuntu source package/version for libopenh264-7" >&2
  exit 1
fi
openh264_upstream_version="${openh264_version%%+*}"

cat > "$license_dir/FFmpeg-SOURCE-OFFER.txt" <<EOF
FFmpeg corresponding-source information
=======================================

This package bundles FFmpeg 8.1.4 shared libraries and its ffmpeg/ffprobe
command-line tools. FFmpeg is LGPL-2.1-or-later in this build; see
FFmpeg-LICENSE and FFmpeg-COPYING.LGPLv2.1 in this directory.

Upstream release source archive:
  https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz
Expected SHA-256 of that archive:
  8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
Official source repository:
  https://git.ffmpeg.org/ffmpeg.git

Use the exact version/configuration below to obtain corresponding source and
build replacement shared libraries/CLI tools. The build disabled GPL, nonfree
and version3 options and enabled libopenh264:

Bundled CLI version:
$cli_version_output

Bundled CLI configuration:
$cli_config
EOF

cat > "$license_dir/OpenH264-SOURCE-OFFER.txt" <<EOF
OpenH264 corresponding-source information
==========================================

This package bundles libopenh264.so.7 (BSD-2-Clause; see OpenH264-COPYING).
The installed Ubuntu binary package originates from:

  Source package: $openh264_source
  Package version: $openh264_version
  Ubuntu source page: https://launchpad.net/ubuntu/+source/$openh264_source/$openh264_version
  Ubuntu archive pool: http://archive.ubuntu.com/ubuntu/pool/universe/o/$openh264_source/
  Upstream repository: https://github.com/cisco/openh264
  Upstream release: https://github.com/cisco/openh264/releases/tag/v${openh264_upstream_version}

OpenH264-COPYING retains the Ubuntu copyright file with the BSD-2-Clause
license text and the other upstream file notices.
EOF

third_party_license() { # third_party_license <soname>
  if is_ffmpeg_runtime_library "$1"; then
    printf '%s' 'LGPL-2.1-or-later (FFmpeg)'
    return 0
  fi
  case "$1" in
    libopenh264.so.*) printf '%s' 'BSD-2-Clause' ;;
    libasound.so.*) printf '%s' 'LGPL-2.1-or-later' ;;
    libfreetype.so.*) printf '%s' 'FreeType License (FTL) or GPL-2.0-or-later' ;;
    libpng16.so.*) printf '%s' 'libpng-2.0' ;;
    libz.so.*) printf '%s' 'Zlib' ;;
    libbz2.so.*) printf '%s' 'bzip2-1.0.6' ;;
    libbrotli*.so.*) printf '%s' 'MIT' ;;
    libxcb.so.* | libxcb-*.so.* | libXau.so.* | libXdmcp.so.* | libxkbcommon*.so.*)
      printf '%s' 'MIT'
      ;;
    libbsd.so.*) printf '%s' 'BSD-3-Clause' ;;
    libmd.so.*) printf '%s' 'BSD-3-Clause / BSD-2-Clause / ISC / Public Domain' ;;
    *) return 1 ;;
  esac
}

{
  printf '%s\n' \
    'Third-party shared-library notices' \
    '==================================' \
    '' \
    'Bundled shared libraries (generated from bundled-libraries-'"$arch"'.txt):' \
    '' \
    'The package also contains the FFmpeg ffmpeg/ffprobe CLI under LGPL-2.1-or-later;' \
    'see FFmpeg-LICENSE, FFmpeg-COPYING.LGPLv2.1 and FFmpeg-SOURCE-OFFER.txt.' \
    '' \
    'SONAME                       LICENSE'
  while IFS=$'\t' read -r lib_name _; do
    [ -n "$lib_name" ] || continue
    lib_license="$(third_party_license "$lib_name")" || {
      echo "package-linux: FAILED: no license mapping for bundled library $lib_name" >&2
      exit 1
    }
    printf '%-28s %s\n' "$lib_name" "$lib_license"
  done < "$bundle_manifest"
  printf '%s\n' '' \
    'This inventory records the declared licenses of the bundled libraries;' \
    'upstream copyright notices and license texts remain applicable. FFmpeg' \
    'and OpenH264 full texts and source offers are included in this directory.' \
    'Full per-package copyright texts are in third-party/ (see third-party/INDEX.txt).'
} > "$license_dir/THIRD-PARTY-NOTICES.txt"

# Full third-party copyright texts: every bundled library must resolve to the
# Ubuntu binary package that shipped it (`dpkg -S`), and that package's
# /usr/share/doc/<pkg>/copyright is copied verbatim. FFmpeg runtime libraries
# bundled from the pinned LGPL prefix are covered by the FFmpeg license texts
# above. A library that cannot be mapped to a readable copyright file fails
# closed before tar.
third_party_dir="$license_dir/third-party"
rm -rf "$third_party_dir"
mkdir -p "$third_party_dir"
third_party_index="$third_party_dir/INDEX.txt"
if ! command -v dpkg > /dev/null 2>&1 || ! command -v dpkg-query > /dev/null 2>&1; then
  echo "package-linux: FAILED: dpkg/dpkg-query are required to resolve bundled libraries to package copyright files" >&2
  exit 1
fi
ffmpeg_index_version="$(printf '%s\n' "$cli_version_line" | sed -n 's/^ffmpeg version \([^ ][^ ]*\).*/\1/p')"
if [ -z "$ffmpeg_index_version" ]; then
  echo "package-linux: FAILED: cannot parse the bundled FFmpeg version from: $cli_version_line" >&2
  exit 1
fi

{
  printf '%s\n' \
    "# Third-party bundled-library license index for Editroom $version ($arch)" \
    "# Generated by scripts/package-linux.sh; one tab-separated row per bundled usr/lib library." \
    "# COPYRIGHT FILE(S) are relative to usr/share/licenses/editroom/; see also THIRD-PARTY-NOTICES.txt." \
    "# FFmpeg rows: built from the pinned LGPL source (FFmpeg-SOURCE-OFFER.txt); see FFmpeg-LICENSE and FFmpeg-COPYING.LGPLv2.1." \
    "# SONAME	PACKAGE	VERSION	COPYRIGHT FILE(S)	BUNDLED SOURCE"
  while IFS=$'\t' read -r lib_name lib_source _label; do
    [ -n "$lib_name" ] || continue
    case "$lib_source" in
      "$cli_prefix"/lib/*)
        if is_ffmpeg_runtime_library "$lib_name"; then
          printf '%s\t%s\t%s\t%s\t%s\n' "$lib_name" 'FFmpeg (editroom LGPL build)' "$ffmpeg_index_version" \
            'FFmpeg-LICENSE; FFmpeg-COPYING.LGPLv2.1; FFmpeg-SOURCE-OFFER.txt' "$lib_source"
          continue
        fi
        ;;
    esac
    real_source="$(readlink -f "$lib_source" 2>/dev/null || printf '%s' "$lib_source")"
    if [ ! -e "$real_source" ]; then
      echo "package-linux: FAILED: bundled library source is missing: $lib_source ($lib_name)" >&2
      exit 1
    fi
    owner_pkg=""
    owner_count=0
    while IFS= read -r candidate; do
      [ -n "$candidate" ] || continue
      # dpkg -S can also print diversion/local lines; keep only real packages.
      if dpkg-query -W -f='${Package}' "$candidate" > /dev/null 2>&1; then
        owner_count=$((owner_count + 1))
        owner_pkg="$candidate"
      fi
    done <<EOF_DPKG
$(dpkg -S "$real_source" 2>/dev/null | cut -d: -f1 | LC_ALL=C sort -u)
EOF_DPKG
    if [ "$owner_count" -ne 1 ]; then
      echo "package-linux: FAILED: expected exactly one dpkg package for bundled $lib_name ($real_source), found $owner_count (last: $owner_pkg)" >&2
      dpkg -S "$real_source" >&2 || true
      exit 1
    fi
    pkg_version="$(dpkg-query -W -f='${Version}' "$owner_pkg" 2>/dev/null)"
    if [ -z "$pkg_version" ]; then
      echo "package-linux: FAILED: cannot read dpkg version for $owner_pkg ($lib_name)" >&2
      exit 1
    fi
    pkg_source="$(dpkg-query -W -f='${source:Package} ${source:Version}' "$owner_pkg" 2>/dev/null || true)"
    doc_dir="/usr/share/doc/$owner_pkg"
    pkg_dest_dir="$third_party_dir/$owner_pkg"
    mkdir -p "$pkg_dest_dir" || exit 1
    copied=0
    for candidate in "$doc_dir/copyright" "$doc_dir/LICENSE" "$doc_dir/LICENSE.txt" "$doc_dir/LICENSE.md"; do
      if [ -s "$candidate" ]; then
        cp "$candidate" "$pkg_dest_dir/copyright" || exit 1
        copied=1
        break
      fi
    done
    if [ "$copied" -ne 1 ] && [ -s "$doc_dir/copyright.gz" ]; then
      gzip -dc "$doc_dir/copyright.gz" > "$pkg_dest_dir/copyright" || exit 1
      copied=1
    fi
    if [ "$copied" -ne 1 ] || [ ! -s "$pkg_dest_dir/copyright" ]; then
      echo "package-linux: FAILED: no copyright/changelog license file for bundled $lib_name -> package $owner_pkg (looked in $doc_dir)" >&2
      exit 1
    fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$lib_name" "$owner_pkg" "$pkg_version" \
      "third-party/$owner_pkg/copyright" \
      "$real_source (source package: ${pkg_source:-unknown}; copyright sha256: $(file_sha256 "$pkg_dest_dir/copyright"))"
  done < "$bundle_manifest"
} > "$third_party_index"
if [ ! -s "$third_party_index" ]; then
  echo "package-linux: FAILED: third-party license index is empty: $third_party_index" >&2
  exit 1
fi
third_party_packages="$(find "$third_party_dir" -mindepth 2 -maxdepth 2 -type f -name copyright | wc -l | tr -d ' ')"
if [ "$third_party_packages" -lt 1 ]; then
  echo "package-linux: FAILED: no third-party copyright files were collected in $third_party_dir" >&2
  exit 1
fi
echo "package-linux: collected $third_party_packages third-party copyright files (index: third-party/INDEX.txt)"

required_license_files=(
  Editroom-LICENSE
  AppIcon-LICENSE.txt
  FFmpeg-LICENSE
  FFmpeg-COPYING.LGPLv2.1
  FFmpeg-SOURCE-OFFER.txt
  OpenH264-COPYING
  OpenH264-SOURCE-OFFER.txt
  THIRD-PARTY-NOTICES.txt
  third-party/INDEX.txt
)
for required_license in "${required_license_files[@]}"; do
  if [ ! -s "$license_dir/$required_license" ]; then
    echo "package-linux: FAILED: required license payload missing/empty: usr/share/licenses/editroom/$required_license" >&2
    exit 1
  fi
done
echo "package-linux: licenses verified (${#required_license_files[@]} files in usr/share/licenses/editroom)"

cat > "$appdir/editroom-app.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Editroom
Comment=Cross-platform video editor (editroom-rs)
Exec=editroom-app
Icon=editroom-app
Categories=AudioVideo;Video;
Terminal=false
DESKTOP

icon_src="$repo/crates/editroom-app/assets/app-icon/AppIcon.appiconset/icon_256x256@1x.png"
if [ ! -f "$icon_src" ]; then
  echo "package-linux: missing app icon at $icon_src" >&2
  exit 1
fi
mkdir -p "$appdir/usr/share/icons/hicolor/256x256/apps"
cp "$icon_src" "$appdir/editroom-app.png" || exit 1
cp "$icon_src" "$appdir/usr/share/icons/hicolor/256x256/apps/editroom-app.png" || exit 1

cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
LD_LIBRARY_PATH="$here/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export LD_LIBRARY_PATH
exec "$here/usr/bin/editroom-app" "$@"
APPRUN
chmod 755 "$appdir/AppRun"

# 6. Verify the assembled AppDir before writing tar.gz/AppImage (SKIP_VERIFY=1 skips this step).
verify_fail=0
if [ "${SKIP_VERIFY:-0}" != "1" ]; then
  verify_dir="$dist/verify"
  rm -rf "$verify_dir"
  mkdir -p "$verify_dir"
  # 6a. Every non-base-system dependency of every entry point must resolve
  # inside the AppDir, not merely resolve somewhere on the build machine.
  : > "$dist/ldd-bundled-$arch.txt"
  for bundled in "$appdir/usr/bin/editroom-app" "$appdir/usr/bin/ffmpeg" "$appdir/usr/bin/ffprobe"; do
    [ -f "$bundled" ] || continue
    bundled_name="$(basename "$bundled")"
    ldd_out="$verify_dir/ldd-$bundled_name.txt"
    printf '== %s: %s ==\n' "$bundled_name" "$bundled" >> "$dist/ldd-bundled-$arch.txt"
    LD_LIBRARY_PATH="$appdir/usr/lib" ldd "$bundled" > "$ldd_out" 2>&1
    ldd_rc=$?
    cat "$ldd_out" >> "$dist/ldd-bundled-$arch.txt"
    missing="$(grep -F 'not found' "$ldd_out" || true)"
    if [ "$ldd_rc" -ne 0 ] || [ -n "$missing" ]; then
      echo "package-linux: verify FAILED: $bundled_name has unresolved libraries (ldd exit $ldd_rc):" >&2
      cat "$ldd_out" >&2
      verify_fail=1
      continue
    fi
    outside=""
    while IFS= read -r line; do
      ldd_parse_line "$line"
      lib="$ldd_lib"
      [ -n "$lib" ] || continue
      if trusted_system_library "${lib##*/}"; then
        continue
      fi
      case "$lib" in
        "$appdir/usr/lib/"*) ;;
        *) outside="$outside$lib\n" ;;
      esac
    done < "$ldd_out"
    if [ -n "$outside" ]; then
      echo "package-linux: verify FAILED: $bundled_name uses non-base libraries outside the AppDir:" >&2
      printf '%b' "$outside" >&2
      verify_fail=1
    else
      echo "package-linux: verify: ldd $bundled_name -> no missing libraries; all non-base libraries are in usr/lib"
    fi
  done

  # 6a-direct. The packaged FFmpeg CLIs must also resolve via their rewritten
  # $ORIGIN RUNPATH without AppRun's LD_LIBRARY_PATH and without build prefixes.
  for direct_cli in ffmpeg ffprobe; do
    direct_bin="$appdir/usr/bin/$direct_cli"
    [ -f "$direct_bin" ] || continue
    direct_ldd="$verify_dir/direct-ldd-$direct_cli.txt"
    env -u LD_LIBRARY_PATH ldd "$direct_bin" > "$direct_ldd" 2>&1
    direct_rc=$?
    if [ "$direct_rc" -ne 0 ] || grep -q 'not found' "$direct_ldd" ||
        grep -Eq '/opt/ffmpeg-cli/|/opt/ffmpeg/' "$direct_ldd"; then
      echo "package-linux: verify FAILED: $direct_cli direct ldd is not self-contained (exit $direct_rc):" >&2
      cat "$direct_ldd" >&2
      verify_fail=1
    else
      echo "package-linux: verify: direct ldd $direct_cli -> self-contained without LD_LIBRARY_PATH"
    fi
  done

  # The desktop entry and both installed icons must use the real source
  # AppIcon, not a regenerated placeholder.
  if ! grep -qx 'Icon=editroom-app' "$appdir/editroom-app.desktop"; then
    echo "package-linux: verify FAILED: desktop Icon=editroom-app is missing" >&2
    verify_fail=1
  fi
  for installed_icon in "$appdir/editroom-app.png" \
      "$appdir/usr/share/icons/hicolor/256x256/apps/editroom-app.png"; do
    if ! cmp -s "$icon_src" "$installed_icon"; then
      echo "package-linux: verify FAILED: icon differs from $icon_src: $installed_icon" >&2
      verify_fail=1
    fi
  done

  # 6a-licenses. The per-package third-party copyright directory and its
  # INDEX.txt must exist, cover every bundled usr/lib soname, and point at
  # non-empty files inside the AppDir.
  verify_licenses="$appdir/usr/share/licenses/editroom"
  verify_tp_index="$verify_licenses/third-party/INDEX.txt"
  if [ ! -s "$verify_tp_index" ]; then
    echo "package-linux: verify FAILED: missing third-party license index: usr/share/licenses/editroom/third-party/INDEX.txt" >&2
    verify_fail=1
  else
    lic_index_ok=1
    indexed_names="$(grep -v '^#' "$verify_tp_index" | cut -f1 | LC_ALL=C sort)"
    expected_names="$(cut -f1 "$bundle_manifest" | LC_ALL=C sort)"
    if [ "$indexed_names" != "$expected_names" ]; then
      echo "package-linux: verify FAILED: third-party/INDEX.txt does not cover exactly the bundled libraries" >&2
      verify_fail=1
      lic_index_ok=0
    fi
    while IFS=$'\t' read -r idx_soname _ _ idx_files _; do
      case "$idx_soname" in ''|'#'*) continue ;; esac
      [ -n "$idx_files" ] || { echo "package-linux: verify FAILED: INDEX row without files: $idx_soname" >&2; verify_fail=1; lic_index_ok=0; continue; }
      IFS=';' read -ra idx_file_list <<< "$idx_files"
      for idx_file in "${idx_file_list[@]}"; do
        idx_file="$(printf '%s' "$idx_file" | sed 's/^ *//; s/ *$//')"
        [ -n "$idx_file" ] || continue
        if [ ! -s "$verify_licenses/$idx_file" ]; then
          echo "package-linux: verify FAILED: INDEX $idx_soname references missing/empty $idx_file" >&2
          verify_fail=1
          lic_index_ok=0
        fi
      done
    done < "$verify_tp_index"
    if [ "$lic_index_ok" -eq 1 ]; then
      echo "package-linux: verify: third-party/INDEX.txt covers $(printf '%s\n' "$expected_names" | grep -c .) bundled libraries; copyright files present"
    fi
  fi

  # 6b. Headless export through AppRun (no display needed): fixture and probe
  # both use bundled tools so verification never depends on host ffmpeg/libx264
  # or host ffprobe (the app looks for ffprobe next to its ffmpeg at runtime).
  clip="$verify_dir/clip.mp4"
  env -u LD_LIBRARY_PATH "$appdir/usr/bin/ffmpeg" -y -hide_banner -loglevel error \
    -f lavfi -i "testsrc2=size=320x180:rate=30" -t 2 -c:v libopenh264 -pix_fmt yuv420p -g 30 \
    "$clip" || { echo "package-linux: verify FAILED: cannot build fixture clip with bundled ffmpeg" >&2; verify_fail=1; }
  if [ ! -s "$clip" ]; then
    verify_fail=1
  else
    out_mp4="$verify_dir/out.mp4"
    rm -f "$out_mp4"
    ( cd "$verify_dir" && EDITROOM_SETTINGS_PATH="$verify_dir/settings.json" \
        "$appdir/AppRun" --new --import "$clip" --append --export "$out_mp4" ) \
      > "$verify_dir/export.stdout" 2> "$verify_dir/export.log"
    export_rc=$?
    echo "package-linux: verify: AppRun headless export exit $export_rc (log $verify_dir/export.log)"
    if [ "$export_rc" -ne 0 ] || [ ! -s "$out_mp4" ]; then
      echo "package-linux: verify FAILED: headless export through AppRun (exit $export_rc)" >&2
      tail -5 "$verify_dir/export.log" >&2
      verify_fail=1
    elif [ -s "$verify_dir/export.stdout" ]; then
      echo "package-linux: verify FAILED: AppRun headless export polluted stdout (see export.stdout)" >&2
      verify_fail=1
    else
      probe_out="$(env -u LD_LIBRARY_PATH "$appdir/usr/bin/ffprobe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height -of csv=p=0 "$out_mp4" 2> /dev/null || true)"
      echo "package-linux: verify: exported video stream ${probe_out:-<none>} ($(stat -c %s "$out_mp4" 2> /dev/null || echo 0) bytes, bundled ffprobe)"
      if [ -z "$probe_out" ]; then
        echo "package-linux: verify FAILED: bundled ffprobe found no video stream in the export" >&2
        verify_fail=1
      fi
    fi
  fi

  # 6c. The packaged window opens under Xvfb and the grab is non-blank.
  if [ -n "$(command -v xvfb-run || true)" ] && [ -n "$(command -v import || true)" ] \
      && [ -n "$(command -v xwininfo || true)" ] && [ -f "$verify_dir/clip.mp4" ]; then
    # shellcheck source=lib/x11-capture.sh
    . "$repo/scripts/lib/x11-capture.sh"
    gui_png="$verify_dir/app-window.png"
    gui_log="$verify_dir/gui.log"
    rm -f "$gui_png" "$gui_log"
    (
      cd "$verify_dir" || exit 1
      # shellcheck disable=SC2016  # the inner script reads its positional args
      xvfb-run -a -s "-screen 0 1600x1000x24" bash -c '
        "$0" --import "$1" --append > /dev/null 2> "$2" &
        app=$!
        i=0
        while [ "$i" -lt 60 ]; do
          if xwininfo -root -tree 2>/dev/null | grep -q "editroom-rs"; then break; fi
          sleep 0.5
          i=$((i + 1))
        done
        sleep 8
        import -window root "$3" 2>/dev/null
        import_rc=$?
        kill "$app" 2>/dev/null
        # The app was killed on purpose: its 143 is not the check result.
        wait "$app" 2>/dev/null
        exit "$import_rc"
      ' "$appdir/AppRun" "$verify_dir/clip.mp4" "$gui_log" "$gui_png"
    )
    gui_rc=$?
    ymax="$(PATH="$PATH:$appdir/usr/bin" x11_ymax "$gui_png" 2>/dev/null || true)"
    if [ "$gui_rc" -eq 0 ] && [ -s "$gui_png" ] && x11_nonblank "${ymax:-}"; then
      echo "package-linux: verify: packaged window opened and painted under Xvfb (X root grab YMAX=$ymax)"
    else
      echo "package-linux: verify FAILED: packaged window did not paint under Xvfb (import rc=$gui_rc YMAX=${ymax:-?}; log $gui_log)" >&2
      verify_fail=1
    fi
  else
    echo "package-linux: verify: SKIPPED packaged-window check (needs xvfb-run, xwininfo, import)"
  fi
fi
if [ "$verify_fail" -ne 0 ]; then
  echo "package-linux: FAILED (verification; no release archives produced)" >&2
  exit 1
fi

# Emit release archives only after AppDir verification (or explicit SKIP_VERIFY=1).
tarfile="$dist/Editroom-$version-linux-$arch.tar.gz"
rm -f "$tarfile"
tar -C "$dist" -czf "$tarfile" "$(basename "$appdir")"
status=$?
if [ "$status" -ne 0 ]; then
  rm -f "$tarfile"
  echo "package-linux: tar failed (exit $status)" >&2
  exit "$status"
fi
echo "package-linux: appdir $appdir"
echo "package-linux: tar    $tarfile ($(stat -c %s "$tarfile" 2>/dev/null || stat -f %z "$tarfile") bytes)"

tool="${APPIMAGETOOL:-}"
if [ -z "$tool" ] && command -v appimagetool > /dev/null 2>&1; then
  tool="$(command -v appimagetool)"
fi
appimage="$dist/Editroom-$version-$arch.AppImage"
rm -f "$appimage" || exit 1
if [ -n "$tool" ]; then
  if [ ! -x "$tool" ]; then
    echo "package-linux: FAILED: appimagetool is not executable: $tool" >&2
    exit 1
  fi
  if [ -z "${APPIMAGETOOL_SHA256:-}" ]; then
    echo "package-linux: FAILED: APPIMAGETOOL_SHA256 is required to run appimagetool ($tool); refusing to run an unverified tool" >&2
    exit 1
  fi
  expected_tool_sha256="$(printf '%s' "$APPIMAGETOOL_SHA256" | tr 'A-F' 'a-f')"
  case "$expected_tool_sha256" in
    ''|*[!0-9a-f]*)
      echo "package-linux: FAILED: APPIMAGETOOL_SHA256 is not a hex SHA-256: $APPIMAGETOOL_SHA256" >&2
      exit 1
      ;;
  esac
  if [ "${#expected_tool_sha256}" -ne 64 ]; then
    echo "package-linux: FAILED: APPIMAGETOOL_SHA256 must be 64 hex characters (got ${#expected_tool_sha256}): $APPIMAGETOOL_SHA256" >&2
    exit 1
  fi
  tool_sha256="$(file_sha256 "$tool" 2>/dev/null || true)"
  case "$tool_sha256" in
    ''|*[!0-9a-f]*)
      echo "package-linux: FAILED: cannot hash appimagetool: $tool" >&2
      exit 1
      ;;
  esac
  echo "package-linux: appimagetool $tool (sha256 $tool_sha256)"
  if [ "$tool_sha256" != "$expected_tool_sha256" ]; then
    echo "package-linux: FAILED: appimagetool sha256 mismatch: expected $expected_tool_sha256, got $tool_sha256" >&2
    exit 1
  fi
  ARCH="$arch" "$tool" "$appdir" "$appimage"
  status=$?
  if [ "$status" -ne 0 ]; then
    rm -f "$appimage"
    echo "package-linux: FAILED: appimagetool exited $status; removed any partial AppImage" >&2
    exit "$status"
  fi
  if [ ! -s "$appimage" ]; then
    rm -f "$appimage"
    echo "package-linux: FAILED: appimagetool produced no output at $appimage" >&2
    exit 1
  fi
  appimage_magic="$(od -An -tx1 -N4 "$appimage" 2>/dev/null | tr -d ' \n')"
  if [ "$appimage_magic" != "7f454c46" ]; then
    rm -f "$appimage"
    echo "package-linux: FAILED: AppImage is not an ELF file (magic: ${appimage_magic:-none})" >&2
    exit 1
  fi
  appimage_size="$(stat -c %s "$appimage" 2>/dev/null || stat -f %z "$appimage" 2>/dev/null || true)"
  case "$appimage_size" in
    ''|*[!0-9]*)
      rm -f "$appimage"
      echo "package-linux: FAILED: cannot read a numeric AppImage size (${appimage_size:-none})" >&2
      exit 1
      ;;
  esac
  appdir_kb="$(du -sk "$appdir" 2>/dev/null | awk '{print $1}')"
  case "$appdir_kb" in
    ''|*[!0-9]*)
      rm -f "$appimage"
      echo "package-linux: FAILED: cannot measure the AppDir size (${appdir_kb:-none})" >&2
      exit 1
      ;;
  esac
  appdir_bytes=$((appdir_kb * 1024))
  if [ "$appimage_size" -lt 1048576 ] || [ "$appimage_size" -gt $((appdir_bytes * 2)) ]; then
    rm -f "$appimage"
    echo "package-linux: FAILED: AppImage size $appimage_size bytes is not plausible for an AppDir of $appdir_bytes bytes" >&2
    exit 1
  fi
  appimage_sha256="$(file_sha256 "$appimage" 2>/dev/null || true)"
  case "$appimage_sha256" in
    ''|*[!0-9a-f]*)
      rm -f "$appimage"
      echo "package-linux: FAILED: cannot hash the AppImage: $appimage" >&2
      exit 1
      ;;
  esac
  if [ "${#appimage_sha256}" -ne 64 ]; then
    rm -f "$appimage"
    echo "package-linux: FAILED: AppImage sha256 is not 64 hex characters (${#appimage_sha256}): $appimage" >&2
    exit 1
  fi
  echo "package-linux: AppImage $appimage ($appimage_size bytes, sha256 $appimage_sha256, ELF ok)"
  if [ "${SKIP_VERIFY:-0}" != "1" ]; then
    # Functional check of the AppImage itself (no FUSE needed; runtime flag
    # --appimage-extract-and-run is verified in docs/PLATFORM.md §3.2).
    ai_verify_dir="$dist/verify-appimage"
    rm -rf "$ai_verify_dir"
    mkdir -p "$ai_verify_dir" || exit 1
    (
      cd "$ai_verify_dir" || exit 1
      env -u LD_LIBRARY_PATH EDITROOM_SETTINGS_PATH="$ai_verify_dir/settings.json" \
        "$appimage" --appimage-extract-and-run --new --import "$dist/verify/clip.mp4" --append \
        --export "$ai_verify_dir/out.mp4" > "$ai_verify_dir/stdout.txt" 2> "$ai_verify_dir/export.log"
    )
    ai_rc=$?
    if [ "$ai_rc" -ne 0 ] || [ ! -s "$ai_verify_dir/out.mp4" ] || [ -s "$ai_verify_dir/stdout.txt" ]; then
      rm -f "$appimage"
      echo "package-linux: FAILED: AppImage --appimage-extract-and-run export failed (exit $ai_rc; log $ai_verify_dir/export.log)" >&2
      tail -5 "$ai_verify_dir/export.log" >&2
      exit 1
    fi
    rm -rf "$ai_verify_dir/squashfs-root"
    echo "package-linux: verify: AppImage --appimage-extract-and-run headless export OK"
  fi
else
  echo "package-linux: appimagetool not found; AppDir and tar.gz are ready."
  echo "  Verified pinned aarch64 tool (AppImageKit continuous release asset, 2023-03-08):"
  echo "  https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-aarch64.AppImage"
  echo "  Check its SHA-256 (see docs/PLATFORM.md §3.2), then run:"
  echo "  APPIMAGETOOL=/path/to/appimagetool-aarch64.AppImage APPIMAGETOOL_SHA256=<sha> ARCH=$arch scripts/package-linux.sh"
  if [ "${REQUIRE_APPIMAGE:-0}" = "1" ]; then
    echo "package-linux: REQUIRE_APPIMAGE=1 but appimagetool is missing"
    exit 1
  fi
fi
exit 0
