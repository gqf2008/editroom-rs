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
#
# Outputs under $CARGO_TARGET_DIR/dist:
#   Editroom-<version>-<arch>.AppDir/          AppRun, editroom-app.desktop,
#                                              editroom-app.png, usr/bin, usr/lib
#   Editroom-<version>-linux-<arch>.tar.gz     the AppDir archived
#   Editroom-<version>-<arch>.AppImage         when appimagetool runs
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
# - The icon is a generated placeholder (no asset is checked in yet).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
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

# Bundle non-system shared libraries next to the binary.
ldd "$bin" > "$dist/ldd-$arch.txt" 2>&1
status=$?
if [ "$status" -eq 0 ]; then
  while IFS= read -r line; do
    lib="$(printf '%s\n' "$line" | awk '{ if ($2 == "=>") print $3; else if ($1 ~ /^\//) print $1 }')"
    [ -n "$lib" ] || continue
    case "$lib" in
      /lib/* | /usr/lib/* | /lib64/* | /usr/lib64/*) ;;
      *)
        if [ -f "$lib" ]; then
          cp -L "$lib" "$appdir/usr/lib/"
          echo "package-linux: bundled $(basename "$lib")"
        fi
        ;;
    esac
  done < "$dist/ldd-$arch.txt"
else
  echo "package-linux: warning: ldd failed (exit $status); no extra libraries bundled" >&2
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
exit 0
