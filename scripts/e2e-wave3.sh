#!/usr/bin/env bash
# Wave-3 interactive E2E: drives a real offscreen editroom-app window through
# `--script`. Covers the Wave-3 route-A UI work on top of the Wave-2 suite:
#   - Settings panel / settings-file writes + external hot reload
#   - audio scrubbing switch + the scrubber path on a playhead drag
#   - Magic provider rows (local / remote status, connectivity error)
#   - colour wheel + grade sliders, transition controls (kind/duration/
#     direction/softness)
#   - inspector title style (string/font/weight/size/colour/position/
#     tracking/outline/shadow) and geometry (scale/x/y/rotation/opacity/
#     blend) through the editor setters
#   - real `.cube` LUT loading: 3D and 1D files, an invalid file with the
#     error shown, and an export with vs without the LUT comparing pixels
#   - export cancel (the job stops and leaves no output)
#   - cut-to-beat on a 120 BPM click track, relink
#   - multiple project tabs: state and undo history survive switching
#
#   scripts/e2e-wave3.sh
#   CARGO_JOBS=2 scripts/e2e-wave3.sh
#   E2E_OUT_DIR=docs/evidence/p2/wave3-ui scripts/e2e-wave3.sh
#
# Writes <E2E_OUT_DIR>/e2e.log and <E2E_OUT_DIR>/shots/*.png (full-resolution
# offscreen PNGs). The settings file is isolated under the work tree's target
# dir via EDITROOM_SETTINGS_PATH (never the user's real settings file).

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
    exec xvfb-run -a -s "-screen 0 1600x1000x24" "$repo/scripts/e2e-wave3.sh"
  fi
  echo "e2e-wave3: no DISPLAY and no xvfb-run; the Linux capture path needs an X server" >&2
  exit 2
