#!/usr/bin/env bash
# Wave-4 UI E2E: drives a real offscreen editroom-app window through
# `--script` and checks the exported pixels. Covers the Wave-4 route-U work:
#   - app.theme palettes (dark / grey / amber / light + system resolution),
#     Settings-panel path (`setting-set`), external hot reload, real repaint of
#     the whole window (ui.theme.* + shots)
#   - skimming: hovering the timeline previews a frame on the skimmer line and
#     never moves the playhead (`hover <s>`, ui.skim_time, playhead assert)
#   - export sheet crop centre (issue 7): export-set/reframe-drag, the crop
#     frame in the preview, and three exports from the same red|blue fixture
#     at centres (0.3,0.5) / (0.5,0.5) / (0.8,0.5) whose pixels prove the
#     different windows are really exported (ffprobe + colour means)
#   - the `--export-vertical` CLI flag (original parity: vertical 9:16 with
#     the crop centred at 0.3,0.5)
#   - Search panel on the real editroom-analysis providers: degraded first
#     (no provider configured), then the settings-file stamp rebuild picks up
#     the CLIP tagger and whisper CLI (hot reload), searches by content tag
#     and by transcript phrase, and shows progress/status lines
#
#   scripts/e2e-wave4.sh
#   CARGO_JOBS=2 scripts/e2e-wave4.sh
#   E2E_OUT_DIR=docs/evidence/p2/wave4-ui/e2e scripts/e2e-wave4.sh
#
# Needs the real analysis assets on the external disk (never in the repo; see
# docs/evidence/p2/wave3-analysis/REPORT.md); override the paths with
# ANALYSIS_MEDIA_DIR / CLIP_PYTHON / CLIP_MODEL_DIR / WHISPER_BIN /
# WHISPER_MODEL. Writes <E2E_OUT_DIR>/e2e.log and <E2E_OUT_DIR>/shots/*.png.
# The settings file is isolated under the work tree's target dir via
# EDITROOM_SETTINGS_PATH (a file location, never the user's real file).

set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
jobs="${CARGO_JOBS:-2}"
out="${E2E_OUT_DIR:-docs/evidence/p2/wave4-ui/e2e}"
shots="$out/shots"
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
mkdir -p "$shots"
rm -f "$shots"/*.png

analysis_media="${ANALYSIS_MEDIA_DIR:-/Volumes/DataExt/tmp/analysis-bench/media}"
clip_python="${CLIP_PYTHON:-/Volumes/DataExt/tmp/analysis-bench/clip-venv/bin/python}"
clip_model_dir="${CLIP_MODEL_DIR:-/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32}"
whisper_bin="${WHISPER_BIN:-/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli}"
whisper_model="${WHISPER_MODEL:-/Volumes/DataExt/tmp/models/whisper/ggml-base.en.bin}"

missing=""
for f in "$analysis_media/slideshow.mp4" "$analysis_media/speech_en.wav" "$clip_python" \
         "$clip_model_dir/onnx/model_quantized.onnx" "$whisper_bin" "$whisper_model"; do
  [ -e "$f" ] || missing="$missing $f"
done
if [ -n "$missing" ]; then
  echo "e2e-wave4: real analysis assets missing:$missing" >&2
  echo "  (see docs/evidence/p2/wave3-analysis/REPORT.md; override ANALYSIS_MEDIA_DIR/CLIP_*/WHISPER_*)" >&2
  exit 1
fi

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/e2e-wave4"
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
  echo "e2e-wave4: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "e2e-wave4: ffprobe not found" >&2
  exit 1
fi

# 1. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "e2e-wave4 FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "e2e-wave4 FAIL: app binary missing at $app" >&2
  exit 1
fi

# 2. Fixtures: a left-red / right-blue 16:9 clip whose 9:16 crops at the two
# centres are unmistakably different (left crop red, right crop blue).
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "color=c=red:s=160x180:r=30:d=2" \
  -f lavfi -i "color=c=blue:s=160x180:r=30:d=2" \
  -filter_complex "[0:v][1:v]hstack=inputs=2,format=yuv420p" \
  -c:v libx264 -pix_fmt yuv420p -g 30 "$work/redblue.mp4" \
  || { echo "e2e-wave4: fixture redblue failed"; exit 1; }
cp "$analysis_media/slideshow.mp4" "$work/slideshow.mp4" 2>/dev/null || true
cp "$analysis_media/speech_en.wav" "$work/speech_en.wav" 2>/dev/null || true

settings_path="$work/settings.json"
rm -f "$settings_path"
cache_dir="$work/analysis-cache"
rm -rf "$cache_dir"

system_look="$(if [ "$(defaults read -g AppleInterfaceStyle 2>/dev/null || true)" = "Dark" ]; then echo dark; else echo light; fi)"
room="$work/wave4.room"

# 3. The main script.
script="$work/e2e.txt"
cat > "$script" <<SCRIPT

