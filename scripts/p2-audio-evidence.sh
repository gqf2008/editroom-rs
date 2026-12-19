#!/usr/bin/env bash
# One-command P2 audio evidence (audio-parity workstream).
#
# Builds the `audio_export` example, exports a vertical 9:16 mp4 at a
# −14 LUFS target from the shared demo media (.media/demo/sintel-snow.mp4
# with its sound on A1 plus .media/music.m4a on A2, gain −6 dB, 1.5 s
# ease-in fade, ducked 6 dB under A1, A1's clip carrying the Clearer Voice
# equalizer), then records ffprobe and ffmpeg's own `ebur128` measurement
# under docs/evidence/p2/audio/:
#
#   loudness_vertical.mp4   the exported file
#   export.json             one JSON line from the example (DSP measurements)
#   export.log              plan notes and progress (stderr)
#   ffprobe.json            ffprobe -show_format -show_streams
#   ffprobe.txt             compact ffprobe summary
#   ebur128.txt             ffmpeg ebur128 integrated loudness / true peak summary
#   dsp-numbers.json        the editroom-audio example's measured DSP numbers
#
# Run from anywhere; needs ffmpeg/ffprobe on PATH or Homebrew.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"
out_dir="docs/evidence/p2/audio"
mkdir -p "$out_dir"

if [ ! -f ".media/demo/sintel-snow.mp4" ] || [ ! -f ".media/music.m4a" ]; then
  scripts/gen-demo-media.sh || exit 1
fi

cargo build -p editroom-export --example audio_export -j "$jobs" || exit 1
cargo run -p editroom-audio --example dsp_report -j "$jobs" --quiet \
  > "$out_dir/dsp-numbers.json" || exit 1
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
example="$target_dir/debug/examples/audio_export"
if [ ! -x "$example" ]; then
  echo "p2-audio-evidence: example binary missing at $example" >&2
  exit 1
fi

ffmpeg_bin=""
for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
  if [ -x "$candidate" ]; then ffmpeg_bin="$candidate"; break; fi
done
if [ -z "$ffmpeg_bin" ] && command -v ffmpeg > /dev/null 2>&1; then
  ffmpeg_bin="$(command -v ffmpeg)"
fi
if [ -z "$ffmpeg_bin" ]; then
  echo "p2-audio-evidence: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"

video=".media/demo/sintel-snow.mp4"
audio=".media/music.m4a"
exported="$out_dir/loudness_vertical.mp4"
rm -f "$exported"

"$example" "$exported" "$video" "$audio" \
  --lufs -14 --shape vertical --height 480 --gain-a2 -6 --duck -6 \
  > "$out_dir/export.json" 2> "$out_dir/export.log"
status=$?
echo "export exit=$status"
if [ "$status" -ne 0 ]; then
  tail -20 "$out_dir/export.log" >&2
  exit "$status"
fi
cat "$out_dir/export.json"

"$ffprobe_bin" -v error -print_format json -show_format -show_streams "$exported" \
  > "$out_dir/ffprobe.json"
probe_status=$?
echo "ffprobe exit=$probe_status"
[ "$probe_status" -eq 0 ] || exit "$probe_status"

"$ffprobe_bin" -v error \
  -show_entries format=format_name,duration:stream=index,codec_type,codec_name,width,height,r_frame_rate,sample_rate,channels \
  -of compact "$exported" > "$out_dir/ffprobe.txt"
cat "$out_dir/ffprobe.txt"

"$ffmpeg_bin" -hide_banner -nostats -i "$exported" \
  -filter_complex ebur128=peak=true -f null - > "$out_dir/ebur128-full.log" 2>&1
ebur_status=$?
echo "ebur128 exit=$ebur_status"
[ "$ebur_status" -eq 0 ] || exit "$ebur_status"
awk '/Summary:/{flag=1} flag' "$out_dir/ebur128-full.log" > "$out_dir/ebur128.txt"
cat "$out_dir/ebur128.txt"
exit 0
