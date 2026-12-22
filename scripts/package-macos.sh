#!/usr/bin/env bash
# Builds a self-contained Editroom.app and DMG on the external target disk.
# The app carries an LGPL-only FFmpeg, ffmpeg/ffprobe and every non-system
# dylib they need. No Homebrew installation or shell setup is needed at run
# time. This script DOES NOT notarize or upload anything.
#
#   scripts/package-macos.sh --ffmpeg-prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64
#   CARGO_JOBS=3 scripts/package-macos.sh --ffmpeg-prefix <prefix> \
#     --sign-identity 'Developer ID Application: …' --verify-media /path/to/clip.mp4
#
# Options (command-line form is preferred for build configuration):
#   --ffmpeg-prefix DIR  prefix made by scripts/build-ffmpeg-lgpl.sh (required;
#                        FFMPEG_PREFIX is the environment-variable fallback)
#   --sign-identity ID   Developer ID identity for hardened-runtime signatures
#                        with secure timestamps (CODESIGN_IDENTITY is the
#                        fallback; default ad-hoc). If this signing fails the
#                        whole bundle is safely re-signed ad-hoc and the result
#                        is reported as ad-hoc, never as Developer ID signed.
#   --verify-media FILE  run the packaged app in `env -i` with a temporary HOME,
#                        import+append+export this fixture, require empty stdout,
#                        and probe the result with the bundled ffprobe
#   --selftest           exercise missing/empty option-value guards (no build)
#
# Outputs under $CARGO_TARGET_DIR/dist:
#   Editroom.app/
#   Editroom-<version>-macos-<arch>.dmg
#   otool-bundle.txt, rpath-bundle.txt, minos-bundle.txt,
#   ffmpeg-buildconf.txt, codesign-verify.txt, signature-mode.txt and
#   optional verify-clean/
#
# locate_ffmpeg() checks the program's own directory first, so ffmpeg and
# ffprobe live in Contents/MacOS. All FFmpeg and OpenH264 dylibs live in
# Contents/Frameworks and are referenced only as @rpath/<basename>. Both the
# app and CLIs have LC_RPATH=@executable_path/../Frameworks; bundled dylibs
# have LC_RPATH=@loader_path. System frameworks and /usr/lib libraries remain
# external, as provided by macOS.
#
# LGPL notices and corresponding-source URLs come from the FFmpeg prefix's
# share/doc/ffmpeg directory. The editroom-rs and AppIcon MIT licenses are
# mandatory too. Every Mach-O must have minos=13.0, matching Info.plist.
# All resources are verified before signing. No notarytool
# submission, stapling, tag, push or release is performed.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory from this repo.
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-4}"
deployment_target="13.0"
ffmpeg_prefix="${FFMPEG_PREFIX:-}"
sign_identity="${CODESIGN_IDENTITY:--}"
verify_media=""

usage() {
  sed -n '2,/^$/p' "$0"
}
selftest() {
  local option
  for option in --ffmpeg-prefix --sign-identity --verify-media; do
    "$0" "$option" > /dev/null 2>&1
    if [ "$?" -ne 2 ]; then
      echo "package-macos: selftest failed: $option without a value" >&2
      return 1
    fi
    "$0" "$option" "" > /dev/null 2>&1
    if [ "$?" -ne 2 ]; then
      echo "package-macos: selftest failed: $option with an empty value" >&2
      return 1
    fi
  done
  echo "package-macos: option selftest OK"
}
while [ "$#" -gt 0 ]; do
  case "$1" in
    --ffmpeg-prefix | --sign-identity | --verify-media)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        echo "package-macos: $1 requires a non-empty value" >&2
        usage >&2
        exit 2
      fi
      case "$1" in
        --ffmpeg-prefix) ffmpeg_prefix="$2" ;;
        --sign-identity) sign_identity="$2" ;;
        --verify-media) verify_media="$2" ;;
      esac
      shift 2
      ;;
    --selftest) selftest; exit $? ;;
    -h|--help) usage; exit 0 ;;
    *) echo "package-macos: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ -z "$ffmpeg_prefix" ] || [ ! -d "$ffmpeg_prefix" ]; then
  echo "package-macos: --ffmpeg-prefix must name a built LGPL FFmpeg prefix" >&2
  echo "package-macos: build one with scripts/build-ffmpeg-lgpl.sh --prefix <external-prefix>" >&2
  exit 2
