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
#                                              editroom-app.png, usr/bin, usr/lib,
#                                              usr/share/icons/hicolor/256x256/apps/
#   Editroom-<version>-linux-<arch>.tar.gz     the AppDir archived
#   Editroom-<version>-<arch>.AppImage         when appimagetool runs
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
#   x264/x265/libxvid/libvmaf are rejected by soname as well as by the CLI
#   configuration guard.
#   The GPL/nonfree guard below covers the bundled ffmpeg CLI (by its
#   `-version` configuration line, failing closed when the line is
#   missing); the shared libraries copied from the FFmpeg prefix by ldd
#   are NOT license-checked here — build against an LGPL-only prefix.
# - Verification (step 6, skipped with SKIP_VERIFY=1):
#     1. no unresolved shared library in the bundled binary or CLIs, and
#        every non-base-system library resolves inside the AppDir (`ldd`
#        with the AppDir's usr/lib);
#     2. headless export through AppRun (`--new --import <clip> --append
#        --export <mp4>`) producing a video stream;
#     3. when `xvfb-run` + x11-utils (xwininfo) + imagemagick (import) +
#        an ffmpeg CLI are present: the packaged window opens under Xvfb and
#        the X root grab is non-blank (scripts/lib/x11-capture.sh — gpui
#        0.3.0 cannot read a frame back on Linux).
# - The icon is the bundled Editroom AppIcon (MIT;
#   crates/editroom-app/assets/app-icon/): the 256 px PNG is installed as
#   the AppDir root editroom-app.png and as
#   usr/share/icons/hicolor/256x256/apps/editroom-app.png for the .desktop
#   entry's Icon=editroom-app.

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

# Only these base-system libraries remain external. In particular, do not
# exclude everything under /lib or /usr/lib: Ubuntu installs libopenh264 there,
# and a machine without FFmpeg development packages does not necessarily have
# it. Versioned loader spellings cover aarch64 and x86_64.
trusted_system_library() { # trusted_system_library <soname>
  case "$1" in
    ld-linux*.so* | ld64.so* | \
      libc.so.* | libm.so.* | libpthread.so.* | libdl.so.* | librt.so.* | \
      libgcc_s.so.* | libstdc++.so.* | libresolv.so.* | libnsl.so.* | \
      libutil.so.* | libanl.so.* | libatomic.so.* | libBrokenLocale.so.* | \
      libthread_db.so.*)
      return 0
      ;;
    *) return 1 ;;
  esac
}

forbidden_codec_library() { # forbidden_codec_library <soname>
  case "$1" in
    libx264.so* | libx265.so* | libxvidcore.so* | libvmaf.so*) return 0 ;;
    *) return 1 ;;
  esac
}

ldd_library_path() { # ldd_library_path <one ldd line>
  printf '%s\n' "$1" | awk '{ if ($2 == "=>") print $3; else if ($1 ~ /^\//) print $1 }'
}

bundle_manifest="$dist/bundled-libraries-$arch.txt"
ffmpeg_bundle_prefix=""
: > "$bundle_manifest"
: > "$dist/ldd-$arch.txt"

# Copy every non-base-system library named by an ldd file. A destination
# collision with different bytes is an error, not something to overwrite.
bundle_libs() { # bundle_libs <ldd_file> <label>
  local ldd_file="$1" label="$2" line lib name dest
  while IFS= read -r line; do
    lib="$(ldd_library_path "$line")"
    [ -n "$lib" ] || continue
    name="$(basename "$lib")"
    if trusted_system_library "$name"; then
      continue
    fi
    if forbidden_codec_library "$name"; then
      echo "package-linux: FAILED: $label resolves forbidden GPL codec library $lib" >&2
      return 1
    fi
    # The LGPL CLI prefix carries the same FFmpeg ABI plus OpenH264. Use its
    # libraries for the app too, rather than mixing two same-soname builds.
    if [ -n "$ffmpeg_bundle_prefix" ]; then
      case "$name" in
        libav*.so* | libsw*.so*)
          if [ -f "$ffmpeg_bundle_prefix/lib/$name" ]; then
            lib="$ffmpeg_bundle_prefix/lib/$name"
          fi
          ;;
      esac
    fi
    if [ ! -f "$lib" ]; then
      echo "package-linux: FAILED: $label library does not exist: $lib" >&2
      return 1
    fi
    dest="$appdir/usr/lib/$name"
    if [ -f "$dest" ]; then
      if ! cmp -s "$lib" "$dest"; then
        echo "package-linux: FAILED: different libraries want the same usr/lib/$name ($lib)" >&2
        return 1
      fi
      continue
    fi
    cp -L "$lib" "$dest" || return 1
    printf '%s\t%s\t%s\n' "$name" "$lib" "$label" >> "$bundle_manifest"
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
ffmpeg_lib_dir="$(awk '$1 ~ /^libavcodec\.so/ && $2 == "=>" { print $3; exit }' "$dist/ldd-editroom-app-$arch.txt")"
if [ -n "$ffmpeg_lib_dir" ]; then
  ffmpeg_lib_dir="$(dirname "$ffmpeg_lib_dir")"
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
        ffmpeg_bundle_prefix="$cli_prefix"
        cp "$cli_prefix/bin/ffmpeg" "$appdir/usr/bin/ffmpeg"
        chmod 755 "$appdir/usr/bin/ffmpeg"
        if [ -x "$cli_prefix/bin/ffprobe" ]; then
          cp "$cli_prefix/bin/ffprobe" "$appdir/usr/bin/ffprobe"
          chmod 755 "$appdir/usr/bin/ffprobe"
        else
          echo "package-linux: warning: $cli_prefix/bin/ffprobe is missing; the package has ffmpeg but no ffprobe (probing and export need one next to ffmpeg or on PATH)" >&2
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

bundle_libs "$dist/ldd-editroom-app-$arch.txt" editroom-app || exit 1

# The CLI links more of FFmpeg than the app (libavfilter/libavdevice) and can
# use system-prefix OpenH264. Record both CLIs independently before scanning
# the closure of all copied libraries.
for cli in ffmpeg ffprobe; do
  if [ -f "$appdir/usr/bin/$cli" ]; then
    record_and_bundle "$appdir/usr/bin/$cli" "$cli" || exit 1
  fi
done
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
      lib="$(ldd_library_path "$line")"
      [ -n "$lib" ] || continue
      if trusted_system_library "$(basename "$lib")"; then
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
