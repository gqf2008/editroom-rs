#!/usr/bin/env bash
# Reproduces the spike B numbers: builds the release binary, generates the
# audio fixtures, plays each for the measured time and prints one table.
#
#   SPIKE_SECONDS   measured seconds per run (default 60)
#   SPIKE_JOBS      cargo parallelism (default 8)
#   SPIKE_SKIP_LIVE=1   skip live mode (it needs an unlocked session)
#
# The spikes beep through the default output device, quietly (gain 0.02).
# Every run's full report and one RESULT_ROW line go to results/<timestamp>.log.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
. "$(cd "$(dirname "$0")" && pwd)/../../scripts/lib/target-dir.sh"
repo="$(cd "$here/../.." && pwd)"
seconds="${SPIKE_SECONDS:-60}"
jobs="${SPIKE_JOBS:-8}"
cd "$repo"

cargo build --release -p editroom-spike-b-audio -j "$jobs"
"$here/gen_media.sh" > /dev/null
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bin="$target_dir/release/spike-b-audio"
media="$here/.media"
out="${SPIKE_RESULTS_DIR:-$here/results}"
mkdir -p "$out"
log="$out/spike-b-$(date +%Y%m%d-%H%M%S).log"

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
    echo "RESULT_ROW $label|$mode|-|exit $status|-|-|-|-|-|-|-|-|-|-|-|-" | tee -a "$log"
  fi
}

wav="$media/beeps-48000.wav"
run beeps-wav   --mode timer --input "$wav" --seconds "$seconds" --png "$out/spike-b-timer-frame.png"
run beeps-m4a   --mode timer --input "$media/beeps-48000.m4a" --reference "$wav" --seconds "$seconds"
run beeps-adts  --mode timer --input "$media/beeps-48000.aac" --reference "$wav" --seconds "$seconds"
if [ "${SPIKE_SKIP_LIVE:-0}" != "1" ]; then
  run beeps-wav --mode live --input "$wav" --seconds "$seconds"
fi

echo
echo "full reports: $log"
echo "sync error = playhead time minus the audio heard the moment the frame is ready (ms); |e| percentiles"
echo "latency    = buffer + device latency + safety offset read from the audio device (ms)"
echo "cb frames  = frames per audio callback; draw/render/interval = p50 ms; lead = live-mode lead used (ms; half the"
echo "             measured frame interval unless --lead-ms), '-' in timer mode; exit N = the run could not be made (2 = live mode got no refresh callbacks)"
echo
printf '%-12s %-6s %6s %8s %7s %7s %7s %7s %8s %8s %5s %7s %7s %8s %8s %7s\n' \
  input mode frames mean 'p50' p95 p99 max drift latency cb draw render interval offset lead
grep -E "^RESULT_ROW " "$log" | sed 's/^RESULT_ROW //' | while IFS='|' read -r label mode frames mean p50 p95 p99 max drift latency cb draw render interval offset lead; do
  printf '%-12s %-6s %6s %8s %7s %7s %7s %7s %8s %8s %5s %7s %7s %8s %8s %7s\n' \
    "$label" "$mode" "$frames" "$mean" "$p50" "$p95" "$p99" "$max" "$drift" "$latency" "$cb" "$draw" "$render" "$interval" "$offset" "$lead"
done
