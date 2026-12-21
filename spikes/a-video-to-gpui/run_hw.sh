#!/usr/bin/env bash
# Hardware-decode matrix of spike A: FFmpeg's VideoToolbox backend against
# the software baseline, same clips, same flags, same report format.
#
#   SPIKE_SECONDS        measured seconds of decode/offscreen/paced runs (default 6)
#   SPIKE_MULTI_SECONDS  measured seconds of each multi-stream run (default 4)
#   SPIKE_LONG_SECONDS   measured seconds of the long-clip playback runs (default 60)
#   SPIKE_LONG_CLIP_SECONDS  length of the long clips (default 70: the 60 s
#                        measured window + 2 s warm-up must not reach the end)
#   SPIKE_JOBS           cargo parallelism (default 8)
#   SPIKE_RESULTS_DIR    where the log goes (default spikes/a-video-to-gpui/results)
#   SPIKE_SKIP_SHORT=1   skip the 10 s decode/offscreen and 60 Hz paced runs
#   SPIKE_SKIP_LONG=1    skip the 60 s non-looping clip runs (fast iteration)
#   SPIKE_SKIP_LIVE=1    skip the on-screen long runs (they need an unlocked session)
#   SPIKE_SKIP_BUILD=1   reuse the release binary already built
#
# Media: gen_media.sh (10 s clips), gen_media.sh --long --open-gop (70 s
# clips for the 60 s playback runs, plus the HEVC open-GOP seek fixture).
# Everything is cached under .media/ (not committed). Every run's full report
# and its RESULT_ROW / RESULT_JSON lines go to results/spike-a-hw-<ts>.log.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
. "$(cd "$(dirname "$0")" && pwd)/../../scripts/lib/target-dir.sh"
repo="$(cd "$here/../.." && pwd)"
seconds="${SPIKE_SECONDS:-6}"
multi_seconds="${SPIKE_MULTI_SECONDS:-4}"
long_seconds="${SPIKE_LONG_SECONDS:-60}"
long_clip="${SPIKE_LONG_CLIP_SECONDS:-70}"
jobs="${SPIKE_JOBS:-8}"
cd "$repo"

if [ "${SPIKE_SKIP_BUILD:-0}" != "1" ]; then
  cargo build --release -p editroom-spike-a-video -j "$jobs"
fi
"$here/gen_media.sh" > /dev/null
SPIKE_LONG_SECONDS="$long_clip" "$here/gen_media.sh" --long --open-gop > /dev/null
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bin="$target_dir/release/spike-a-video"
media="$here/.media"
out="${SPIKE_RESULTS_DIR:-$here/results}"
mkdir -p "$out"
log="$out/spike-a-hw-$(date +%Y%m%d-%H%M%S).log"
echo "log: $log" >> "$log"

failures=0

# A failure row keeps the 16-column RESULT_ROW shape: the exit code goes in
# the fps column and the remaining numbers are "-".
failure_row_only() { # failure_row_only <label> <mode> <hwaccel> <status>
  local engaged="-"
  [ "$3" = videotoolbox ] && engaged="no"
  echo "RESULT_ROW $1|$2|-|exit $4|-|-|-|-|-|-|-|-|$3|$engaged|-|-" | tee -a "$log"
}

failure_row() { # failure_row <label> <mode> <hwaccel> <status>
  failure_row_only "$@"
  echo "RUN_FAILED label=$1 mode=$2 exit=$4 $(date '+%H:%M:%S')" >> "$log"
  failures=$((failures + 1))
}

run() { # run <label> <hwaccel> <args...>
  local label="$1" hw="$2"; shift 2
  local mode="$2" # the arguments start with --mode <mode>
  local status=0
  "$bin" --json --label "$label" --hwaccel "$hw" "$@" 2>&1 | tee -a "$log" > /dev/null || status=${PIPESTATUS[0]}
  if [ "$status" -eq 0 ]; then
    grep -E "^RESULT_ROW " "$log" | tail -1
  else
    # Any non-zero exit here is a real failure (1 = argument/IO, 3 =
    # videotoolbox requested but never engaged, ...): emit the row and fail.
    failure_row "$label" "$mode" "$hw" "$status"
  fi
}

