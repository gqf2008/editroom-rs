#!/usr/bin/env bash
# Verifies the generated Editroom AppImage inside a clean, network-less
# ubuntu:24.04 container (the image has no ffmpeg/ffprobe/libopenh264 and no
# FUSE). Direct (FUSE) execution is attempted for the record; the export runs
# via the AppImage runtime's --appimage-extract-and-run and
# APPIMAGE_EXTRACT_AND_RUN=1 paths, and the extracted AppRun is also exercised
# directly so the application's own stdout can be asserted empty (the 2019
# type-2 runtime prints its extraction listing on stdout before exec'ing AppRun).
set -uo pipefail
appimage="$1"   # path to Editroom-*.AppImage on the host
clip="$2"
out="$3"
mkdir -p "$out"
cp "$clip" "$out/clip.mp4"
docker=(docker --host "unix:///Volumes/DataExt/tmp/colima-editroom-release15/default/docker.sock")
run_step() {
  local name="$1" rc
  shift
  "$@" > "$out/$name.stdout" 2> "$out/$name.stderr"
  rc=$?
  printf '%s\t%s\n' "$name" "$rc" >> "$out/rc.txt"
  return 0
}
: > "$out/rc.txt"

run_step system-absence "${docker[@]}" run --rm --network none ubuntu:24.04 sh -c '
  command -v ffmpeg || echo no-system-ffmpeg
  command -v ffprobe || echo no-system-ffprobe
  ls /usr/lib/aarch64-linux-gnu/libopenh264* /lib/aarch64-linux-gnu/libopenh264* 2>/dev/null || echo no-system-openh264
  ls /dev/fuse 2>/dev/null || echo no-dev-fuse
  command -v fusermount || echo no-fusermount
  cat /etc/os-release
'

run_step appimage-elf-magic "${docker[@]}" run --rm --network none \
  -v "$appimage:/work/Editroom.AppImage:ro" ubuntu:24.04 sh -c '
    od -An -tx1 -N4 /work/Editroom.AppImage
    stat -c "%s" /work/Editroom.AppImage
  '

# Direct execution: expected to fail without FUSE; recorded, not required green.
run_step appimage-direct-fuse "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings-fuse.json \
  -v "$appimage:/work/Editroom.AppImage:ro" -v "$out:/work" ubuntu:24.04 \
  /work/Editroom.AppImage --new --import /work/clip.mp4 --append --export /work/out-fuse.mp4

# Runtime --appimage-extract-and-run flag.
run_step appimage-extract-and-run-flag "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings-flag.json -e TMPDIR=/tmp \
  -v "$appimage:/work/Editroom.AppImage:ro" -v "$out:/work" ubuntu:24.04 \
  sh -c 'exec /work/Editroom.AppImage --appimage-extract-and-run --new --import /work/clip.mp4 --append --export /work/out-flag.mp4'

# Runtime APPIMAGE_EXTRACT_AND_RUN=1 environment variable.
run_step appimage-extract-and-run-env "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings-env.json -e TMPDIR=/tmp \
  -e APPIMAGE_EXTRACT_AND_RUN=1 \
  -v "$appimage:/work/Editroom.AppImage:ro" -v "$out:/work" ubuntu:24.04 \
  sh -c 'exec /work/Editroom.AppImage --new --import /work/clip.mp4 --append --export /work/out-env.mp4'

