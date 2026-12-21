#!/usr/bin/env bash
# Software-decode on-screen `realtime` 60 s runs (70 s non-looping clips) for
# the three P1 clips: 1080p30 H.264, 4K30 H.264, 4K30 HEVC (issue 5 ①/③ gap
# fill: spike5 measured only VideoToolbox for the on-screen 60 s realtime).
#   run-spike-a-soft-live.sh <out-dir>
# The binary is the worktree's release editroom-spike-a-video; media must
# already exist in spikes/a-video-to-gpui/.media (gen_media.sh --long).
set -uo pipefail
repo="/Volumes/DataExt/GitHub/editroom-rs/.worktrees/unlocked11"
cd "$repo" || exit 1
out="${1:?usage: run-spike-a-soft-live.sh <out-dir>}"
mkdir -p "$out/logs"
bin="${SPIKE_A_BIN:-/Volumes/DataExt/tmp/cargo-targets/unlocked11-e2e74662/release/spike-a-video}"
media="$repo/spikes/a-video-to-gpui/.media"
log() { printf '%s\n' "$*" | tee -a "$out/logs/session.log"; }
lock_state() {
  if ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - \
      | grep -q 'CGSSessionScreenIsLocked'; then echo locked; else echo unlocked; fi
}
status_all=0
log "=== spike-a soft realtime $(date '+%Y-%m-%dT%H:%M:%S%z')"
log "binary $bin sha256=$(shasum -a 256 "$bin" | awk '{print $1}')"
log "session before: $(lock_state)"; uptime | tee -a "$out/logs/session.log"
for clip in h264-1080p30-70s h264-4kp30-70s hevc-4kp30-70s; do
  input="$media/$clip.mp4"
  runlog="$out/logs/spike-a-soft-live-$clip.log"
  : > "$runlog"
  attempt=1
  while [ "$attempt" -le 3 ]; do
    state="$(lock_state)"
    log "run $clip attempt=$attempt $(date '+%H:%M:%S') session=$state load=$(uptime | sed 's/.*load averages: //')"
    echo "LIVE_ATTEMPT label=$clip attempt=$attempt $(date '+%H:%M:%S')" >> "$runlog"
    "$bin" --json --label "$clip" --hwaccel software --mode realtime \
      --input "$input" --seconds 60 --warmup 2 >> "$runlog" 2>&1
    status=$?
    if [ "$status" -eq 0 ]; then
      grep -E '^(RESULT_ROW|RESULT_JSON) ' "$runlog" | tail -2
      break
    fi
    echo "LIVE_ATTEMPT_FAILED label=$clip attempt=$attempt exit=$status" >> "$runlog"
    log "run $clip attempt=$attempt exit=$status"
    if [ "$status" -ne 2 ]; then status_all=1; break; fi
    attempt=$((attempt + 1))
  done
  if [ "$attempt" -gt 3 ]; then status_all=1; fi
  log "after $clip: session=$(lock_state) load=$(uptime | sed 's/.*load averages: //')"
done
log "=== end $(date '+%Y-%m-%dT%H:%M:%S%z')"
exit "$status_all"