fi
out="${E2E_OUT_DIR:-docs/evidence/p2/wave3-ui}"
shots="$out/shots"
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
mkdir -p "$shots"
rm -f "$shots"/*.png

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/e2e-wave3"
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
  echo "e2e-wave3: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "e2e-wave3: ffprobe not found" >&2
  exit 1
fi

# 1. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "e2e-wave3 FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "e2e-wave3 FAIL: app binary missing at $app" >&2
  exit 1
fi

# 2. Fixtures (test data only; never committed).
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "testsrc2=size=320x180:rate=30" -t 4 -c:v libx264 -pix_fmt yuv420p -g 30 \
  "$work/clip1.mp4" || { echo "e2e-wave3: fixture clip1 failed"; exit 1; }
cp "$work/clip1.mp4" "$work/clip1b.mp4"
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "smptebars=size=320x180:rate=30" -t 2 -c:v libx264 -pix_fmt yuv420p -g 30 \
  "$work/clip2.mp4" || { echo "e2e-wave3: fixture clip2 failed"; exit 1; }
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "sine=frequency=440:sample_rate=48000" -t 3 -ac 2 -c:a pcm_s16le \
  "$work/tone.wav" || { echo "e2e-wave3: fixture tone failed"; exit 1; }
# 120 BPM click track (8 s — the beat detector needs more than 6 s of sound):
# a sharp 40 ms 1 kHz burst every 0.5 s.
"$ffmpeg_bin" -y -hide_banner -loglevel error -f lavfi \
  -i "aevalsrc='if(lt(mod(t\,0.5)\,0.04)\,0.9*sin(2*PI*1000*t)\,0)':s=48000:d=8" \
  -ac 2 -c:a pcm_s16le "$work/click.wav" || { echo "e2e-wave3: fixture click failed"; exit 1; }

# 3. .cube LUT fixtures: a 3D R/B swap, a 1D identity ramp, and a bad file.
cat > "$work/swap.cube" <<'CUBE'
TITLE "swap"
LUT_3D_SIZE 2
DOMAIN_MIN 0.0 0.0 0.0
DOMAIN_MAX 1.0 1.0 1.0
0 0 0
0 0 1
0 1 0
0 1 1
1 0 0
1 0 1
1 1 0
1 1 1
CUBE
cat > "$work/ramp.cube" <<'CUBE'
TITLE "ramp"
LUT_1D_SIZE 4
0.0 0.0 0.0
0.333 0.333 0.333
0.667 0.667 0.667
1.0 1.0 1.0
CUBE
cat > "$work/bad.cube" <<'CUBE'
LUT_3D_SIZE 2
not a number here
CUBE

settings_path="$work/settings.json"
rm -f "$settings_path"

# 4. The script.
script="$work/e2e.txt"
cat > "$script" <<SCRIPT
# ---- Settings panel / settings file: defaults, writes, hot reload --------
assert ui.settings.status_raw=missing
# i18n: pin the interface language so this script's English status-text
# assertions stay stable on any host OS language (app.language is a settings
# file key, not an environment variable).
setting-set app.language en
assert ui.i18n.language=en
assert ui.snapping=true
assert ui.settings.values.app.snapping=true
assert ui.settings.origin.app.snapping=default
setting-toggle app.snapping
assert ui.snapping=false
assert ui.settings.values.app.snapping=false
assert ui.settings.origin.app.snapping=file
assert ui.settings.status_raw=loaded
setting-set magic.baseUrl http://127.0.0.1:9/mcp
assert ui.settings.values.magic.baseUrl=http://127.0.0.1:9/mcp
assert ui.settings.origin.magic.baseUrl=file
setting-set mcp.port 48011
assert ui.settings.values.mcp.port=48011
setting-set analysis.whisperLanguage zh
assert ui.settings.values.analysis.whisperLanguage=zh
setting-reset mcp.port
assert ui.settings.values.mcp.port=47920
assert ui.settings.origin.mcp.port=default
# External edit of the file (bypasses Settings::set): next read hot-reloads.
setting-external app.skimming false
assert ui.settings.values.app.skimming=false
assert ui.settings.origin.app.skimming=file
assert ui.skimming=false
panel settings
shot 01_settings_panel
panel none
# ---- Audio scrubbing: switch + scrubber path -----------------------------
setting-toggle app.audioScrubbing
assert ui.audio_scrubbing=true
assert ui.settings.values.app.audioScrubbing=true
scrub 1.0
assert audio_scrub.enabled=true
assert audio_scrub.requests=1
setting-external app.audioScrubbing false
assert ui.audio_scrubbing=false
scrub 1.5
# The hot-reloaded switch is off in the UI, so the drag does not reach the
# scrubber at all (still one request) and the output stream was closed on
# the next refresh.
assert audio_scrub.requests=1
assert audio_scrub.enabled=false
assert audio_scrub.device=not_opened
assert audio_scrub.status=off
# ---- Magic provider rows: local / remote status + connectivity error -----
assert magic.providers.0.name=local
assert magic.providers.0.remote=false
assert magic.providers.0.available=true
assert magic.providers.1.name=openai-compat
# magic.baseUrl is a local endpoint right now, so the provider is local.
assert magic.providers.1.remote=false
magic-check local
assert magic.provider_check.name=local
assert magic.provider_check.ok=true
# magic.baseUrl is a local endpoint (127.0.0.1:9): an unreachable port is a
# connectivity error shown in the Magic panel.
magic-check openai-compat
assert magic.provider_check.name=openai-compat
assert magic.provider_check.ok=false
panel magic
shot 02_magic_provider
panel none
setting-reset magic.baseUrl
# A magic.* change clears the old check result before the next check.
assert magic.provider_check=null
magic-check openai-compat
assert magic.provider_check.ok=false
# Back to the official endpoint: the provider row refreshes to remote.
assert magic.providers.1.remote=true
# ---- Grade sliders / colour wheel + transition controls ------------------
save $work/base.room
assert clip_count=4
select 0
seek 1
wheel shadows 0.3 -0.2
assert grade.shadows.0=0.3
assert grade.shadows.1=-0.2
grade exposure 0.5
assert grade.exposure=0.5
look "Golden hour"
assert grade.look=Golden hour
select 1
seek 4
command addDissolve
assert clips.1.transition=dissolve
transition-duration 1.5
assert transition.duration=1.5
transition-kind wipe
assert transition.kind=wipe
transition-direction rightToLeft
assert transition.direction=rightToLeft
transition-softness 0.4
assert transition.softness=0.4
# ---- Inspector: title text style (through Editor::set_text_*) -----------
seek 0
command addText
assert clip_count=5
select 4
assert clips.4.kind=text
seek 1.5
text-set string Hello Wave3
assert text.string=Hello Wave3
text-set font Helvetica
assert text.font_name=Helvetica
text-set bold false
assert text.bold=false
text-set size 150
assert text.size=150
text-set color #FF8000
text-set x 0.25
assert text.x=0.25
text-set y 0.4
assert text.y=0.4
text-set tracking 12.5
assert text.tracking=12.5
text-set outline true
assert text.outline_on=true
text-set shadow true
assert text.shadow_on=true
inspector-scroll 180
shot 03_text_style
inspector-scroll 0
# ---- Inspector: geometry (through Editor::set_transform*/opacity/blend) --
select 0
seek 1
transform-set scale 1.5
assert transform.scale=1.5
transform-set x 0.1
transform-set y -0.05
assert transform.x=0.1
assert transform.y=-0.05
transform-set rotation 15
assert transform.rotation=15
transform-set opacity 75
assert transform.opacity=0.75
transform-set blend multiply
assert transform.blend_mode=Multiply
assert transform.blend=Multiply
inspector-scroll 780
shot 04_transform
inspector-scroll 0
# ---- Real .cube LUT files: 3D, 1D, invalid ------------------------------
select 0
lut $work/swap.cube
assert grade.look=$work/swap.cube
assert lut.ok=true
assert lut.summary=swap · 3D · size 2
assert ui.lut_error_present=false
lut $work/ramp.cube
assert grade.look=$work/ramp.cube
assert lut.ok=true
assert lut.summary=ramp · 1D · size 4
lut $work/bad.cube
assert ui.lut_error_present=true
assert grade.look=$work/ramp.cube
assert lut.ok=true
# Selecting another clip clears the stale error; the invalid file did not
# replace the look.
select 1
assert ui.lut_error_present=false
select 0
assert grade.look=$work/ramp.cube
lut $work/ramp.cube
assert ui.lut_error_present=false
assert ui.lut_path=$work/ramp.cube
lut $work/swap.cube
assert lut.summary=swap · 3D · size 2
assert ui.lut_path=$work/swap.cube
inspector-scroll 300
shot 05_lut
inspector-scroll 0
# Normal blend so the LUT-graded picture is visible over the black canvas
# (multiply over nothing renders black, which cannot show a LUT change).
transform-set blend normal
# ---- Export with and without the LUT (pixel comparison in the shell) -----
export-set shape original
export-set height 480
export $work/out_lut.mp4
assert export.state=done
assert-exists $work/out_lut.mp4
lut none
assert ui.lut_path=
export $work/out_nolut.mp4
assert export.state=done
assert-exists $work/out_nolut.mp4
lut $work/swap.cube
# ---- Export cancel: stops the job and leaves no output -------------------
export-cancel $work/cancelled.mp4
assert export.state=failed
assert export.message=export cancelled
# ---- Cut to Beat on the 120 BPM click track (clip 3) ---------------------
select 3
assert clips.3.kind=audio
# Sound clips have no picture: no GEOMETRY detail.
assert transform=null
command cutToBeat
assert-min clip_count=6
shot 06_cut_to_beat
# ---- Relink a library item to a new path ---------------------------------
relink 0 $work/clip1b.mp4
assert ui.status=Relinked to $work/clip1b.mp4
assert library.0.offline=false
# ---- Multiple project tabs: state and undo survive switching ------------
select 0
transform-set scale 2.0
assert transform.scale=2
save $work/final.room
assert-exists $work/final.room
tab-new
assert ui.tab_count=2
assert ui.active_tab=1
assert empty=true
assert clip_count=0
open $work/base.room
assert clip_count=4
assert empty=false
shot 07_second_tab
tab-switch 0
assert ui.active_tab=0
assert ui.tab_count=2
assert-min clip_count=6
select 0
assert transform.scale=2
key cmd-z
assert transform.scale=1.5
shot 08_two_tabs
command nextTab
assert ui.active_tab=1
assert clip_count=4
command previousTab
assert ui.active_tab=0
SCRIPT