fi
ffmpeg_prefix="$(cd "$ffmpeg_prefix" && pwd -P)"
for required in bin/ffmpeg bin/ffprobe lib/pkgconfig/libavutil.pc \
  share/doc/ffmpeg/COPYING.LGPLv2.1 share/doc/ffmpeg/COPYING.LGPLv3 \
  share/doc/ffmpeg/LICENSE.md share/doc/ffmpeg/FFmpeg-NOTICE.txt \
  share/doc/ffmpeg/OpenH264-LICENSE.txt; do
  if [ ! -e "$ffmpeg_prefix/$required" ]; then
    echo "package-macos: incomplete FFmpeg prefix: missing $ffmpeg_prefix/$required" >&2
    exit 1
  fi
done
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  echo "package-macos: CARGO_TARGET_DIR is not set and target-dir.sh could not derive one" >&2
  exit 1
fi
case "$CARGO_TARGET_DIR" in
  /Volumes/DataExt/*) ;;
  *) echo "package-macos: CARGO_TARGET_DIR=$CARGO_TARGET_DIR is not on the external disk" >&2; exit 1 ;;
esac

cli_config="$("$ffmpeg_prefix/bin/ffmpeg" -hide_banner -version 2>/dev/null | sed -n 's/^ *configuration: //p')"
if [ -z "$cli_config" ]; then
  echo "package-macos: cannot read the FFmpeg configuration (GPL check fails closed)" >&2
  exit 1
fi
case "$cli_config" in
  *--enable-gpl* | *--enable-nonfree* | *--enable-version3* | \
  *--enable-libx264* | *--enable-libx265* | *--enable-libxvid* | *--enable-libvmaf* | \
  *--enable-libfdk-aac* | *--enable-libopencore-amrnb* | *--enable-libopencore-amrwb* | \
  *--enable-libvo-amrwbenc* | *--enable-libkvazaar*)
    echo "package-macos: refusing a GPL/nonfree or forbidden FFmpeg configuration" >&2
    exit 1 ;;
esac

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
if [ -z "$version" ]; then
  echo "package-macos: cannot read the workspace version from Cargo.toml" >&2
  exit 1
fi
arch="$(uname -m)"
dist="$CARGO_TARGET_DIR/dist"
mkdir -p "$dist" || exit 1

# Match LSMinimumSystemVersion in both the Rust executable and every bundled
# library. RUSTFLAGS is intentional: the Rust arm64 default is otherwise 11.0,
# while a C-only MACOSX_DEPLOYMENT_TARGET does not reliably rewrite its load
# command. The post-assembly audit below proves the result for every Mach-O.
export MACOSX_DEPLOYMENT_TARGET="$deployment_target"
RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-mmacosx-version-min=$deployment_target"
export RUSTFLAGS

# ffmpeg-sys-next and every transitive build must see only this prefix.
export FFMPEG_DIR="$ffmpeg_prefix"
export PKG_CONFIG_PATH="$ffmpeg_prefix/lib/pkgconfig"
export PKG_CONFIG_LIBDIR="$ffmpeg_prefix/lib/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR=""
echo "package-macos: building editroom-app release against the LGPL prefix (jobs=$jobs, target=$CARGO_TARGET_DIR)"
cargo build --release -p editroom-app -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-macos: cargo build failed (exit $status)" >&2
  exit "$status"
fi
bin="$CARGO_TARGET_DIR/release/editroom-app"
if [ ! -x "$bin" ]; then
  echo "package-macos: missing release binary at $bin" >&2
  exit 1
fi

app="$dist/Editroom.app"
frameworks="$app/Contents/Frameworks"
rm -rf "$app" || exit 1
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$frameworks" || exit 1
cp "$bin" "$app/Contents/MacOS/editroom-app" || exit 1
cp "$ffmpeg_prefix/bin/ffmpeg" "$app/Contents/MacOS/ffmpeg" || exit 1
cp "$ffmpeg_prefix/bin/ffprobe" "$app/Contents/MacOS/ffprobe" || exit 1
chmod 755 "$app/Contents/MacOS/editroom-app" "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe" || exit 1

notice_dir="$app/Contents/Resources/FFmpeg"
mkdir -p "$notice_dir" || exit 1
cp "$ffmpeg_prefix/share/doc/ffmpeg/COPYING.LGPLv2.1" "$notice_dir/" || exit 1
cp "$ffmpeg_prefix/share/doc/ffmpeg/COPYING.LGPLv3" "$notice_dir/" || exit 1
cp "$ffmpeg_prefix/share/doc/ffmpeg/LICENSE.md" "$notice_dir/" || exit 1
cp "$ffmpeg_prefix/share/doc/ffmpeg/FFmpeg-NOTICE.txt" "$notice_dir/" || exit 1
cp "$ffmpeg_prefix/share/doc/ffmpeg/OpenH264-LICENSE.txt" "$notice_dir/" || exit 1
app_icon_license="$repo/crates/editroom-app/assets/app-icon/LICENSE-Editroom.txt"
for license_src in "$repo/LICENSE" "$app_icon_license"; do
  if [ ! -s "$license_src" ]; then
    echo "package-macos: required MIT license is missing: $license_src" >&2
    exit 1
  fi
done
cp "$repo/LICENSE" "$app/Contents/Resources/LICENSE" || exit 1
cp "$app_icon_license" "$app/Contents/Resources/LICENSE-Editroom.txt" || exit 1

# Recursively copy exactly the dependencies rooted at the supplied FFmpeg
# prefix. Any other non-system absolute dependency is an error, not something
# to copy silently from Homebrew. cp -L turns a versioned symlink into the
# regular file that its @rpath basename and signature need.
bundle_deps() { # bundle_deps <Mach-O file>
  local target="$1" dep base
  while IFS= read -r dep; do
    [ -n "$dep" ] || continue
    case "$dep" in
      "$ffmpeg_prefix"/*)
        base="$(basename "$dep")"
        if [ ! -f "$frameworks/$base" ]; then
          if [ ! -f "$dep" ]; then
            echo "package-macos: missing dependency source $dep" >&2
            return 1
          fi
          cp -L "$dep" "$frameworks/$base" || return 1
          chmod 755 "$frameworks/$base" || return 1
          echo "package-macos: bundled $base"
          bundle_deps "$frameworks/$base" || return 1
        fi
        ;;
      /usr/lib/* | /System/Library/* | @rpath/* | @loader_path/* | @executable_path/*) ;;
      *)
        echo "package-macos: unexpected non-system dependency in $target: $dep" >&2
        return 1 ;;
    esac
  done < <(otool -L "$target" | sed -n '1!{s/^[[:space:]]*//;s/ (compatibility.*$//;p;}')
}
for target in "$app/Contents/MacOS/editroom-app" "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe"; do
  bundle_deps "$target" || exit 1
