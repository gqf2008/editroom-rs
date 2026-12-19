#!/usr/bin/env bash
# P2 integration evidence: composed export + composed preview parity.
#
# Builds a small timeline (graded clip with a .cube LUT, a dissolve into a
# Golden-hour clip, a ProRes 4444 alpha overlay, a title, a music bed with
# gain/fades/EQ), exports it with the composed export pipeline (vertical
# 9:16, -14 LUFS, -1.5 dBTP), then records:
#   docs/evidence/p2/integration/composed.mp4        (small, committed)
#   docs/evidence/p2/integration/ffprobe.txt
#   docs/evidence/p2/integration/ebur128.txt         (ffmpeg ebur128=peak=true)
#   docs/evidence/p2/integration/compare.txt         (export vs preview diff)
#   docs/evidence/p2/integration/summary.txt
#   docs/evidence/p2/integration/frame_direct_1.10s.png
#   docs/evidence/p2/integration/frame_export_1.10s.png
#
#   scripts/p2-integration-evidence.sh
#   CARGO_JOBS=2 scripts/p2-integration-evidence.sh
#
# Needs: Rust toolchain, FFmpeg/ffprobe (Homebrew or PATH), python3-free
# (only FFmpeg and the example binary).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"
out_dir="docs/evidence/p2/integration"
mkdir -p "$out_dir"

ffmpeg_bin=""
for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
  if [ -x "$candidate" ]; then ffmpeg_bin="$candidate"; break; fi
done
if [ -z "$ffmpeg_bin" ] && command -v ffmpeg > /dev/null 2>&1; then
  ffmpeg_bin="$(command -v ffmpeg)"
fi
if [ -z "$ffmpeg_bin" ]; then
  echo "p2-integration-evidence: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "p2-integration-evidence: ffprobe not found" >&2
  exit 1
fi

target_dir="$(cargo metadata --format-version 1 --no-deps | command python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/p2-integration-evidence"
rm -rf "$work"
mkdir -p "$work/media"

echo "== 1. test media"
MEDIA_DIR="$work/media" scripts/gen-test-media.sh > /dev/null || { echo "gen-test-media failed"; exit 1; }
"$ffmpeg_bin" -y -hide_banner -loglevel error -nostdin \
  -f lavfi -i "color=c=red@0.5:s=640x360:r=30:d=2,format=rgba" \
  -c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le -vendor apl0 -t 2 \
  "$work/media/overlay.mov" || { echo "overlay generation failed"; exit 1; }

echo "== 2. composed export + preview comparison"
cargo run -q -p editroom-editor --example integration_evidence -j "$jobs" -- \
  --media-dir "$work/media" --work-dir "$work" --out-dir "$out_dir"
status=$?
if [ "$status" -ne 0 ]; then
  echo "integration_evidence failed (exit $status)"
  exit "$status"
fi

echo "== 3. ffprobe / ebur128 / frames"
"$ffprobe_bin" -v error -show_format -show_streams -count_frames \
  "$out_dir/composed.mp4" > "$out_dir/ffprobe.txt" || exit 1
"$ffmpeg_bin" -hide_banner -nostdin -i "$out_dir/composed.mp4" \
  -filter_complex ebur128=peak=true -f null - > /dev/null 2> "$out_dir/ebur128.txt"
status=$?
if [ "$status" -ne 0 ]; then
  echo "ebur128 analysis failed (exit $status)"
  exit "$status"
fi
"$ffmpeg_bin" -y -hide_banner -loglevel error -nostdin -ss 1.10 \
  -i "$out_dir/composed.mp4" -frames:v 1 "$out_dir/frame_export_1.10s.png" || exit 1
cp "$work/warm_print.cube" "$out_dir/warm_print.cube"

echo "== done"
cat "$out_dir/summary.txt"
if ! grep -q '^verdict: PASS' "$out_dir/summary.txt"; then
  echo "p2-integration-evidence: preview/export comparison FAILED"
  exit 1
fi
exit 0
