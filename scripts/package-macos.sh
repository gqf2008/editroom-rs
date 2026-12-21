#!/usr/bin/env bash
# Builds a release `editroom-app` and wraps it in an `Editroom.app` bundle and
# an ad-hoc-signed DMG on the external target disk.
#
#   scripts/package-macos.sh
#   CARGO_JOBS=2 scripts/package-macos.sh
#
# Outputs (under $CARGO_TARGET_DIR/dist, i.e. off the checkout):
#   Editroom.app/
#   Editroom-<version>-macos-<arch>.dmg
#
# What this is and is not:
# - The binary is linked against the system FFmpeg found by pkg-config at
#   build time (Homebrew on the dev machine). The DMG is a local packaging
#   smoke artifact, NOT a distributable release: a release has to carry an
#   LGPL-only FFmpeg build (AGENTS.md §11, ARCHITECTURE.md §8).
# - The signature is ad-hoc (`codesign -s -`), not notarized.
# - The app icon (Editroom AppIcon, MIT; crates/editroom-app/assets/app-icon/)
#   is built into Contents/Resources/AppIcon.icns with `iconutil -c icns`
#   from the checked-in AppIcon.appiconset and referenced by
#   CFBundleIconFile in Info.plist.
#
# Exit code is the script's own (no pipes on cargo/hdiutil/codesign).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-4}"

if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  echo "package-macos: CARGO_TARGET_DIR is not set and target-dir.sh could not derive one" >&2
  exit 1
fi
case "$CARGO_TARGET_DIR" in
  /Volumes/DataExt/*) ;;
  *) echo "package-macos: CARGO_TARGET_DIR=$CARGO_TARGET_DIR is not on the external disk" >&2 ;;
esac

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
if [ -z "$version" ]; then
  echo "package-macos: cannot read the workspace version from Cargo.toml" >&2
  exit 1
fi
arch="$(uname -m)"

echo "package-macos: building editroom-app release (jobs=$jobs, target=$CARGO_TARGET_DIR)"
cargo build --release -p editroom-app -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-macos: cargo build failed (exit $status)"
  exit "$status"
fi

bin="$CARGO_TARGET_DIR/release/editroom-app"
if [ ! -x "$bin" ]; then
  echo "package-macos: missing release binary at $bin"
  exit 1
fi

dist="$CARGO_TARGET_DIR/dist"
app="$dist/Editroom.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/editroom-app"
chmod 755 "$app/Contents/MacOS/editroom-app"

# AppIcon.icns from the checked-in AppIcon.appiconset (iconutil wants the 1x
# entries named icon_<size>.png; the asset catalog spells them @1x).
iconset_src="$repo/crates/editroom-app/assets/app-icon/AppIcon.appiconset"
iconset="$dist/AppIcon.iconset"
rm -rf "$iconset"
mkdir -p "$iconset"
for size in 16x16 32x32 128x128 256x256 512x512; do
  cp "$iconset_src/icon_${size}@1x.png" "$iconset/icon_${size}.png" || { echo "package-macos: missing icon $iconset_src/icon_${size}@1x.png" >&2; rm -rf "$iconset"; exit 1; }
  cp "$iconset_src/icon_${size}@2x.png" "$iconset/icon_${size}@2x.png" || { echo "package-macos: missing icon $iconset_src/icon_${size}@2x.png" >&2; rm -rf "$iconset"; exit 1; }
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"
status=$?
rm -rf "$iconset"
if [ "$status" -ne 0 ] || [ ! -s "$app/Contents/Resources/AppIcon.icns" ]; then
  echo "package-macos: iconutil failed to build AppIcon.icns (exit $status)"
  exit 1
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>editroom-app</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>io.editroomrs.Editroom</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Editroom</string>
  <key>CFBundleDisplayName</key>
  <string>Editroom</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${version}</string>
  <key>CFBundleVersion</key>
  <string>${version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST
printf 'APPL????' > "$app/Contents/PkgInfo"

codesign --force --sign - "$app"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-macos: codesign failed (exit $status)"
  exit "$status"
fi
codesign --verify --deep --strict --verbose=2 "$app"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-macos: codesign verification failed (exit $status)"
  exit "$status"
fi

stage="$dist/dmg-stage"
rm -rf "$stage"
mkdir -p "$stage"
cp -R "$app" "$stage/Editroom.app"
ln -s /Applications "$stage/Applications"

dmg="$dist/Editroom-$version-macos-$arch.dmg"
rm -f "$dmg"
hdiutil create -volname "Editroom $version" -srcfolder "$stage" -ov -format UDZO "$dmg"
status=$?
rm -rf "$stage"
if [ "$status" -ne 0 ]; then
  echo "package-macos: hdiutil create failed (exit $status)"
  exit "$status"
fi

bytes="$(stat -f %z "$dmg")"
sha="$(shasum -a 256 "$dmg" | cut -d' ' -f1)"
echo "package-macos: app  $app ($(du -sh "$app" | cut -f1))"
echo "package-macos: dmg  $dmg ($bytes bytes, $(du -h "$dmg" | cut -f1))"
echo "package-macos: sha256 $sha"
exit 0
