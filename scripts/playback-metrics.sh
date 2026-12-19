#!/usr/bin/env bash
# Playback quality metrics (FULL-PARITY §9): runs the media engine's own
# Player (through crates/editroom-media/examples/player_bench.rs) over a
# 3-segment timeline at two loads — three 1920x1080 demo clips and three
# 1280x720/720p test clips — and with two requested video backends
# (software, videotoolbox), collecting PlayerStats:
#   frames_decoded / frames_shown / frames_late / audio_underruns /
#   lateness_p50_ms / lateness_p95_ms / lateness_max_ms / lateness_samples.
#
# Output (overwritten each run; idempotent):
#   docs/evidence/p2/e2e/playback.log   environment + per-run raw output
#   docs/evidence/p2/e2e/playback.json  JSON array of the RESULT_JSON lines
#                                       (+ run metadata)
#
# Measurement notes (printed into the log, repeated in docs/E2E.md):
# - player_bench opens the player with silent: true: the audio pipeline
#   (device open, render loop, ring buffer, cpal callback) is real and
#   counts underruns, but the device receives zeros and the master clock is
#   the system wall clock instead of the output device's clock.
# - PlayerStats counters are monotonic since Player::open (they include the
#   decode lead-in before play() and the whole --seconds play window).
#   lateness = max(0, now - the frame's scheduled slot) on each published
#   frame; frames_late counts frames decoded after their slot (> 1 frame
#   step late). Lateness percentiles are over the recorded lateness samples.
# - cpu_percent is the process-wide getrusage delta over the play window
#   (divided by wall time), not a single thread.
# - Threads: Player spawns 2 worker threads (audio render, video
#   decode/present); cpal's output callback runs on CoreAudio's thread; the
#   bench's main thread polls frame()/position()/stats() at 60 Hz.
# - Test media is generated into .media (git-ignored) on demand via
#   scripts/gen-demo-media.sh; never committed.
#
#   scripts/playback-metrics.sh
#   CARGO_JOBS=4 PLAYBACK_SECONDS=10 scripts/playback-metrics.sh
#   PLAYBACK_OUT_DIR=docs/evidence/p2/e2e scripts/playback-metrics.sh

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-4}"
seconds="${PLAYBACK_SECONDS:-10}"
out_dir="${PLAYBACK_OUT_DIR:-docs/evidence/p2/e2e}"
log="$out_dir/playback.log"
json="$out_dir/playback.json"
# Snapshot the tree state before this run writes anything, so the evidence
# files themselves are not counted as uncommitted changes.
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
mkdir -p "$out_dir"
: > "$log"

lock_state() {
  ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null \
    | python3 -c 'import json,sys; users=json.load(sys.stdin); print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")' 2>/dev/null \
    || echo unknown
}

# 1. Test media (idempotent; git-ignored data).
need_media=0
for file in demo/dillama-arrival.mp4 demo/dillama-fence.mp4 demo/dillama-jump.mp4 clip-a.mp4 clip-c.mov; do
  if [ ! -f ".media/$file" ]; then
    need_media=1
  fi
done
if [ "$need_media" -eq 1 ]; then
  scripts/gen-demo-media.sh >> "$log" 2>&1
  media_rc=$?
  if [ "$media_rc" -ne 0 ]; then
    echo "playback-metrics FAIL: scripts/gen-demo-media.sh exit $media_rc" | tee -a "$log"
    exit "$media_rc"
  fi
fi

# 2. Build the release benchmark example (decode is FFmpeg C, but the player
#    loop and polling are Rust: release keeps the measurement representative).
cargo build -p editroom-media --release --example player_bench -j "$jobs" > "$log.build" 2>&1
build_rc=$?
if [ "$build_rc" -ne 0 ]; then
  cat "$log.build" >> "$log"
  rm -f "$log.build"
  echo "playback-metrics FAIL: cargo build exit $build_rc" | tee -a "$log"
  exit "$build_rc"
fi
rm -f "$log.build"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bin="$target_dir/release/examples/player_bench"
if [ ! -x "$bin" ]; then
  echo "playback-metrics FAIL: benchmark binary missing at $bin" | tee -a "$log"
  exit 1
fi

{
  echo "# P2 playback metrics — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git HEAD: $head_sha"
  echo "uncommitted files: $uncommitted"
  echo "machine: $(sysctl -n hw.model 2>/dev/null || echo unknown) · $(sw_vers -productName 2>/dev/null || echo macOS) $(sw_vers -productVersion 2>/dev/null || echo '') · $(sysctl -n machdep.cpu.brand_string 2>/dev/null || echo unknown) · $(sysctl -n hw.ncpu 2>/dev/null || echo '?') logical CPUs · $(sysctl -n hw.memsize 2>/dev/null | awk '{printf "%.0f GB", $1/1073741824}' || echo '?') RAM"
  echo "toolchain: $(rustc --version) · $(cargo --version | cut -d' ' -f1-2)"
  echo "session lock state: $(lock_state)"
  echo "bench binary: $bin"
  echo "seconds per run: $seconds (PLAYBACK_SECONDS)"
  echo "counters window: PlayerStats is monotonic since Player::open (includes decode lead-in before play() and the whole play window)"
  echo "audio: silent=true (real audio pipeline/ring/callback counts underruns; zeros to device; system clock is master)"
  echo "threads: 2 player workers (audio render, video decode/present) + CoreAudio callback thread + bench main thread polling at 60 Hz"
  echo "cpu_percent: process-wide getrusage delta over the play window / wall time"
  echo "lateness: max(0, now - scheduled slot) per published frame; frames_late = decoded after its slot (> 1 frame step)"
  echo
  echo "## timelines (ffprobe)"
  for f in .media/demo/dillama-arrival.mp4 .media/demo/dillama-fence.mp4 .media/demo/dillama-jump.mp4 .media/clip-a.mp4 .media/clip-c.mov; do
    probe="$(/opt/homebrew/bin/ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height,r_frame_rate -show_entries format=duration -of default=nw=1:nk=1 "$f" 2>/dev/null | tr '\n' ' ')"
    echo "$f: $probe"
  done
  echo
} >> "$log"

