#!/usr/bin/env bash
# Wave-2 interactive E2E: drives a real offscreen editroom-app window through
# `--script` (keys, timeline drags/trim, inspector grade/look, transition,
# text, Magic preview+apply, save, open, composed export), asserting against
# the session's JSON snapshot and capturing screenshots at key steps.
#
#   scripts/e2e-p2.sh
#   CARGO_JOBS=2 scripts/e2e-p2.sh
#   E2E_OUT_DIR=docs/evidence/p2/e2e scripts/e2e-p2.sh   another evidence dir
#
# Writes <E2E_OUT_DIR>/e2e.log and <E2E_OUT_DIR>/shots/*.png (default
# docs/evidence/p2/ui; full-resolution offscreen PNGs). Needs macOS/Metal +
# ffmpeg/ffprobe + the GPUI build prerequisites (AGENTS.md §11). Test media is
# generated into the worktree's target dir (never committed).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"

# Linux without an X display: the frame capture needs an X server; re-run
# under Xvfb (1600x1000, the size scripts/linux-xvfb-capture.sh uses).
if [ "$(uname -s)" = "Linux" ] && [ -z "${DISPLAY:-}" ]; then
  if command -v xvfb-run > /dev/null 2>&1; then
    exec xvfb-run -a -s "-screen 0 1600x1000x24" "$repo/scripts/e2e-p2.sh"
  fi
  echo "e2e-p2: no DISPLAY and no xvfb-run; the Linux capture path needs an X server" >&2
  exit 2
