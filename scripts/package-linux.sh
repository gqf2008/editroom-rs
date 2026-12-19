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
#   APPIMAGETOOL   path to appimagetool (default: `appimagetool` on PATH)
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
#   SKIP_VERIFY=1  skip the post-package verification (step 6)
#
# Outputs under $CARGO_TARGET_DIR/dist:
#   Editroom-<version>-<arch>.AppDir/          AppRun, editroom-app.desktop,
#                                              editroom-app.png, usr/bin, usr/lib
#   Editroom-<version>-linux-<arch>.tar.gz     the AppDir archived
#   Editroom-<version>-<arch>.AppImage         when appimagetool runs
#   ldd-<arch>.txt, ldd-bundled-<arch>.txt     library resolution records
#
# Notes:
# - A Linux build needs the FFmpeg development packages (libavcodec-dev,
#   libavformat-dev, libavutil-dev, libswscale-dev, libswresample-dev) and the
#   GPUI window libraries (libxkbcommon-dev, libwayland-dev, libxkbcommon-x11-dev,
#   plus the X11 dev packages). See docs/PLATFORM.md.
# - Shared libraries the binary links outside the standard system prefixes
#   (e.g. a non-system FFmpeg) are copied into usr/lib and AppRun adds
#   usr/lib to LD_LIBRARY_PATH. For redistribution that FFmpeg must be an
#   LGPL build (ARCHITECTURE.md §8); a GPL build must not be bundled.
#   The GPL/nonfree guard below covers the bundled ffmpeg CLI (by its
#   `-version` configuration line, failing closed when the line is
#   missing); the shared libraries copied from the FFmpeg prefix by ldd
#   are NOT license-checked here — build against an LGPL-only prefix.
# - Verification (step 6, skipped with SKIP_VERIFY=1):
#     1. no unresolved shared library in the bundled binary or CLI
#        (`ldd` with the AppDir's usr/lib, no "not found");
#     2. headless export through AppRun (`--new --import <clip> --append
#        --export <mp4>`) producing a video stream;
#     3. when `xvfb-run` + x11-utils (xwininfo) + imagemagick (import) +
#        an ffmpeg CLI are present: the packaged window opens under Xvfb and
#        the X root grab is non-blank (scripts/lib/x11-capture.sh — gpui
#        0.3.0 cannot read a frame back on Linux).
# - The icon is a generated placeholder (no asset is checked in yet).

set -uo pipefail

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

bin="$CARGO_TARGET_DIR/release/editroom-app"
if [ ! -x "$bin" ]; then
  echo "package-linux: missing release binary at $bin"
  exit 1
fi

dist="$CARGO_TARGET_DIR/dist"
appdir="$dist/Editroom-$version-$arch.AppDir"
rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/lib"
cp "$bin" "$appdir/usr/bin/editroom-app"
chmod 755 "$appdir/usr/bin/editroom-app"