# i18n: pin the interface language so status/snapshot checks stay English on
# any host OS language (app.language is a settings file key).
setting-set app.language en
assert ui.i18n.language=en
# ---- app.theme: default dark (as the original), palettes, hot reload ------
assert ui.theme.choice=dark
assert ui.theme.system=$system_look
assert ui.theme.resolved=dark
assert ui.theme.background=#0A0A0A
assert ui.theme.panel=#111111
shot 01_theme_dark
setting-set app.theme grey
assert ui.theme.resolved=grey
assert ui.theme.background=#1C1C1C
assert ui.theme.panel=#232323
shot 02_theme_grey
setting-set app.theme amber
assert ui.theme.resolved=amber
assert ui.theme.background=#100B06
assert ui.theme.text=#F7E7CF
shot 03_theme_amber
# An external edit of the file (bypasses Settings::set) hot-reloads too.
setting-external app.theme light
assert ui.theme.choice=light
assert ui.theme.resolved=light
assert ui.theme.background=#E3E3E0
assert ui.theme.panel=#F4F4F2
shot 04_theme_light
# system follows the OS appearance (the original's auto).
setting-set app.theme system
assert ui.theme.choice=system
assert ui.theme.resolved=$system_look
# Resetting removes the key: back to the default, dark (original ?? .dark).
setting-reset app.theme
assert ui.theme.choice=dark
assert ui.theme.resolved=dark
assert ui.theme.background=#0A0A0A
# ---- Skimming: hover previews on the skimmer line, playhead stays ---------
seek 1
assert playhead=1
hover 3
assert playhead=1
assert ui.skim_time=3
shot 05_skim_line
seek 1.5
assert playhead=1.5
assert ui.skim_time=null
# ---- Export sheet: crop centre (issue 7) ----------------------------------
command export
assert ui.export.open=true
assert ui.export.shape=original
assert ui.export.crops=false
shot 06_export_original
export-set shape vertical
export-set height 360
assert ui.export.shape=vertical
assert ui.export.crops=true
assert ui.export.output.0=360
assert ui.export.output.1=640
assert ui.export.reframe.0=0.5
shot 07_export_vertical
# Drag the crop frame 72 preview pixels left = 0.2 of the 360 px picture.
reframe-drag -72 0
assert ui.export.reframe.0=0.3
assert ui.export.reframe.1=0.5
shot 08_export_crop_left
seek 0
export $work/out_left.mp4
assert export.state=done
export-set reframe 0.8,0.5
assert ui.export.reframe.0=0.8
shot 09_export_crop_right
export $work/out_right.mp4
assert export.state=done
export-set reframex 0.5
assert ui.export.reframe.0=0.5
export $work/out_mid.mp4
assert export.state=done
# ---- Search: degraded without providers ------------------------------------
panel search
search redblue
assert search.degraded=true
assert search.tagger_available=false
assert search.transcript_available=false
assert search.hit_count=1
assert search.searched_tags=false
shot 10_search_degraded
# ---- Search: hot-reload the real analysis providers (settings stamp) ------
setting-external analysis.cacheDir $cache_dir
setting-external analysis.whisperBin $whisper_bin
setting-external analysis.whisperModel $whisper_model
setting-external analysis.whisperLanguage en
setting-external analysis.taggerArgs "$repo/scripts/analysis-clip-tagger.py --model-dir $clip_model_dir --input {input} --duration {duration} --times {times} --frames {frames}"
setting-external analysis.taggerCmd $clip_python
wait 200
assert search.tagger_available=true
assert search.transcript_available=true
assert search.analyzing=false
assert search.analyzed=3
assert search.note_count=0
search mountain
assert search.degraded=false
assert search.searched_tags=true
assert search.searched_transcript=true
assert-min search.hit_count=1
assert search_view.hits.0.name=slideshow
assert search_view.hits.0.sources=["tags"]
shot 11_search_tags
search "quick brown"
assert search.degraded=false
assert search.hit_count=1
assert search_view.hits.0.name=speech_en
assert search_view.hits.0.sources=["transcript"]
shot 12_search_transcript
panel none
save $room
assert-exists $room
SCRIPT

log="$out/e2e.log"
: > "$log"
{
  echo "# Wave-4 UI E2E — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git HEAD: $head_sha"
  echo "uncommitted files: $uncommitted"
  echo "E2E_OUT_DIR: $out"
  echo "app: $app"
  echo "script: $script"
  echo "settings file (isolated): $settings_path"
  echo "analysis cache (isolated): $cache_dir"
  echo "shots: $shots"
  echo "system look: $system_look"
  echo "lock state: $(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")' 2>/dev/null || echo unknown)"
  echo
  echo "## script"
  cat "$script"
  echo
} >> "$log"

set +e
EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 --stats \
  --import "$work/redblue.mp4" --import "$work/slideshow.mp4" --import "$work/speech_en.wav" --append \
  --script "$script" --capture-dir "$shots" \
  > "$work/stdout.txt" 2> "$work/stderr.txt"
app_rc=$?
{
  echo "## run"
  echo "exit=$app_rc"
  echo "--- stderr ---"
  cat "$work/stderr.txt"
  echo "--- end stderr ---"
  echo "stdout bytes: $(wc -c < "$work/stdout.txt" | tr -d ' ')"
  echo
} >> "$log"

