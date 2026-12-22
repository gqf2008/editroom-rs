#!/usr/bin/env bash
set -uo pipefail
appdir="$1"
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
  cat /etc/os-release
'
run_step packaged-ldd "${docker[@]}" run --rm --network none \
  -e LD_LIBRARY_PATH=/opt/editroom/usr/lib \
  -v "$appdir:/opt/editroom:ro" ubuntu:24.04 sh -c '
    for b in editroom-app ffmpeg ffprobe; do
      echo "== $b =="
      ldd "/opt/editroom/usr/bin/$b"
    done
  '
run_step direct-ldd "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" ubuntu:24.04 sh -c '
    for b in ffmpeg ffprobe; do
      echo "== $b =="
      ldd "/opt/editroom/usr/bin/$b"
    done
  '
run_step direct-ffmpeg-version "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffmpeg -hide_banner -version
run_step direct-ffprobe-version "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffprobe -hide_banner -version
run_step app-export "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings.json \
  -v "$appdir:/opt/editroom:ro" -v "$out:/work" ubuntu:24.04 \
  /opt/editroom/AppRun --new --import /work/clip.mp4 --append --export /work/out.mp4
run_step app-reencode "${docker[@]}" run --rm --network none \
  -e HOME=/tmp -e EDITROOM_SETTINGS_PATH=/work/settings-reencode.json \
  -v "$appdir:/opt/editroom:ro" -v "$out:/work" ubuntu:24.04 \
  /opt/editroom/AppRun --new --import /work/clip.mp4 --append --select 0 --split 1 --export /work/out-reencode.mp4
run_step export-probe "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" -v "$out:/work" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffprobe -v error -select_streams v:0 \
  -show_entries stream=codec_name,width,height,duration:format=duration,size \
  -of default=noprint_wrappers=1 /work/out.mp4
run_step reencode-probe "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" -v "$out:/work" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffprobe -v error -select_streams v:0 \
  -show_entries stream=codec_name,width,height,duration:format=duration,size \
  -of default=noprint_wrappers=1 /work/out-reencode.mp4
run_step buildconf "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffmpeg -hide_banner -buildconf
run_step openh264-encode "${docker[@]}" run --rm --network none \
  -v "$appdir:/opt/editroom:ro" -v "$out:/work" ubuntu:24.04 \
  /opt/editroom/usr/bin/ffmpeg -y -hide_banner -loglevel info \
  -f lavfi -i testsrc2=size=320x180:rate=30 -t 1 -c:v libopenh264 -pix_fmt yuv420p /work/openh264.mp4
cat "$out/rc.txt"
fail=0
while IFS=$'\t' read -r name rc; do
  [ "$rc" = 0 ] || fail=1
done < "$out/rc.txt"
if grep -q 'not found' "$out/packaged-ldd.stdout"; then
  echo 'clean-container ldd has unresolved libraries' >&2
  fail=1
fi
for expected in no-system-ffmpeg no-system-ffprobe no-system-openh264; do
  if ! grep -q "$expected" "$out/system-absence.stdout"; then
    echo "clean image assumption missing: $expected" >&2
    fail=1
  fi
done
for artifact in out.mp4 out-reencode.mp4 openh264.mp4; do
  if [ ! -s "$out/$artifact" ]; then
    echo "missing or empty clean-container artifact: $artifact" >&2
    fail=1
  fi
done
if [ -s "$out/app-export.stdout" ] || [ -s "$out/app-reencode.stdout" ]; then
  echo 'clean AppRun export/reencode stdout is not empty' >&2
  fail=1
fi
if ! grep -q 'Reencode { video_encoder: "libopenh264" }' "$out/app-reencode.stderr"; then
  echo 'clean App forced-reencode did not use libopenh264' >&2
  fail=1
fi
if grep -q 'StreamCopy' "$out/app-reencode.stderr"; then
  echo 'clean App forced-reencode unexpectedly used StreamCopy' >&2
  fail=1
fi
if grep -q 'not found' "$out/direct-ldd.stdout" || grep -q '/opt/ffmpeg-cli/' "$out/direct-ldd.stdout"; then
  echo 'direct packaged CLI ldd is not self-contained' >&2
  fail=1
fi
if ! grep -q 'ffmpeg version 8.1.4' "$out/direct-ffmpeg-version.stdout" ||
    ! grep -q 'ffprobe version 8.1.4' "$out/direct-ffprobe-version.stdout"; then
  echo 'direct packaged CLI version check failed' >&2
  fail=1
fi
if grep -E -- '--enable-(gpl|nonfree)' "$out/buildconf.stdout" > /dev/null; then
  echo 'GPL/nonfree configuration found in packaged ffmpeg' >&2
  fail=1
fi
if ! grep -q 'libopenh264.so.7 => /opt/editroom/usr/lib/libopenh264.so.7' "$out/packaged-ldd.stdout"; then
  echo 'packaged ffmpeg does not resolve OpenH264 inside AppDir' >&2
  fail=1
fi
printf '%s\n' "$fail" > "$out/verify.rc"
exit "$fail"