# Live (display-link driven) runs that get occluded end on their watchdog
# (exit 2, no RESULT_ROW): discard that attempt and retry, logging each one.
# Any other non-zero exit (1 = argument/IO, 3 = hardware never engaged) is
# a real failure: report it at once and do not retry.
run_live() { # run_live <label> <hwaccel> <args...>
  local label="$1" hw="$2"; shift 2
  local mode="$2"
  local attempt status=0
  for attempt in 1 2 3 4 5; do
    echo "LIVE_ATTEMPT label=$label attempt=$attempt $(date '+%H:%M:%S')" >> "$log"
    status=0
    "$bin" --json --label "$label" --hwaccel "$hw" "$@" 2>&1 | tee -a "$log" > /dev/null || status=${PIPESTATUS[0]}
    if [ "$status" -eq 0 ]; then
      grep -E "^RESULT_ROW " "$log" | tail -1
      return 0
    fi
    if [ "$status" -eq 2 ]; then
      echo "LIVE_ATTEMPT_FAILED label=$label attempt=$attempt exit=$status (watchdog/occlusion; discarded)" >> "$log"
      continue
    fi
    echo "LIVE_ATTEMPT_FAILED label=$label attempt=$attempt exit=$status (not a watchdog exit; not retried)" >> "$log"
    break
  done
  if [ "$status" -eq 2 ]; then
    # A watchdog exit (2) after every attempt is an environment condition
    # (locked/occluded), not a failed run: it keeps its exit-2 row only.
    failure_row_only "$label" "$mode" "$hw" "$status"
  else
    failure_row "$label" "$mode" "$hw" "$status"
  fi
}

clips=(h264-1080p30 hevc-1080p30 h264-4kp30 hevc-4kp30 h264-4kp60 hevc-4kp60)

# 1. Media side alone and the full GPUI offscreen pipeline (unpaced).
if [ "${SPIKE_SKIP_SHORT:-0}" != "1" ]; then
for clip in "${clips[@]}"; do
  for hw in software videotoolbox; do
    run "$clip" "$hw" --mode decode --input "$media/$clip.mp4" --seconds "$seconds" --warmup 1
    run "$clip" "$hw" --mode offscreen --input "$media/$clip.mp4" --seconds "$seconds" --warmup 1
  done
done

# 2. Emulated 60 Hz playback: frames picked by timestamp, decoder held back
#    by the bounded queue; CPU% is the playback cost and `dropped` counts
#    frames superseded before they could be shown.
for clip in "${clips[@]}"; do
  for hw in software videotoolbox; do
    run "$clip" "$hw" --mode offscreen --input "$media/$clip.mp4" --seconds "$seconds" --warmup 1 --pace-fps 60
  done
done
fi

# 3. Exact seek: 20 shuffled targets; reach = seek call + flush + decode to
#    the first frame at or after the target (the open-GOP clip's CRA frames
#    show up as `uncovered` if a target is skipped).
for clip in h264-1080p30 hevc-1080p30 h264-4kp30 hevc-4kp30 hevc-1080p30-opengop; do
  for hw in software videotoolbox; do
    run "$clip" "$hw" --mode seek --input "$media/$clip.mp4" --seeks 20
  done
done

# 4. Concurrent decoders: 1, 2 and 4 streams on the same clip at once (the
#    VideoToolbox session count and its throughput cost).
for clip in h264-1080p30 h264-4kp30 hevc-4kp30; do
  for hw in software videotoolbox; do
    for streams in 1 2 4; do
      run "$clip" "$hw" --mode multi --input "$media/$clip.mp4" --streams "$streams" \
        --seconds "$multi_seconds" --warmup 1
    done
  done
done

if [ "${SPIKE_SKIP_LONG:-0}" != "1" ]; then
  # 5. 60 s non-looping playback, offscreen 60 Hz grid: the clip is 70 s,
  #    so the measured 60 s window + 2 s warm-up never reaches its end.
  for clip in h264-1080p30 hevc-1080p30 h264-4kp30 hevc-4kp30; do
    for hw in software videotoolbox; do
      run "$clip-${long_clip}s" "$hw" --mode offscreen \
        --input "$media/$clip-${long_clip}s.mp4" \
        --seconds "$long_seconds" --warmup 2 --pace-fps 60
    done
  done
  # 6. On-screen playback at the clip's own frame rate (unlocked session
  #    only): the P1 acceptance clips (§6 names 1080p30 H.264 and 4K30
  #    H.264/HEVC), hardware decode. 1080p30 HEVC is covered by the
  #    offscreen 60 Hz rows above; it is not repeated on screen.
  if [ "${SPIKE_SKIP_LIVE:-0}" != "1" ]; then
    for clip in h264-1080p30 h264-4kp30 hevc-4kp30; do
      run_live "$clip-${long_clip}s" videotoolbox --mode realtime \
        --input "$media/$clip-${long_clip}s.mp4" \
        --seconds "$long_seconds" --warmup 2
    done
  fi
fi

echo
echo "full reports: $log"
echo "RESULT_ROW columns: clip|mode|pace|fps|cpu%|dec-thr%|cpu/f ms|sws|pack|paint|frame|render|hwaccel|hw_engaged|readback|peak_rss_mib"
echo "seek and multi results and the playback details are in the RESULT_JSON lines of the log."
if [ "$failures" -ne 0 ]; then
  echo "spike-a-video hw matrix: $failures run(s) failed (not watchdog exits); see $log" >&2
  exit 1
fi