# 5. Run the app with the isolated settings file.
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
    echo "e2e-wave3 FAIL: the Linux capture path needs $(printf '%s ' $missing)(x11-utils imagemagick ffmpeg)" >&2
    exit 1
  fi
  if ! x11_require_display; then
    echo "e2e-wave3 FAIL: no usable X display" >&2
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
  echo "# Wave-3 UI E2E — $(date '+%Y-%m-%d %H:%M:%S %z')"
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
  --import "$work/clip1.mp4" --import "$work/clip2.mp4" \
  --import "$work/tone.wav" --import "$work/click.wav" --append \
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
  echo "e2e-wave3 FAIL: app exit $app_rc"
  fail=1
fi
if [ -s "$work/stdout.txt" ]; then
  echo "e2e-wave3 FAIL: stdout was not clean"
  fail=1
fi

# 6. Settings file written by the app (panel path + external hot-reload edit).
{
  echo "## settings file ($settings_path)"
  cat "$settings_path" 2>&1
  echo
} >> "$log"
if [ ! -f "$settings_path" ]; then
  echo "e2e-wave3 FAIL: settings file was not written"
  fail=1
else
  python3 - "$settings_path" >> "$log" 2>&1 <<'PY'
import json, sys
p = sys.argv[1]
doc = json.load(open(p))
checks = [
    ("app.snapping", doc.get("app.snapping") is False),
    ("app.skimming", doc.get("app.skimming") is False),
    ("app.audioScrubbing", doc.get("app.audioScrubbing") is False),
    ("analysis.whisperLanguage", doc.get("analysis.whisperLanguage") == "zh"),
    ("mcp.port reset (absent)", "mcp.port" not in doc),
    ("magic.baseUrl reset (absent)", "magic.baseUrl" not in doc),
    ("no credential keys", not any(k in doc for k in ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "EDITROOM_MAGIC_LOCAL_KEY"))),
]
ok = True
for name, passed in checks:
    print(f"settings check {name}: {'ok' if passed else 'FAIL'}")
    ok = ok and passed