# Extract once, check the enclosed license payload, run AppRun directly with
# empty-stdout assertion, and probe the exported files with the packaged
# ffprobe. Everything happens in one container so /tmp/extract is shared.
run_step appimage-extract-inspect "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings-extract.json \
  -v "$appimage:/work/Editroom.AppImage:ro" -v "$out:/work" ubuntu:24.04 sh -c '
    set -u
    mkdir -p /tmp/x && cd /tmp/x || exit 1
    /work/Editroom.AppImage --appimage-extract > /work/extract.log 2>&1 || { echo extract-failed; exit 1; }
    root=/tmp/x/squashfs-root
    lic=$root/usr/share/licenses/editroom
    test -s "$lic/third-party/INDEX.txt" && echo INDEX_OK
    echo "third-party copyright files: $(find "$lic/third-party" -mindepth 2 -maxdepth 2 -type f -name copyright | wc -l)"
    echo "indexed libraries: $(grep -vc "^#" "$lic/third-party/INDEX.txt")"
    for f in Editroom-LICENSE AppIcon-LICENSE.txt FFmpeg-LICENSE FFmpeg-COPYING.LGPLv2.1 FFmpeg-SOURCE-OFFER.txt OpenH264-COPYING OpenH264-SOURCE-OFFER.txt THIRD-PARTY-NOTICES.txt; do
      test -s "$lic/$f" || { echo "MISSING $f"; exit 1; }
    done
    echo REQUIRED_LICENSE_FILES_OK
    LD_LIBRARY_PATH="$root/usr/lib" "$root/AppRun" --new --import /work/clip.mp4 --append --export /work/out-extracted.mp4 > /work/out-extracted.stdout 2> /work/out-extracted.stderr
    echo "extracted AppRun export rc=$? stdout_bytes=$(wc -c < /work/out-extracted.stdout)"
    "$root/usr/bin/ffprobe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height,duration:format=duration,size -of default=noprint_wrappers=1 /work/out-flag.mp4 > /work/probe-flag.txt 2>&1
    "$root/usr/bin/ffprobe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height,duration:format=duration,size -of default=noprint_wrappers=1 /work/out-env.mp4 > /work/probe-env.txt 2>&1
    "$root/usr/bin/ffprobe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height,duration:format=duration,size -of default=noprint_wrappers=1 /work/out-extracted.mp4 > /work/probe-extracted.txt 2>&1
  '

cat "$out/rc.txt"
fail=0
while IFS=$'\t' read -r name rc; do
  case "$name" in
    appimage-direct-fuse) continue ;;  # FUSE unavailable by design (recorded)
    *) [ "$rc" = 0 ] || { echo "step $name failed rc=$rc" >&2; fail=1; } ;;
  esac
done < "$out/rc.txt"
for expected in no-system-ffmpeg no-system-ffprobe no-system-openh264 no-dev-fuse; do
  grep -q "$expected" "$out/system-absence.stdout" || { echo "clean image assumption missing: $expected" >&2; fail=1; }
done
if ! grep -Eq '^[[:space:]]*7f[[:space:]]+45[[:space:]]+4c[[:space:]]+46' "$out/appimage-elf-magic.stdout"; then
  echo 'AppImage does not start with the ELF magic' >&2
  fail=1
fi
if [ -f "$out/out-fuse.mp4" ] && [ -s "$out/out-fuse.mp4" ]; then
  echo 'note: direct FUSE run unexpectedly produced output (FUSE available)' >&2
fi
for f in out-flag.mp4 out-env.mp4 out-extracted.mp4; do
  [ -s "$out/$f" ] || { echo "missing or empty export: $f" >&2; fail=1; }
done
# The extract-and-run stdout must contain only the runtime extraction listing
# (absolute paths under /tmp/appimage_extracted_*); no application output.
for step in appimage-extract-and-run-flag appimage-extract-and-run-env; do
  non_runtime="$(grep -Ev '^/tmp/appimage_extracted_[0-9a-f]+/' "$out/$step.stdout" || true)"
  if [ -n "$non_runtime" ]; then
    echo "$step stdout has non-runtime output:" >&2
    printf '%s\n' "$non_runtime" >&2
    fail=1
  fi
  runtime_lines="$(grep -Ec '^/tmp/appimage_extracted_[0-9a-f]+/' "$out/$step.stdout" || true)"
  echo "$step stdout lines: runtime extraction=$runtime_lines (application lines must be 0)"
done
if [ -s "$out/out-extracted.stdout" ]; then
  echo 'extracted AppRun export polluted stdout' >&2
  fail=1
fi
if ! grep -q 'extracted AppRun export rc=0 stdout_bytes=0' "$out/appimage-extract-inspect.stdout"; then
  echo 'extracted AppRun export did not report rc=0/empty stdout' >&2
  fail=1
fi
grep -q 'INDEX_OK' "$out/appimage-extract-inspect.stdout" || { echo 'AppImage third-party INDEX missing' >&2; fail=1; }
grep -q 'REQUIRED_LICENSE_FILES_OK' "$out/appimage-extract-inspect.stdout" || { echo 'AppImage required license files missing' >&2; fail=1; }
for probe in probe-flag.txt probe-env.txt probe-extracted.txt; do
  if ! grep -q 'codec_name=h264' "$out/$probe" || ! grep -q 'width=320' "$out/$probe"; then
    echo "unexpected probe result in $probe:" >&2
    cat "$out/$probe" >&2 || true
    fail=1
  fi
done
printf '%s\n' "$fail" > "$out/verify.rc"
exit "$fail"