# Bundles the non-system shared libraries `ldd_file` lists (the output of
# `ldd` on `binary`) into the AppDir's usr/lib. Prints the source folder of
# libavcodec on the last line when one was bundled (the FFmpeg prefix).
bundle_libs() { # bundle_libs <ldd_file>
  local ldd_file="$1" line lib ffmpeg_dir=""
  while IFS= read -r line; do
    lib="$(printf '%s\n' "$line" | awk '{ if ($2 == "=>") print $3; else if ($1 ~ /^\//) print $1 }')"
    [ -n "$lib" ] || continue
    case "$lib" in
      /lib/* | /usr/lib/* | /lib64/* | /usr/lib64/*) ;;
      *)
        if [ -f "$lib" ]; then
          cp -L "$lib" "$appdir/usr/lib/"
          echo "package-linux: bundled $(basename "$lib")"
          case "$(basename "$lib")" in
            libavcodec.so*) ffmpeg_dir="$(dirname "$lib")" ;;
          esac
        fi
        ;;
    esac
  done < "$ldd_file"
  printf '%s\n' "$ffmpeg_dir"
}

# Bundle non-system shared libraries next to the binary.
ldd "$bin" > "$dist/ldd-$arch.txt" 2>&1
status=$?
ffmpeg_lib_dir=""
if [ "$status" -eq 0 ]; then
  ffmpeg_lib_dir="$(bundle_libs "$dist/ldd-$arch.txt" | tail -1)"
else
  echo "package-linux: warning: ldd failed (exit $status); no extra libraries bundled" >&2
fi

# Bundle an LGPL-only ffmpeg/ffprobe CLI next to the binary: locate_ffmpeg()
# looks next to the executable first, and a clean machine has no system
# ffmpeg. A GPL/nonfree build is refused (ARCHITECTURE.md §8).
cli_prefix="${FFMPEG_CLI_PREFIX:-}"
if [ -z "$cli_prefix" ] && [ -n "$ffmpeg_lib_dir" ]; then
  cli_prefix="$(dirname "$ffmpeg_lib_dir")"
fi
if [ -n "$cli_prefix" ] && [ -x "$cli_prefix/bin/ffmpeg" ]; then
  cli_config="$("$cli_prefix/bin/ffmpeg" -hide_banner -version 2>/dev/null | sed -n 's/^ *configuration: //p')"
  if [ -z "$cli_config" ]; then
    # Fail closed: an ffmpeg that does not run (missing libs, wrong arch)
    # or prints no configuration line is not proven LGPL — do not bundle it.
    echo "package-linux: warning: cannot read the configuration line of $cli_prefix/bin/ffmpeg (not runnable?); ffmpeg/ffprobe NOT bundled (GPL check fails closed)" >&2
  else
    case "$cli_config" in
      *--enable-gpl* | *--enable-nonfree*)
        echo "package-linux: warning: $cli_prefix/bin/ffmpeg is a GPL/nonfree build; ffmpeg/ffprobe NOT bundled" >&2
        ;;
      *)
        cp "$cli_prefix/bin/ffmpeg" "$appdir/usr/bin/ffmpeg"
        chmod 755 "$appdir/usr/bin/ffmpeg"
        if [ -x "$cli_prefix/bin/ffprobe" ]; then
          cp "$cli_prefix/bin/ffprobe" "$appdir/usr/bin/ffprobe"
          chmod 755 "$appdir/usr/bin/ffprobe"
        else
          echo "package-linux: warning: $cli_prefix/bin/ffprobe is missing; the package has ffmpeg but no ffprobe (probing and export need one next to ffmpeg or on PATH)" >&2
        fi
        # The CLI links more of FFmpeg than the app (libavfilter, libavdevice):
        # bundle its non-system libraries into the same usr/lib.
        ldd "$appdir/usr/bin/ffmpeg" > "$dist/ldd-cli-$arch.txt" 2>&1 || true
        if grep -q 'libavcodec' "$dist/ldd-cli-$arch.txt" 2> /dev/null; then
          bundle_libs "$dist/ldd-cli-$arch.txt" > /dev/null
        fi
        echo "package-linux: bundled ffmpeg CLI from $cli_prefix/bin (LGPL)"
        ;;
    esac
  fi
elif [ -n "$cli_prefix" ]; then
  echo "package-linux: warning: no ffmpeg CLI at $cli_prefix/bin/ffmpeg; the package has none" >&2
fi
if [ -z "$cli_prefix" ]; then
  echo "package-linux: warning: the linked FFmpeg is in a system prefix; no ffmpeg CLI bundled (a clean machine needs ffmpeg/ffprobe on PATH)" >&2
fi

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

if command -v python3 > /dev/null 2>&1; then
  python3 -I - "$appdir/editroom-app.png" <<'PY'
import struct, sys, zlib

size = 256
rows = []
for y in range(size):
    row = bytearray([0])
    for x in range(size):
        r = 24 + (x * 180) // size
        g = 36 + (y * 150) // size
        b = 84 + ((x + y) * 110) // (2 * size)
        row += bytes((r, g, b, 255))
    rows.append(bytes(row))
raw = b"".join(rows)

def chunk(tag, data):
    return (
        struct.pack(">I", len(data))
        + tag
        + data
        + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    )

png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(raw, 9))
    + chunk(b"IEND", b"")
)
with open(sys.argv[1], "wb") as handle:
    handle.write(png)
PY
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "package-linux: icon generation failed (exit $status)" >&2
    exit "$status"
  fi
fi

cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
LD_LIBRARY_PATH="$here/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export LD_LIBRARY_PATH
exec "$here/usr/bin/editroom-app" "$@"
APPRUN
chmod 755 "$appdir/AppRun"

tarfile="$dist/Editroom-$version-linux-$arch.tar.gz"
tar -C "$dist" -czf "$tarfile" "$(basename "$appdir")"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-linux: tar failed (exit $status)"
  exit "$status"
fi
echo "package-linux: appdir $appdir"
echo "package-linux: tar    $tarfile ($(stat -c %s "$tarfile" 2>/dev/null || stat -f %z "$tarfile") bytes)"

tool="${APPIMAGETOOL:-}"
if [ -z "$tool" ] && command -v appimagetool > /dev/null 2>&1; then
  tool="$(command -v appimagetool)"
fi
if [ -n "$tool" ]; then
  appimage="$dist/Editroom-$version-$arch.AppImage"
  rm -f "$appimage"
  ARCH="$arch" "$tool" "$appdir" "$appimage"
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "package-linux: appimagetool failed (exit $status)"
    exit "$status"
  fi
  echo "package-linux: AppImage $appimage ($(stat -c %s "$appimage" 2>/dev/null || stat -f %z "$appimage") bytes)"
else
  echo "package-linux: appimagetool not found; AppDir and tar.gz are ready."
  echo "  To build the AppImage, get appimagetool for $arch from the AppImageKit releases"
  echo "  and run: ARCH=$arch appimagetool \"$appdir\" \"$dist/Editroom-$version-$arch.AppImage\""
  if [ "${REQUIRE_APPIMAGE:-0}" = "1" ]; then
    echo "package-linux: REQUIRE_APPIMAGE=1 but appimagetool is missing"
    exit 1
  fi
fi

# 6. Verify the package itself (the AppDir, which the tar/AppImage wrap).
verify_fail=0
if [ "${SKIP_VERIFY:-0}" != "1" ]; then
  # 6a. No unresolved shared library for the bundled binary or CLI.
  verify_dir="$dist/verify"
  rm -rf "$verify_dir"
  mkdir -p "$verify_dir"
  for bundled in "$appdir/usr/bin/editroom-app" "$appdir/usr/bin/ffmpeg"; do
    [ -f "$bundled" ] || continue
    ldd_out="$verify_dir/ldd-$(basename "$bundled").txt"
    LD_LIBRARY_PATH="$appdir/usr/lib" ldd "$bundled" > "$ldd_out" 2>&1
    missing="$(grep -F 'not found' "$ldd_out" || true)"
    if [ -n "$missing" ]; then
      echo "package-linux: verify FAILED: $(basename "$bundled") has unresolved libraries:" >&2
      printf '%s\n' "$missing" >&2
      verify_fail=1
    else
      echo "package-linux: verify: ldd $(basename "$bundled") -> no missing libraries"
    fi
  done

  # 6b. Headless export through AppRun (no display needed).
  verify_ffmpeg="$(command -v ffmpeg || true)"
  # ffprobe from the same folder as the ffmpeg CLI, else the AppDir's own,
  # else PATH (not the host's unrelated ffprobe when the fixture CLI has one).
  verify_ffprobe=""
  if [ -n "$verify_ffmpeg" ] && [ -x "$(dirname "$verify_ffmpeg")/ffprobe" ]; then
    verify_ffprobe="$(dirname "$verify_ffmpeg")/ffprobe"
  elif [ -x "$appdir/usr/bin/ffprobe" ]; then
    verify_ffprobe="$appdir/usr/bin/ffprobe"
  elif command -v ffprobe > /dev/null 2>&1; then
    verify_ffprobe="$(command -v ffprobe)"
  fi
  if [ -z "$verify_ffmpeg" ]; then
    echo "package-linux: verify: SKIPPED headless export (no ffmpeg CLI on PATH to build the fixture)"
  else
    clip="$verify_dir/clip.mp4"
    "$verify_ffmpeg" -y -hide_banner -loglevel error \
      -f lavfi -i "testsrc2=size=320x180:rate=30" -t 2 -c:v libx264 -pix_fmt yuv420p -g 30 \
      "$clip" || { echo "package-linux: verify FAILED: cannot build the fixture clip" >&2; verify_fail=1; }
    if [ -f "$clip" ]; then
      out_mp4="$verify_dir/out.mp4"
      rm -f "$out_mp4"
      ( cd "$verify_dir" && EDITROOM_SETTINGS_PATH="$verify_dir/settings.json" \
          "$appdir/AppRun" --new --import "$clip" --append --export "$out_mp4" ) \
        > "$verify_dir/export.log" 2>&1
      export_rc=$?
      echo "package-linux: verify: AppRun headless export exit $export_rc (log $verify_dir/export.log)"
      if [ "$export_rc" -ne 0 ] || [ ! -s "$out_mp4" ]; then
        echo "package-linux: verify FAILED: headless export through AppRun (exit $export_rc)" >&2
        tail -5 "$verify_dir/export.log" >&2
        verify_fail=1
      elif [ -z "$verify_ffprobe" ]; then
        echo "package-linux: verify FAILED: no ffprobe to check the exported file (not next to $verify_ffmpeg, not in the AppDir, not on PATH)" >&2
        verify_fail=1
      else
        probe_out="$("$verify_ffprobe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height -of csv=p=0 "$out_mp4" 2> /dev/null || true)"
        echo "package-linux: verify: exported video stream ${probe_out:-<none>} ($(stat -c %s "$out_mp4" 2> /dev/null || echo 0) bytes, ffprobe $verify_ffprobe)"
        if [ -z "$probe_out" ]; then
          echo "package-linux: verify FAILED: the exported file has no video stream" >&2
          verify_fail=1
        fi
      fi
    fi
  fi

  # 6c. The packaged window opens under Xvfb and the grab is non-blank.
  if [ -n "$(command -v xvfb-run || true)" ] && [ -n "$(command -v import || true)" ] \
      && [ -n "$(command -v xwininfo || true)" ] && [ -n "$verify_ffmpeg" ] && [ -f "$verify_dir/clip.mp4" ]; then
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
    ymax="$(x11_ymax "$gui_png" 2>/dev/null || true)"
    if [ "$gui_rc" -eq 0 ] && [ -s "$gui_png" ] && x11_nonblank "${ymax:-}"; then
      echo "package-linux: verify: packaged window opened and painted under Xvfb (X root grab YMAX=$ymax)"
    else
      echo "package-linux: verify FAILED: packaged window did not paint under Xvfb (import rc=$gui_rc YMAX=${ymax:-?}; log $gui_log)" >&2
      verify_fail=1
    fi
  else
    echo "package-linux: verify: SKIPPED packaged-window check (needs xvfb-run, xwininfo, import, an ffmpeg CLI)"
  fi
fi
if [ "$verify_fail" -ne 0 ]; then
  echo "package-linux: FAILED (verification; the package is in $dist)"
  exit 1
fi
exit 0