sys.exit(0 if ok else 1)
PY
  if [ $? -ne 0 ]; then
    echo "e2e-wave3 FAIL: settings file content check failed"
    fail=1
  fi
fi

# 7. Exports: the LUT really changed the rendered pixels; the cancelled export
# left no file.
{
  echo
  echo "## exports"
  ls -l "$work"/out_lut.mp4 "$work"/out_nolut.mp4 2>&1
  ls -l "$work/cancelled.mp4" 2>&1 || true
} >> "$log"
if [ -f "$work/cancelled.mp4" ]; then
  echo "e2e-wave3 FAIL: cancelled export left a file"
  fail=1
fi
for f in out_lut out_nolut; do
  if [ ! -f "$work/$f.mp4" ]; then
    echo "e2e-wave3 FAIL: $f.mp4 missing"
    fail=1
  else
    "$ffprobe_bin" -v error -show_entries format=duration,size \
      -show_entries stream=index,codec_type,codec_name,width,height \
      -of default=nw=1 "$work/$f.mp4" >> "$log" 2>&1
  fi
done
if [ -f "$work/out_lut.mp4" ] && [ -f "$work/out_nolut.mp4" ]; then
  "$ffmpeg_bin" -y -hide_banner -loglevel error -i "$work/out_lut.mp4" \
    -frames:v 1 -f rawvideo -pix_fmt rgb24 "$work/lut.rgb"
  "$ffmpeg_bin" -y -hide_banner -loglevel error -i "$work/out_nolut.mp4" \
    -frames:v 1 -f rawvideo -pix_fmt rgb24 "$work/nolut.rgb"
  diff_out="$(python3 - "$work/lut.rgb" "$work/nolut.rgb" <<'PY'
import sys
a = open(sys.argv[1], 'rb').read()
b = open(sys.argv[2], 'rb').read()
if len(a) != len(b) or not a:
    print("error shape", len(a), len(b))
    sys.exit(2)
total = 0
changed = 0
for i in range(0, len(a), 3):
    d = abs(a[i] - b[i]) + abs(a[i+1] - b[i+1]) + abs(a[i+2] - b[i+2])
    total += d
    if d > 12:
        changed += 1
mean = total / (len(a) / 3 * 3)
print(f"frames {len(a)} bytes, mean abs diff {total / len(a):.3f}/255, changed pixels {changed}/{len(a)//3}")
sys.exit(0 if total / len(a) >= 1.0 else 1)
PY
)"
  cmp_rc=$?
  echo "LUT export pixel comparison: $diff_out (rc=$cmp_rc)" >> "$log"
  if [ "$cmp_rc" -ne 0 ]; then
    echo "e2e-wave3 FAIL: LUT export did not change the rendered pixels ($diff_out)"
    fail=1
  fi
fi

# 8. Audio scrubbing device outcome (graceful degradation is accepted and
# recorded, both in the log and the status).
{
  echo
  echo "## audio scrubbing"
  if grep -q "audio scrubbing stream opened" "$work/stderr.txt"; then
    echo "device: default output stream opened (stream opened only; audibility not ear-verified)"
  elif grep -q "audio scrubbing unavailable" "$work/stderr.txt"; then
    echo "device: unavailable — degraded to silence:"
    grep "audio scrubbing unavailable" "$work/stderr.txt"
  else
    echo "device: scrub path not reached"
  fi
} >> "$log"

# 9. Screenshot inventory.
shot_count="$(find "$shots" -name '*.png' | wc -l | tr -d ' ')"
{
  echo
  echo "## screenshots"
  ls -l "$shots"/*.png 2>&1
  echo "shot_count=$shot_count"
} >> "$log"
if [ "$shot_count" -eq 0 ] || [ "$shot_count" -gt 10 ]; then
  echo "e2e-wave3 FAIL: expected 1..=10 screenshots, got $shot_count"
  fail=1
fi

if [ "$compare_fail" -ne 0 ]; then
  echo "e2e-wave3 FAIL: a compare-shot minimum was not reached on Linux (see $log)"
fi
if [ "$shots_fail" -ne 0 ]; then
  echo "e2e-wave3 FAIL: a Linux capture is blank, skipped or missed (see $log)"
fi
if [ "$fail" -ne 0 ]; then
  echo "e2e-wave3 FAIL (see $log)"
  exit 1
fi
echo "e2e-wave3 OK: $(grep -c 'script \[' "$work/stderr.txt" || true) script steps, $shot_count screenshots"
exit 0