timeline_1080p="$repo/.media/demo/dillama-arrival.mp4,$repo/.media/demo/dillama-fence.mp4,$repo/.media/demo/dillama-jump.mp4"
timeline_720p="$repo/.media/clip-a.mp4,$repo/.media/clip-c.mov,$repo/.media/clip-a.mp4"

runs_json="$out_dir/.playback.runs.jsonl"
: > "$runs_json"
fail=0
run() { # run <load> <timeline> <backend>
  local load="$1" timeline="$2" backend="$3"
  local first="${timeline%%,*}"
  local stdout_file="$out_dir/.playback.stdout"
  local stderr_file="$out_dir/.playback.stderr"
  echo "## run: load=$load backend=$backend timeline=$(basename "$first"),… seconds=$seconds" >> "$log"
  echo "\$ player_bench $first --timeline $timeline --backend $backend --seconds $seconds" >> "$log"
  "$bin" "$first" --timeline "$timeline" --backend "$backend" --seconds "$seconds" \
    > "$stdout_file" 2> "$stderr_file"
  local rc=$?
  echo "exit=$rc" >> "$log"
  if [ -s "$stderr_file" ]; then
    echo "--- stderr ---" >> "$log"
    cat "$stderr_file" >> "$log"
    echo "--- end stderr ---" >> "$log"
  fi
  echo "--- stdout (RESULT_JSON) ---" >> "$log"
  cat "$stdout_file" >> "$log"
  echo "--- end stdout ---" >> "$log"
  echo >> "$log"
  if [ "$rc" -ne 0 ]; then
    echo "playback-metrics: run load=$load backend=$backend failed (exit $rc)" >&2
    fail=1
    return
  fi
  python3 - "$stdout_file" "$runs_json" "$load" "$backend" "$seconds" "$timeline" <<'PY'
import json, sys
stdout_file, out, load, backend, seconds, timeline = sys.argv[1:7]
with open(stdout_file) as fh:
    line = fh.readline().strip()
if not line.startswith("{"):
    raise SystemExit(f"bench printed no JSON line: {line!r}")
obj = json.loads(line)
obj["run"] = f"{load}/{backend}"
obj["load"] = load
obj["timeline"] = timeline
obj["seconds_requested"] = float(seconds)
with open(out, "a") as fh:
    fh.write(json.dumps(obj, ensure_ascii=False) + "\n")
PY
  if [ $? -ne 0 ]; then
    fail=1
  fi
}

run "1080p_3clip" "$timeline_1080p" software
run "1080p_3clip" "$timeline_1080p" videotoolbox
run "720p_3clip" "$timeline_720p" software
run "720p_3clip" "$timeline_720p" videotoolbox

if [ -s "$runs_json" ]; then
  python3 - "$runs_json" "$json" <<'PY'
import json, sys
rows = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
with open(sys.argv[2], "w") as fh:
    json.dump(rows, fh, indent=2, ensure_ascii=False)
    fh.write("\n")
PY
  if [ $? -ne 0 ]; then
    fail=1
  fi
fi
rm -f "$runs_json" "$out_dir/.playback.stdout" "$out_dir/.playback.stderr"

echo "## summary" >> "$log"
if [ -f "$json" ]; then
  python3 - "$json" >> "$log" <<'PY'
import json, sys
rows = json.load(open(sys.argv[1]))
print("run\trequested\tactual\tfallback\tduration_s\tseconds\tframes_decoded\tframes_shown\tshown_fps_avg\tframes_late\taudio_underruns\tlateness_p50_ms\tlateness_p95_ms\tlateness_max_ms\tcpu_percent")
for r in rows:
    print("\t".join(str(r.get(k, "")) for k in [
        "run", "backend_requested", "backend_actual", "fallback_reason", "duration_s",
        "seconds", "frames_decoded", "frames_shown", "shown_fps_avg", "frames_late",
        "audio_underruns", "lateness_p50_ms", "lateness_p95_ms", "lateness_max_ms", "cpu_percent",
    ]))
PY
fi

if [ "$fail" -ne 0 ]; then
  echo "playback-metrics FAIL (see $log)"
  exit 1
fi
echo "playback-metrics OK: $(python3 -c 'import json,sys; print(len(json.load(open(sys.argv[1]))))' "$json") runs -> $log, $json"
exit 0
