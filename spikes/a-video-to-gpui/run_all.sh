#!/usr/bin/env bash
# Reproduces the spike A numbers: builds the release binary, generates the
# clips, runs the whole matrix and prints one table.
#
#   SPIKE_SECONDS   measured seconds per run (default 12)
#   SPIKE_JOBS      cargo parallelism (default 8)
#   SPIKE_SKIP_LIVE=1   skip the live modes (they need an unlocked session)
#
# Every run's full report and one RESULT_ROW line go to results/<timestamp>.log.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
. "$(cd "$(dirname "$0")" && pwd)/../../scripts/lib/target-dir.sh"
repo="$(cd "$here/../.." && pwd)"
seconds="${SPIKE_SECONDS:-12}"
jobs="${SPIKE_JOBS:-8}"
cd "$repo"

cargo build --release -p editroom-spike-a-video -j "$jobs"
"$here/gen_media.sh" > /dev/null
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bin="$target_dir/release/spike-a-video"
media="$here/.media"
out="${SPIKE_RESULTS_DIR:-$here/results}"
mkdir -p "$out"
log="$out/spike-a-$(date +%Y%m%d-%H%M%S).log"

run() { # run <label> <args...>
  local label="$1"; shift
  local mode="$2" # the arguments start with --mode <mode>
  # The program's own exit code, not the pipeline's: `|| status=...` runs
  # while PIPESTATUS still holds the pipeline's statuses.
  local status=0
  "$bin" --json --label "$label" "$@" 2>&1 | tee -a "$log" > /dev/null || status=${PIPESTATUS[0]}
  if [ "$status" -eq 0 ]; then
    grep -E "^RESULT_ROW " "$log" | tail -1
  else
    # A run that measured nothing prints no row of its own.
    echo "RESULT_ROW $label|$mode|-|exit $status|-|-|-|-|-|-|-" | tee -a "$log"
  fi
}

clips=(h264-1080p30 hevc-1080p30 h264-4kp30 hevc-4kp30)
for clip in "${clips[@]}"; do
  run "$clip" --mode decode --input "$media/$clip.mp4" --seconds "$seconds"
  run "$clip" --mode offscreen --input "$media/$clip.mp4" --seconds "$seconds"
  # Emulated playback: a 60 Hz grid, frames picked by timestamp, the decoder
  # held back by the queue. Its cpu% is the cost of playing, not of decoding
  # as fast as possible.
  run "$clip" --mode offscreen --input "$media/$clip.mp4" --seconds "$seconds" --pace-fps 60
done
# The 4K60 question: does software decode keep up with 60 fps?
for clip in h264-4kp60 hevc-4kp60; do
  run "$clip" --mode decode --input "$media/$clip.mp4" --seconds "$seconds"
  run "$clip" --mode offscreen --input "$media/$clip.mp4" --seconds "$seconds" --pace-fps 60
done
run synthetic-1080p --mode offscreen --size 1920x1080 --seconds "$seconds"
run synthetic-4k --mode offscreen --size 3840x2160 --seconds "$seconds"

if [ "${SPIKE_SKIP_LIVE:-0}" != "1" ]; then
  for clip in "${clips[@]}"; do
    run "$clip" --mode realtime --input "$media/$clip.mp4" --seconds "$seconds"
    run "$clip" --mode max --input "$media/$clip.mp4" --seconds "$seconds"
  done
  run synthetic-1080p --mode upload --size 1920x1080 --seconds "$seconds"
  run synthetic-4k --mode upload --size 3840x2160 --seconds "$seconds"
fi

echo
echo "full reports: $log"
echo "fps      decode: frames/s the media side alone sustains"
echo "         offscreen: drawn and rendered back to back (the pipeline's ceiling)"
echo "         NHZ: emulated playback on an N Hz refresh grid; fps counts different frames shown"
echo "         exit N: the live mode could not run (2 = the window was never refreshed: locked session?)"
echo "cpu%     whole process over the measured window, one core = 100% (playback cost for NHZ rows)"
echo "         dec-thr%: the thread calling libavcodec, over its whole life"
echo "cpu/f ms process CPU per frame shown;  sws pack paint frame render: p50 milliseconds"
echo
printf '%-22s %-10s %-6s %8s %7s %8s %9s %7s %7s %7s %7s %7s\n' \
  clip mode pace fps cpu% 'dec-thr%' 'cpu/f ms' sws pack paint frame render
grep -E "^RESULT_ROW " "$log" | sed 's/^RESULT_ROW //' | while IFS='|' read -r label mode pace fps cpu decoder per_frame sws pack paint frame render rest; do
  printf '%-22s %-10s %-6s %8s %7s %8s %9s %7s %7s %7s %7s %7s\n' \
    "$label" "$mode" "$pace" "$fps" "$cpu" "$decoder" "$per_frame" "$sws" "$pack" "$paint" "$frame" "$render"
done