fail=0
if [ "$app_rc" -ne 0 ]; then
  echo "e2e-wave4 FAIL: app exit $app_rc"
  fail=1
fi
if [ -s "$work/stdout.txt" ]; then
  echo "e2e-wave4 FAIL: stdout was not clean"
  fail=1
fi

# 4. The --export-vertical CLI flag (original parity): the export sheet opens
# on the vertical shape with the crop centred at (0.3, 0.5).
vert_script="$work/vertical-flag.txt"
cat > "$vert_script" <<'SCRIPT'
command export
assert ui.export.open=true
assert ui.export.shape=vertical
assert ui.export.crops=true
assert ui.export.reframe.0=0.3
assert ui.export.reframe.1=0.5
assert ui.export.output.1=1920
shot 13_export_vertical_flag
SCRIPT
set +e
EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 \
  --open "$room" --export-vertical --script "$vert_script" --capture-dir "$shots" \
  > "$work/vert-stdout.txt" 2> "$work/vert-stderr.txt"
vert_rc=$?
{
  echo "## run 2 (--open room --export-vertical)"
  echo "exit=$vert_rc"
  echo "--- stderr ---"
  cat "$work/vert-stderr.txt"
  echo "--- end stderr ---"
  echo "stdout bytes: $(wc -c < "$work/vert-stdout.txt" | tr -d ' ')"
  echo
} >> "$log"
if [ "$vert_rc" -ne 0 ]; then
  echo "e2e-wave4 FAIL: --export-vertical run exit $vert_rc"
  fail=1
fi
if [ -s "$work/vert-stdout.txt" ]; then
  echo "e2e-wave4 FAIL: --export-vertical stdout was not clean"
  fail=1
fi

# 5. Exports: shape/duration via ffprobe, and pixels proving the crop centre
# really selects the window (left crop red, right crop blue, middle both).
{
  echo
  echo "## exports"
  ls -l "$work"/out_left.mp4 "$work"/out_right.mp4 "$work"/out_mid.mp4 2>&1
} >> "$log"
for f in out_left out_right out_mid; do
  if [ ! -f "$work/$f.mp4" ]; then
    echo "e2e-wave4 FAIL: $f.mp4 missing"
    fail=1
    continue
  fi
  "$ffprobe_bin" -v error -select_streams v:0 -show_entries stream=codec_name,width,height \
    -show_entries format=duration -of default=nw=1 "$work/$f.mp4" >> "$log" 2>&1
  dims="$("$ffprobe_bin" -v error -select_streams v:0 -show_entries stream=width,height -of csv=p=0 "$work/$f.mp4" | tr -d '\r')"
  if [ "$dims" != "360,640" ]; then
    echo "e2e-wave4 FAIL: $f.mp4 is $dims, expected 360,640"
    fail=1
  fi
  "$ffmpeg_bin" -y -hide_banner -loglevel error -i "$work/$f.mp4" \
    -frames:v 1 -f rawvideo -pix_fmt rgb24 "$work/$f.rgb"
done
colour_out="$(python3 - "$work/out_left.rgb" "$work/out_mid.rgb" "$work/out_right.rgb" <<'PY'
import sys
def mean(path):
    a = open(path, 'rb').read()
    n = len(a) // 3
    if n == 0:
        return (0.0, 0.0, 0.0)
    r = sum(a[0::3]) / n
    g = sum(a[1::3]) / n
    b = sum(a[2::3]) / n
    return (r, g, b)
left, mid, right = (mean(p) for p in sys.argv[1:4])
print(f"left(0.3) mean RGB {left[0]:.1f}/{left[1]:.1f}/{left[2]:.1f}")
print(f"mid(0.5)  mean RGB {mid[0]:.1f}/{mid[1]:.1f}/{mid[2]:.1f}")
print(f"right(0.8) mean RGB {right[0]:.1f}/{right[1]:.1f}/{right[2]:.1f}")
ok = (
    left[0] > 150 and left[2] < 90
    and right[2] > 150 and right[0] < 90
    and mid[0] > 60 and mid[2] > 60
)
sys.exit(0 if ok else 1)
PY
)"
cmp_rc=$?
echo "crop centre colour check: rc=$cmp_rc" >> "$log"
printf '%s\n' "$colour_out" >> "$log"
if [ "$cmp_rc" -ne 0 ]; then
  echo "e2e-wave4 FAIL: crop centre did not select the expected windows ($colour_out)"
  fail=1
fi

# 6. Screenshot inventory.
shot_count="$(find "$shots" -name '*.png' | wc -l | tr -d ' ')"
{
  echo
  echo "## screenshots"
  ls -l "$shots"/*.png 2>&1
  echo "shot_count=$shot_count"
} >> "$log"
if [ "$shot_count" -lt 12 ] || [ "$shot_count" -gt 14 ]; then
  echo "e2e-wave4 FAIL: expected 12..=14 screenshots, got $shot_count"
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  echo "e2e-wave4 FAIL (see $log)"
  exit 1
fi
echo "e2e-wave4 OK: $(grep -c 'script \[' "$work/stderr.txt" || true) script steps, $shot_count screenshots"
exit 0