done
for required in libavcodec.dylib libavformat.dylib libavutil.dylib libswscale.dylib \
  libswresample.dylib libavdevice.dylib libavfilter.dylib libopenh264.dylib; do
  # Match the major-versioned install name, not the unversioned development link.
  if ! find "$frameworks" -maxdepth 1 -name "${required%.dylib}.*.dylib" -print | grep -q .; then
    echo "package-macos: required FFmpeg library $required was not bundled" >&2
    exit 1
  fi
done

add_rpath() { # add_rpath <Mach-O> <rpath>
  local target="$1" rpath="$2" existing
  existing="$(otool -l "$target" | sed -n '/LC_RPATH/{n;n;p;}')"
  if printf '%s\n' "$existing" | grep -F "path $rpath " > /dev/null 2>&1; then
    return 0
  fi
  install_name_tool -add_rpath "$rpath" "$target"
}

rewrite_target() { # rewrite_target <Mach-O> <dylib:yes/no>
  local target="$1" is_dylib="$2" dep base
  if [ "$is_dylib" = "yes" ]; then
    install_name_tool -id "@rpath/$(basename "$target")" "$target" || return 1
    add_rpath "$target" "@loader_path" || return 1
  else
    add_rpath "$target" "@executable_path/../Frameworks" || return 1
  fi
  while IFS= read -r dep; do
    [ -n "$dep" ] || continue
    case "$dep" in
      "$ffmpeg_prefix"/*)
        base="$(basename "$dep")"
        if [ ! -f "$frameworks/$base" ]; then
          echo "package-macos: dependency was not collected: $dep" >&2
          return 1
        fi
        install_name_tool -change "$dep" "@rpath/$base" "$target" || return 1
        ;;
      /usr/lib/* | /System/Library/* | @rpath/* | @loader_path/* | @executable_path/*) ;;
      *) echo "package-macos: refusing to leave external dependency $dep in $target" >&2; return 1 ;;
    esac
  done < <(otool -L "$target" | sed -n '1!{s/^[[:space:]]*//;s/ (compatibility.*$//;p;}')
}
for target in "$frameworks"/*.dylib; do
  [ -f "$target" ] || continue
  rewrite_target "$target" yes || exit 1
done
for target in "$app/Contents/MacOS/editroom-app" "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe"; do
  rewrite_target "$target" no || exit 1
done

# AppIcon.icns from the checked-in AppIcon.appiconset (iconutil wants the 1x
# entries named icon_<size>.png; the asset catalog spells them @1x).
iconset_src="$repo/crates/editroom-app/assets/app-icon/AppIcon.appiconset"
iconset="$dist/AppIcon.iconset"
rm -rf "$iconset" || exit 1
mkdir -p "$iconset" || exit 1
for size in 16x16 32x32 128x128 256x256 512x512; do
  cp "$iconset_src/icon_${size}@1x.png" "$iconset/icon_${size}.png" || { echo "package-macos: missing icon $iconset_src/icon_${size}@1x.png" >&2; rm -rf "$iconset"; exit 1; }
  cp "$iconset_src/icon_${size}@2x.png" "$iconset/icon_${size}@2x.png" || { echo "package-macos: missing icon $iconset_src/icon_${size}@2x.png" >&2; rm -rf "$iconset"; exit 1; }
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"
status=$?
rm -rf "$iconset" || exit 1
if [ "$status" -ne 0 ] || [ ! -s "$app/Contents/Resources/AppIcon.icns" ]; then
  echo "package-macos: iconutil failed to build AppIcon.icns (exit $status)" >&2
  exit 1
fi

cat > "$app/Contents/Info.plist" <<PLIST || exit 1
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
printf 'APPL????' > "$app/Contents/PkgInfo" || exit 1

# No signature may hide an incomplete bundle. Check every contract/resource
# file, including both MIT licenses and the mandatory OpenH264 BSD license.
require_bundle_file() {
  if [ ! -f "$1" ] || [ ! -s "$1" ]; then
    echo "package-macos: required bundle file missing or empty: $1" >&2
    exit 1
  fi
}
expected_files=(
  Contents/Info.plist
  Contents/PkgInfo
  Contents/MacOS/editroom-app
  Contents/MacOS/ffmpeg
  Contents/MacOS/ffprobe
  Contents/Resources/AppIcon.icns
  Contents/Resources/LICENSE
  Contents/Resources/LICENSE-Editroom.txt
  Contents/Resources/FFmpeg/COPYING.LGPLv2.1
  Contents/Resources/FFmpeg/COPYING.LGPLv3
  Contents/Resources/FFmpeg/LICENSE.md
  Contents/Resources/FFmpeg/FFmpeg-NOTICE.txt
  Contents/Resources/FFmpeg/OpenH264-LICENSE.txt
)
for target in "$frameworks"/*.dylib; do
  [ -f "$target" ] || continue
  expected_files+=("${target#$app/}")
done
for required in "${expected_files[@]}"; do
  require_bundle_file "$app/$required"
done
plist_minos="$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$app/Contents/Info.plist")"
if [ "$plist_minos" != "$deployment_target" ]; then
  echo "package-macos: LSMinimumSystemVersion=$plist_minos, expected $deployment_target" >&2
  exit 1
fi

# Record final linkage before signatures (signing adds code-signature slots but
# does not change install names). Every non-system dependency must be @rpath
# and have a real file in Contents/Frameworks.
: > "$dist/otool-bundle.txt" || exit 1
: > "$dist/rpath-bundle.txt" || exit 1
: > "$dist/minos-bundle.txt" || exit 1
for target in "$app/Contents/MacOS/editroom-app" "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe" "$frameworks"/*.dylib; do
  [ -f "$target" ] || continue
  printf '\n== %s ==\n' "${target#$app/}" >> "$dist/otool-bundle.txt"
  otool -L "$target" >> "$dist/otool-bundle.txt" || exit 1
  printf '\n== %s ==\n' "${target#$app/}" >> "$dist/rpath-bundle.txt"
  otool -l "$target" | grep -A3 LC_RPATH >> "$dist/rpath-bundle.txt" || exit 1
  minos="$(otool -l "$target" | awk '/^ *minos / { print $2; exit } /^ *version / { print $2; exit }')"
  sdk="$(otool -l "$target" | awk '/^ *sdk / { print $2; exit }')"
  printf '%s minos=%s sdk=%s\n' "${target#$app/}" "$minos" "${sdk:-legacy}" >> "$dist/minos-bundle.txt" || exit 1
  if [ "$minos" != "$deployment_target" ]; then
    echo "package-macos: $target has minos=$minos, expected LSMinimumSystemVersion=$deployment_target" >&2
    exit 1
  fi
  while IFS= read -r dep; do
    [ -n "$dep" ] || continue
    case "$dep" in
      /usr/lib/* | /System/Library/* | @loader_path/* | @executable_path/*) ;;
      @rpath/*)
        if [ ! -f "$frameworks/$(basename "$dep")" ]; then
          echo "package-macos: unresolved @rpath dependency $dep in $target" >&2
          exit 1
        fi
        ;;
      *) echo "package-macos: final bundle still has external dependency $dep in $target" >&2; exit 1 ;;
    esac
  done < <(otool -L "$target" | sed -n '1!{s/^[[:space:]]*//;s/ (compatibility.*$//;p;}')
done
if grep -E '/opt/homebrew|/usr/local|libx264|libx265|libxvid|libvmaf|libfdk-aac|libkvazaar' "$dist/otool-bundle.txt"; then
  echo "package-macos: forbidden path or GPL library in final linkage" >&2
  exit 1
fi

sign_all() { # sign_all <identity-or-dash>
  local identity="$1" target
  for target in "$frameworks"/*.dylib; do
    [ -f "$target" ] || continue
    if [ "$identity" = "-" ]; then
      codesign --force --sign - "$target" || return $?
    else
      codesign --force --options runtime --timestamp --sign "$identity" "$target" || return $?
    fi
  done
  for target in "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe" "$app"; do
    if [ "$identity" = "-" ]; then
      codesign --force --sign - "$target" || return $?
    else
      codesign --force --options runtime --timestamp --sign "$identity" "$target" || return $?
    fi
  done
}
signature_mode="ad-hoc"
if [ "$sign_identity" != "-" ]; then
  echo "package-macos: signing nested code and app with the requested Developer ID"
  if sign_all "$sign_identity"; then
    signature_mode="developer-id-hardened-runtime"
  else
    echo "package-macos: Developer ID signing failed; re-signing the ENTIRE bundle ad-hoc" >&2
    signature_mode="ad-hoc-fallback"
    sign_all "-" || { echo "package-macos: ad-hoc fallback signing failed" >&2; exit 1; }
  fi
else
  echo "package-macos: no signing identity supplied; using ad-hoc signatures"
  sign_all "-" || { echo "package-macos: ad-hoc signing failed" >&2; exit 1; }
fi
printf '%s\n' "$signature_mode" > "$dist/signature-mode.txt" || exit 1
codesign --verify --deep --strict --verbose=2 "$app" > "$dist/codesign-verify.txt" 2>&1
status=$?
cat "$dist/codesign-verify.txt"
if [ "$status" -ne 0 ]; then
  echo "package-macos: codesign verification failed (exit $status)" >&2
  exit "$status"
fi

# Run bundled tools without Homebrew, pkg-config, DYLD variables or the user's
# HOME. This also exercises every @rpath needed by the CLI itself.
verify_root="$dist/verify-clean"
rm -rf "$verify_root" || exit 1
mkdir -p "$verify_root/home" "$verify_root/tmp" || exit 1
env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$verify_root/home" TMPDIR="$verify_root/tmp" \
  "$app/Contents/MacOS/ffmpeg" -hide_banner -buildconf > "$dist/ffmpeg-buildconf.txt" 2>&1
status=$?
if [ "$status" -ne 0 ]; then
  echo "package-macos: bundled ffmpeg cannot run in the clean environment" >&2
  cat "$dist/ffmpeg-buildconf.txt" >&2
  exit "$status"
fi
if grep -E -- '--enable-gpl|--enable-nonfree|--enable-version3|--enable-libx264|--enable-libx265|--enable-libxvid|--enable-libvmaf' "$dist/ffmpeg-buildconf.txt"; then
  echo "package-macos: bundled ffmpeg buildconf failed the LGPL guard" >&2
  exit 1
fi

if [ -n "$verify_media" ]; then
  if [ ! -f "$verify_media" ]; then
    echo "package-macos: --verify-media file not found: $verify_media" >&2
    exit 1
  fi
  verify_media="$(cd "$(dirname "$verify_media")" && pwd -P)/$(basename "$verify_media")"
  echo "package-macos: clean-environment import/append/export verification"
  env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$verify_root/home" TMPDIR="$verify_root/tmp" \
    EDITROOM_SETTINGS_PATH="$verify_root/home/settings.json" \
    "$app/Contents/MacOS/editroom-app" --new --import "$verify_media" --append --export "$verify_root/out.mp4" \
    > "$verify_root/app-stdout.txt" 2> "$verify_root/app-stderr.txt"
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "package-macos: packaged headless export failed (exit $status)" >&2
    cat "$verify_root/app-stderr.txt" >&2
    exit "$status"
  fi
  if [ -s "$verify_root/app-stdout.txt" ]; then
    echo "package-macos: packaged app polluted stdout (see $verify_root/app-stdout.txt)" >&2
    exit 1
  fi
  env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$verify_root/home" TMPDIR="$verify_root/tmp" \
    "$app/Contents/MacOS/ffprobe" -v error -print_format json -show_format -show_streams "$verify_root/out.mp4" \
    > "$verify_root/export-probe.json" 2> "$verify_root/probe-stderr.txt"
  status=$?
  if [ "$status" -ne 0 ] || ! grep -q '"codec_type": "video"' "$verify_root/export-probe.json"; then
    echo "package-macos: bundled ffprobe did not find a video stream in the export" >&2
    cat "$verify_root/probe-stderr.txt" >&2
    exit 1
  fi
  echo "package-macos: clean export OK; stdout is empty and bundled ffprobe found video"
fi

stage="$dist/dmg-stage"
rm -rf "$stage" || exit 1
mkdir -p "$stage" || exit 1
cp -R "$app" "$stage/Editroom.app" || exit 1
ln -s /Applications "$stage/Applications" || exit 1
dmg="$dist/Editroom-$version-macos-$arch.dmg"
rm -f "$dmg" || exit 1
hdiutil create -volname "Editroom $version" -srcfolder "$stage" -ov -format UDZO "$dmg"
status=$?
rm -rf "$stage" || exit 1
if [ "$status" -ne 0 ]; then
  echo "package-macos: hdiutil create failed (exit $status)" >&2
  exit "$status"
fi
hdiutil verify "$dmg" > "$dist/dmg-verify.txt" 2>&1
status=$?
cat "$dist/dmg-verify.txt"
if [ "$status" -ne 0 ]; then
  echo "package-macos: hdiutil verify failed (exit $status)" >&2
  exit "$status"
fi

bytes="$(stat -f %z "$dmg")" || exit 1
sha="$(/usr/bin/shasum -a 256 "$dmg" | cut -d' ' -f1)" || exit 1
if [ -z "$bytes" ] || [ -z "$sha" ]; then
  echo "package-macos: cannot measure the DMG" >&2
  exit 1
fi
printf '%s  %s\n' "$sha" "$(basename "$dmg")" > "$dist/DMG-SHA256.txt" || exit 1
echo "package-macos: app  $app ($(du -sh "$app" | cut -f1))"
echo "package-macos: dmg  $dmg ($bytes bytes, $(du -h "$dmg" | cut -f1))"
echo "package-macos: sha256 $sha"
echo "package-macos: signature $signature_mode (NOT notarized)"
exit 0