fi
out="${E2E_OUT_DIR:-docs/evidence/p2/ui}"
shots="$out/shots"
# Snapshot the tree state before this run writes anything, so the evidence
# directory itself is not counted as an uncommitted change.
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
mkdir -p "$shots"
# Remove stale captures so the checked-in set is exactly this run's shots.
rm -f "$shots"/*.png

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/e2e-p2"
rm -rf "$work"
mkdir -p "$work"

find_ff() {
  for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
    if [ -x "$candidate" ]; then echo "$candidate"; return 0; fi
  done
  command -v ffmpeg 2>/dev/null || true
}
ffmpeg_bin="$(find_ff)"
if [ -z "$ffmpeg_bin" ]; then
  echo "e2e-p2: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "e2e-p2: ffprobe not found" >&2
  exit 1
fi

# 1. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "e2e-p2 FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "e2e-p2 FAIL: app binary missing at $app" >&2
  exit 1
fi

# 2. Small test fixtures (test data only; never committed).
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "testsrc2=size=320x180:rate=30" -t 4 -c:v libx264 -pix_fmt yuv420p -g 30 \
  "$work/clip1.mp4" || { echo "e2e-p2: fixture clip1 failed"; exit 1; }
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "smptebars=size=320x180:rate=30" -t 2 -c:v libx264 -pix_fmt yuv420p -g 30 \
  "$work/clip2.mp4" || { echo "e2e-p2: fixture clip2 failed"; exit 1; }
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "sine=frequency=440:sample_rate=48000" -t 3 -ac 2 -c:a pcm_s16le \
  "$work/tone.wav" || { echo "e2e-p2: fixture tone failed"; exit 1; }

# 3. The script (paths substituted into the work dir).
script="$work/e2e.txt"
cat > "$script" <<SCRIPT

# i18n: pin the interface language so status/snapshot checks stay English on
# any host OS language (app.language is a settings file key).
setting-set app.language en
assert ui.i18n.language=en
# initial project: clip1 (4s V1), clip2 (2s V1), tone (3s A1)
save $work/base.room
assert clip_count=3
search clip1
assert search.query=clip1
assert search.degraded=true
assert search.hit_count=1
search ""
shot 01_initial
select 0
command snapping
drag-edge 0 tail 2.5
assert clips.0.duration=2.5
assert clips.0.start=0
shot 02_after_trim
drag-clip 1 0.5
assert clips.1.start=4.5
click-clip 1
seek 5
key cmd-k
assert clip_count=4
key cmd-z
assert clip_count=3
key shift-cmd-z
assert clip_count=4
# sticky trim: dragging clip 1's tail 0.2 s left (5.0 -> 4.8) carries the
# touching following clip (clip 3, v2b) to 4.8; undo restores both.
command sticky
drag-edge 1 tail 4.8
assert clips.1.duration=0.3
assert clips.3.start=4.8
key cmd-z
assert clips.1.duration=0.5
assert clips.3.start=5
command sticky
select 0
seek 1
shot 03_before_grade
grade exposure 0.8
assert grade.exposure=0.8
look "Golden hour"
assert grade.look=Golden hour
compare-shot 03_before_grade 0.2
shot 04_after_grade
select 1
seek 5
command addDissolve
assert clips.3.transition=dissolve
seek 0
command addText
assert clip_count=5
assert clips.4.kind=text
assert clips.4.start=0
assert clips.4.duration=5
drag-edge 4 tail 7.5
assert clips.4.duration=7.5
seek 1.5
shot 05_transition_text
prompt add a marker at 0:02 Intro
assert magic.planned=true
assert magic.steps=1
shot 06_magic_preview
magic-apply
assert marker_count=1
assert markers.0.time=2
assert magic.planned=false
save $work/final.room
assert-exists $work/final.room
command export
assert ui.export.format=video
assert ui.export.extension=mp4
shot 07_export_sheet
key escape
export-set shape vertical
export-set loudness -14
export-set container mp4
export $work/out_vertical.mp4
assert export.state=done
assert-exists $work/out_vertical.mp4
open $work/final.room
assert clip_count=5
select 0
assert grade.exposure=0.8
assert clips.3.transition=dissolve
assert marker_count=1
shot 08_final
# in/out range export (1..3 s): the range path must re-encode (not copy).
seek 1
command setIn
seek 3
command setOut
export-set range inout
export $work/out_range.mp4
assert export.state=done
assert-exists $work/out_range.mp4
# WAV Audio format: 48 kHz 24-bit stereo PCM of the in/out range (1..3 s),
# with the loudness target from the sheet (-14 LUFS) and WAV's -1.1 dBTP
# ceiling. The path extension follows the format.
export-set format wav
assert ui.export.format=wav
assert ui.export.extension=wav
export $work/out_audio.wav
assert export.state=done
assert-exists $work/out_audio.wav
# FCPXML Timeline: hidden in the Format menu until the file-based
# export.fcpxmlEnabled switch is on (Settings panel; no env switch).
setting-set export.fcpxmlEnabled true
assert ui.settings.values.export.fcpxmlEnabled=true
export-set format fcpxml
assert ui.export.format=fcpxml
assert ui.export.extension=fcpxml
export $work/out_timeline.fcpxml
assert export.state=done
assert-exists $work/out_timeline.fcpxml
# The WAV and FCPXML export sheets render their own option sets (no
# resolution/shape/quality/crop rows, no crop frame; WAV summary / FCPXML
# summary box instead of the reframe preview).
command export
assert ui.export.open=true
export-set format wav
assert ui.export.format=wav
assert ui.export.crops=false
shot 09_export_wav
export-set format fcpxml
assert ui.export.format=fcpxml
assert ui.export.crops=false
shot 10_export_fcpxml
key escape
SCRIPT

# 4. Run the app with the script and an isolated settings file (never the
# user's real settings; the settings file is a behaviour-switch location, not
# a behaviour switch).
settings_path="$work/settings.json"
rm -f "$settings_path"
# Linux: gpui 0.3.0 cannot read a frame back (render_to_image is not
# implemented there), so the script driver's `shot` / `compare-shot` steps
# would fail at the first shot and stop the script. Run a translated copy
# (scripts/lib/x11-capture.sh): shots become waits and the X root window is
# grabbed as the script reaches them; the macOS path runs the script as is.
shots_plan="$work/shots-plan.tsv"
run_script="$script"
linux_x11=0
if [ "$(uname -s)" = "Linux" ]; then
  # shellcheck source=lib/x11-capture.sh
  . "$repo/scripts/lib/x11-capture.sh"
  missing="$(x11_capture_tools)"
  if [ -n "$missing" ]; then
    # shellcheck disable=SC2086  # one tool per line -> one line in the message
    echo "e2e-p2 FAIL: the Linux capture path needs $(printf '%s ' $missing)(x11-utils imagemagick ffmpeg)" >&2
    exit 1
  fi
  if ! x11_require_display; then
    echo "e2e-p2 FAIL: no usable X display" >&2
    exit 1
  fi
  x11_e2e_prepare_script "$script" "$work/e2e-linux.txt" "$shots_plan"
  run_script="$work/e2e-linux.txt"
  : > "$work/shots-watch.log"
  rm -f "$work/compare-"*.png
  linux_x11=1
fi

log="$out/e2e.log"
: > "$log"
{
  echo "# P2 UI E2E — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git HEAD: $head_sha"
  echo "uncommitted files: $uncommitted"
  echo "E2E_OUT_DIR: $out"
  echo "app: $app"
  echo "script: $script"
  echo "settings file (isolated): $settings_path"
  echo "shots: $shots"
  echo "lock state: $(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")' 2>/dev/null || echo unknown)"
  echo
  echo "## script"
  cat "$script"
  echo
} >> "$log"

set +e
EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 --stats \
  --import "$work/clip1.mp4" --import "$work/clip2.mp4" --import "$work/tone.wav" --append \
  --script "$run_script" --capture-dir "$shots" \
  > "$work/stdout.txt" 2> "$work/stderr.txt" &
app_pid=$!
watch_pid=""
if [ "$linux_x11" = "1" ]; then
  x11_wait_window "editroom-rs" 60 0.5
  x11_e2e_watch_shots "$work/stderr.txt" "$shots_plan" "$shots" "$work" "$app_pid" &
  watch_pid=$!
fi
wait "$app_pid"
app_rc=$?
if [ -n "$watch_pid" ]; then
  wait "$watch_pid"
fi
set -e
{
  echo "## run"
  echo "exit=$app_rc"
  echo "--- stderr ---"
  cat "$work/stderr.txt"
  echo "--- end stderr ---"
  echo "stdout bytes: $(wc -c < "$work/stdout.txt" | tr -d ' ')"
  if [ -s "$work/stdout.txt" ]; then
    echo "--- stdout (must be empty) ---"
    cat "$work/stdout.txt"
    echo "--- end stdout ---"
  fi
  if [ "$linux_x11" = "1" ]; then
    echo "linux capture: script translated (shot -> wait + X root grab), see below"
    echo "--- translated script ($run_script) ---"
    cat "$run_script"
    echo "--- end translated script ---"
    echo "--- X root grabs (step kind name YMAX verdict) ---"
    cat "$work/shots-watch.log" 2>/dev/null
    echo "--- end X root grabs ---"
  fi
  echo
} >> "$log"

# Linux: finish the compare-shot steps the driver could not run (it compares
# the current frame with the earlier shot; here both are X root grabs).
compare_fail=0
shots_fail=0
if [ "$linux_x11" = "1" ]; then
  x11_e2e_compare_shots "$shots_plan" "$shots" "$work" "$log" || compare_fail=1
  # The driver's own per-shot check (distinct_colors >= 12) does not run on
  # the translated script; the watcher recorded each grab's verdict instead
  # (YMAX >= 32). Fail on any BLANK / skipped / missed row, or when not
  # every planned capture has a nonblank record.
  x11_e2e_check_shots "$shots_plan" "$work/shots-watch.log" || shots_fail=1
fi

fail=$compare_fail
if [ "$shots_fail" -ne 0 ]; then
  fail=1
fi
if [ "$app_rc" -ne 0 ]; then
  echo "e2e-p2 FAIL: app exit $app_rc"
  fail=1
fi
if [ -s "$work/stdout.txt" ]; then
  echo "e2e-p2 FAIL: stdout was not clean"
  fail=1
fi

# 5. Verify the composed export (shape/loudness/container path really ran).
out_video="$work/out_vertical.mp4"
ffprobe_txt="$work/ffprobe.txt"
{
  echo "## exported file"
  ls -l "$out_video" 2>&1
  "$ffprobe_bin" -v error -show_entries format=duration,size,format_name \
    -show_entries stream=index,codec_type,codec_name,width,height,sample_rate,channels \
    -of default=nw=1 "$out_video" 2>&1
} > "$ffprobe_txt"
cat "$ffprobe_txt" >> "$log"

if [ ! -f "$out_video" ]; then
  echo "e2e-p2 FAIL: $out_video missing"
  fail=1
else
  dims="$("$ffprobe_bin" -v error -select_streams v:0 -show_entries stream=width,height -of csv=p=0 "$out_video" 2>/dev/null)"
  # The project sequence is 1920x1080 (Editor::empty), so vertical 9:16 is
  # 1080x1920.
  if [ "$dims" != "1080,1920" ]; then
    echo "e2e-p2 FAIL: expected vertical 1080x1920, got $dims"
    fail=1
  fi
  has_audio="$("$ffprobe_bin" -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$out_video" 2>/dev/null)"
  if [ -z "$has_audio" ]; then
    echo "e2e-p2 FAIL: exported file has no audio stream (loudness mix missing)"
    fail=1
  fi
  # EBU R128 integrated loudness of the exported audio (the sheet asked for
  # -14 LUFS; the DSP stage normalises before the AAC mux).
  loud="$("$ffmpeg_bin" -hide_banner -nostats -i "$out_video" -filter_complex ebur128 -f null - 2>&1 | awk '/Integrated loudness:/{flag=1} flag && /I:/{print $2; exit}')"
  echo "measured integrated loudness: ${loud:-<none>} LUFS (target -14)" >> "$log"
  if [ -z "$loud" ]; then
    echo "e2e-p2 FAIL: could not measure exported audio loudness"
    fail=1
  else
    ok_loud="$(python3 -c "print(1 if -18.0 <= float('$loud') <= -10.0 else 0)")"
    if [ "$ok_loud" != "1" ]; then
      echo "e2e-p2 FAIL: loudness $loud LUFS is not near the -14 LUFS target"
      fail=1
    fi
  fi
fi

# 5b. Verify the in/out range export: 1..3 s → ~2 s, same vertical shape and
# audio stream (range mux re-encodes instead of stream-copying).
range_video="$work/out_range.mp4"
{
  echo
  echo "## range export (in=1s out=3s)"
  ls -l "$range_video" 2>&1
  "$ffprobe_bin" -v error -show_entries format=duration,size \
    -show_entries stream=index,codec_type,codec_name,width,height \
    -of default=nw=1 "$range_video" 2>&1
} >> "$log"
if [ ! -f "$range_video" ]; then
  echo "e2e-p2 FAIL: $range_video missing"
  fail=1
else
  range_dur="$("$ffprobe_bin" -v error -show_entries format=duration -of csv=p=0 "$range_video" 2>/dev/null)"
  range_dims="$("$ffprobe_bin" -v error -select_streams v:0 -show_entries stream=width,height -of csv=p=0 "$range_video" 2>/dev/null)"
  range_audio="$("$ffprobe_bin" -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$range_video" 2>/dev/null)"
  echo "range export: duration=$range_dur dims=$range_dims audio=$range_audio" >> "$log"
  ok_range="$(python3 -c "import sys; d=float('${range_dur:-0}'); print(1 if 1.7 <= d <= 2.3 else 0)" 2>/dev/null || echo 0)"
  if [ "$ok_range" != "1" ]; then
    echo "e2e-p2 FAIL: range export duration $range_dur is not ~2.0s (in=1 out=3)"
    fail=1
  fi
  if [ "$range_dims" != "1080,1920" ]; then
    echo "e2e-p2 FAIL: range export dims expected 1080,1920 got $range_dims"
    fail=1
  fi
  if [ -z "$range_audio" ]; then
    echo "e2e-p2 FAIL: range export has no audio stream"
    fail=1
  fi
fi

# 5c. Verify the WAV Audio export: 48 kHz 24-bit stereo PCM (pcm_s24le),
# 2 s for the in/out range, normalized to the -14 LUFS target.
out_wav="$work/out_audio.wav"
{
  echo
  echo "## WAV audio export (format wav, range 1..3 s)"
  ls -l "$out_wav" 2>&1
  "$ffprobe_bin" -v error -show_entries format=duration,size,format_name \
    -show_entries stream=index,codec_type,codec_name,sample_rate,channels,bits_per_sample \
    -of default=nw=1 "$out_wav" 2>&1
} >> "$log"
if [ ! -f "$out_wav" ]; then
  echo "e2e-p2 FAIL: $out_wav missing"
  fail=1
else
  wav_codec="$("$ffprobe_bin" -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$out_wav" 2>/dev/null)"
  wav_rate="$("$ffprobe_bin" -v error -select_streams a:0 -show_entries stream=sample_rate -of csv=p=0 "$out_wav" 2>/dev/null)"
  wav_channels="$("$ffprobe_bin" -v error -select_streams a:0 -show_entries stream=channels -of csv=p=0 "$out_wav" 2>/dev/null)"
  wav_dur="$("$ffprobe_bin" -v error -show_entries format=duration -of csv=p=0 "$out_wav" 2>/dev/null)"
  echo "wav export: codec=$wav_codec rate=$wav_rate channels=$wav_channels duration=$wav_dur" >> "$log"
  if [ "$wav_codec" != "pcm_s24le" ]; then
    echo "e2e-p2 FAIL: WAV codec expected pcm_s24le, got ${wav_codec:-<none>}"
    fail=1
  fi
  if [ "$wav_rate" != "48000" ] || [ "$wav_channels" != "2" ]; then
    echo "e2e-p2 FAIL: WAV expected 48000 Hz stereo, got $wav_rate Hz / $wav_channels ch"
    fail=1
  fi
  if ! python3 -c 'import struct, sys
d = open(sys.argv[1], "rb").read()
tag, ch, rate, _br, align, bits = struct.unpack("<HHIIHH", d[20:36])
assert d[0:4] == b"RIFF" and d[8:12] == b"WAVE" and d[12:16] == b"fmt "
assert tag == 1 and ch == 2 and rate == 48000 and bits == 24 and align == 6, (tag, ch, rate, bits, align)
assert d[36:40] == b"data" and struct.unpack("<I", d[40:44])[0] == len(d) - 44
assert len(d) - 44 == round(float(sys.argv[2]) * 48000) * 6' "$out_wav" "$wav_dur" 2>/dev/null; then
    echo "e2e-p2 FAIL: WAV header is not a 44-byte 24-bit PCM header (tag 1, 48 kHz, stereo)"
    fail=1
  fi
  ok_wav_dur="$(python3 -c "import sys; d=float('${wav_dur:-0}'); print(1 if 1.7 <= d <= 2.3 else 0)" 2>/dev/null || echo 0)"
  if [ "$ok_wav_dur" != "1" ]; then
    echo "e2e-p2 FAIL: WAV duration $wav_dur is not ~2.0s (range in=1 out=3)"
    fail=1
  fi
  wav_loud="$("$ffmpeg_bin" -hide_banner -nostats -i "$out_wav" -filter_complex ebur128 -f null - 2>&1 | awk '/Integrated loudness:/{flag=1} flag && /I:/{print $2; exit}')"
  echo "wav measured integrated loudness: ${wav_loud:-<none>} LUFS (target -14)" >> "$log"
  if [ -z "$wav_loud" ]; then
    echo "e2e-p2 FAIL: could not measure the WAV's loudness"
    fail=1
  else
    ok_wav_loud="$(python3 -c "print(1 if -18.0 <= float('$wav_loud') <= -10.0 else 0)")"
    if [ "$ok_wav_loud" != "1" ]; then
      echo "e2e-p2 FAIL: WAV loudness $wav_loud LUFS is not near the -14 LUFS target"
      fail=1
    fi
  fi
fi

# 5d. Verify the FCPXML Timeline export: FCPXML 1.10 UTF-8, the event named
# after the output's stem, references to the imported source media and the
# in/out range (1..3 s → a 2 s sequence on the 30 fps 1001/30000 s grid).
out_xml="$work/out_timeline.fcpxml"
{
  echo
  echo "## FCPXML timeline export (format fcpxml, range 1..3 s)"
  ls -l "$out_xml" 2>&1
  head -n 30 "$out_xml" 2>&1
} >> "$log"
if [ ! -f "$out_xml" ]; then
  echo "e2e-p2 FAIL: $out_xml missing"
  fail=1
else
  if ! grep -q '<fcpxml version="1.10">' "$out_xml" || ! grep -q '<!DOCTYPE fcpxml>' "$out_xml"; then
    echo "e2e-p2 FAIL: FCPXML header missing"
    fail=1
  fi
  if ! grep -q '<event name="out_timeline">' "$out_xml"; then
    echo "e2e-p2 FAIL: FCPXML event is not named after the output stem"
    fail=1
  fi
  if ! grep -q 'kind="original-media" src="file://.*clip1.mp4"' "$out_xml"; then
    echo "e2e-p2 FAIL: FCPXML does not reference clip1.mp4"
    fail=1
  fi
  if ! grep -q '<sequence format="r1" duration="1001/500s"' "$out_xml"; then
    echo "e2e-p2 FAIL: FCPXML sequence is not the 2 s in/out range"
    fail=1
  fi
  if ! python3 -c 'import sys, xml.etree.ElementTree as ET; ET.parse(sys.argv[1])' "$out_xml" 2>/dev/null; then
    echo "e2e-p2 FAIL: FCPXML is not well-formed XML"
    fail=1
  fi
fi

# 6. Screenshot inventory (at most 10 full-resolution PNGs).
shot_count="$(find "$shots" -name '*.png' | wc -l | tr -d ' ')"
{
  echo
  echo "## screenshots"
  ls -l "$shots"/*.png 2>&1
  echo "shot_count=$shot_count"
} >> "$log"
if [ "$shot_count" -eq 0 ] || [ "$shot_count" -gt 10 ]; then
  echo "e2e-p2 FAIL: expected 1..=10 screenshots, got $shot_count"
  fail=1
fi

if [ "$compare_fail" -ne 0 ]; then
  echo "e2e-p2 FAIL: a compare-shot minimum was not reached on Linux (see $log)"
fi
if [ "$shots_fail" -ne 0 ]; then
  echo "e2e-p2 FAIL: a Linux capture is blank, skipped or missed (see $log)"
fi
if [ "$fail" -ne 0 ]; then
  echo "e2e-p2 FAIL (see $log)"
  exit 1
fi
echo "e2e-p2 OK: $(grep -c 'script \[' "$work/stderr.txt" || true) script steps, export $(ls -l "$out_video" | awk '{print $5}') bytes, $shot_count screenshots"
exit 0
