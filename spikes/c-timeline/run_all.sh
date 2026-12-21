#!/usr/bin/env bash
# Reproduces the timeline-canvas numbers: builds the release binary, runs
# the matrix and prints one table.
#
#   SPIKE_SECONDS        measured seconds per run (default 8)
#   SPIKE_JOBS           cargo parallelism (default 8)
#   SPIKE_SKIP_LIVE=1    skip the live mode (it needs an unlocked session)
#   SPIKE_RESULTS_DIR    where the log goes (default spikes/c-timeline/results)
#
# Every run's full report and its RESULT_ROW / RESULT_JSON lines go to
# results/spike-c-<ts>.log.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
. "$(cd "$(dirname "$0")" && pwd)/../../scripts/lib/target-dir.sh"
repo="$(cd "$here/../.." && pwd)"
seconds="${SPIKE_SECONDS:-8}"
jobs="${SPIKE_JOBS:-8}"
cd "$repo"

cargo build --release -p editroom-spike-c-timeline -j "$jobs"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bin="$target_dir/release/spike-c-timeline"
out="${SPIKE_RESULTS_DIR:-$here/results}"
mkdir -p "$out"
log="$out/spike-c-$(date +%Y%m%d-%H%M%S).log"

failures=0

# Failure row in the 14-column RESULT_ROW shape (label|mode|clips|view|pace|
# fps|frame_p50|frame_p95|frame_p99|frame_max|render_p95|cpu%|cpu/f|rss): the
# exit code sits in the fps column, the rest are "-".
failure_row_only() { # failure_row_only <label> <mode> <status>
  echo "RESULT_ROW $1|$2|-|-|-|exit $3|-|-|-|-|-|-|-|-" | tee -a "$log"
}

failure_row() { # failure_row <label> <mode> <status>
  failure_row_only "$@"
  echo "RUN_FAILED label=$1 mode=$2 exit=$3 $(date '+%H:%M:%S')" >> "$log"
  failures=$((failures + 1))
}

run() { # run <label> <args...>
  local label="$1"; shift
  local mode="$2" # the arguments start with --mode <mode>
  local status=0
  "$bin" --json --label "$label" "$@" 2>&1 | tee -a "$log" > /dev/null || status=${PIPESTATUS[0]}
  if [ "$status" -eq 0 ]; then
    grep -E "^RESULT_ROW " "$log" | tail -1
  else
    failure_row "$label" "$mode" "$status"
  fi
}

# Offscreen, unpaced: draw + render_to_image back to back (the measurement
# loop's ceiling). 100 / 500 / 1000 clips, normal zoom and whole timeline.
for clips in 100 500 1000; do
  for view in normal full; do
    run "offscreen-$view-$clips" --mode offscreen --clips "$clips" --view "$view" \
      --seconds "$seconds" --warmup 2
  done
done
# Offscreen on the 60 Hz grid (no pixel read-back, like playback).
for view in normal full; do
  run "paced60-$view-500" --mode offscreen --clips 500 --view "$view" \
    --seconds "$seconds" --warmup 2 --pace-fps 60
done
run "paced60-normal-1000" --mode offscreen --clips 1000 --view normal \
  --seconds "$seconds" --warmup 2 --pace-fps 60

# Live window driven by the display refresh (needs an unlocked session).
# A live run that is occluded by another window stops getting refresh
# callbacks and ends on its watchdog (exit 2, no row): that attempt is
# discarded and retried; every attempt is recorded in the log.
run_live() { # run_live <label> <args...>
  local label="$1"; shift
  local mode="$2"
  local attempt status=0
  for attempt in 1 2 3 4 5; do
    echo "LIVE_ATTEMPT label=$label attempt=$attempt $(date '+%H:%M:%S')" >> "$log"
    status=0
    "$bin" --json --label "$label" "$@" 2>&1 | tee -a "$log" > /dev/null || status=${PIPESTATUS[0]}
    if [ "$status" -eq 0 ]; then
      grep -E "^RESULT_ROW " "$log" | tail -1
      return 0
    fi
    if [ "$status" -eq 2 ]; then
      echo "LIVE_ATTEMPT_FAILED label=$label attempt=$attempt exit=$status (watchdog/occlusion; discarded)" >> "$log"
      continue
    fi
    # Not a watchdog/occlusion exit (1 = argument/IO, ...): do not retry.
    echo "LIVE_ATTEMPT_FAILED label=$label attempt=$attempt exit=$status (not a watchdog exit; not retried)" >> "$log"
    break
  done
  if [ "$status" -eq 2 ]; then
    # Watchdog exits (2) after every attempt are an environment condition
    # (locked/occluded session), not a failed run.
    failure_row_only "$label" "$mode" "$status"
  else
    failure_row "$label" "$mode" "$status"
  fi
}
if [ "${SPIKE_SKIP_LIVE:-0}" != "1" ]; then
  for view in normal full; do
    run_live "live-$view-500" --mode live --clips 500 --view "$view" \
      --seconds "$seconds" --warmup 2
  done
  run_live "live-normal-1000" --mode live --clips 1000 --view normal \
    --seconds "$seconds" --warmup 2
fi

echo
echo "full reports: $log"
echo "frame = one canvas frame (render start to the end of the paint callback); render = render_to_image (GPU + read-back)"
echo "RESULT_ROW columns: label|mode|clips|view|pace|fps|frame_p50|frame_p95|frame_p99|frame_max|render_p95|cpu%|cpu/f ms|peak_rss_mib"
echo
printf '%-26s %-10s %5s %-6s %-6s %7s %7s %7s %7s %7s %7s %6s %7s %7s\n' \
  label mode clips view pace fps 'f_p50' 'f_p95' 'f_p99' 'f_max' 'r_p95' 'cpu%' 'cpu/f' rss
grep -E "^RESULT_ROW " "$log" | sed 's/^RESULT_ROW //' | while IFS='|' read -r label mode clips view pace fps p50 p95 p99 fmax rp95 cpu per rss; do
  printf '%-26s %-10s %5s %-6s %-6s %7s %7s %7s %7s %7s %7s %6s %7s %7s\n' \
    "$label" "$mode" "$clips" "$view" "$pace" "$fps" "$p50" "$p95" "$p99" "$fmax" "$rp95" "$cpu" "$per" "$rss"
done
if [ "$failures" -ne 0 ]; then
  echo "spike-c-timeline: $failures run(s) failed (not watchdog exits); see $log" >&2
  exit 1
fi
