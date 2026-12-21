#!/usr/bin/env bash
# Captions UI (issues 35 + 40) offscreen E2E: drives the real offscreen
# editroom-app window through `--script` against a generated 4 s clip and a
# fake whisper CLI (no real model, no network, no window focus needed), so
# caption blocks appear from a transcript without a transcription service.
# Covers:
#   - the timeline's C1 caption track (blocks, click selection, header focus,
#     hide/show, delete track, block/row right-click menu)
#   - the caption inspector: the multi-line Caption text field (cursor,
#     selection, clipboard, newlines, Enter commit, Esc rollback, CAPTION
#     section fold), the Font picker popover and search, the colour palette
#     swatches, Style / Shadow / Transform sections, live slider preview +
#     one-step release, Style Reset and the collapsible headers
#   - English, Simplified Chinese and Japanese layouts (i18n), each from the
#     same saved project
#
#   scripts/e2e-captions-ui.sh
#   CARGO_JOBS=2 scripts/e2e-captions-ui.sh
#   E2E_OUT_DIR=docs/evidence/p2/captions-ui9 scripts/e2e-captions-ui.sh
#
# Writes <E2E_OUT_DIR>/e2e.log and <E2E_OUT_DIR>/shots/*.png. The settings
# file is isolated under the work tree's target dir via
# EDITROOM_SETTINGS_PATH (a file location, never the user's real file).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"
out="${E2E_OUT_DIR:-docs/evidence/p2/captions-ui9}"
shots="$out/shots"
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
out_rel="${out#"$repo"/}"
# Tracked changes outside this evidence directory (the logs and shots it
# rewrites live here, so they are not part of the tree's state).
dirty="$(git status --porcelain 2>/dev/null | grep -v '^??' | grep -v " $out_rel/" | wc -l | tr -d ' ')"
mkdir -p "$shots"
rm -f "$shots"/*.png

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/e2e-captions-ui"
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
  echo "e2e-captions-ui: ffmpeg not found" >&2
  exit 1
fi

# 1. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "e2e-captions-ui FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "e2e-captions-ui FAIL: app binary missing at $app" >&2
  exit 1
fi

# 2. Fixtures: a 4 s 640x360 test clip with a tone, a fake whisper CLI with
# three spoken phrases, a model file it never reads and an empty cache.
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "testsrc2=s=640x360:r=30:d=4" \
  -f lavfi -i "sine=frequency=440:duration=4" \
  -c:v libx264 -pix_fmt yuv420p -g 30 -c:a aac -shortest \
  "$work/clip.mp4" || { echo "e2e-captions-ui: fixture clip failed"; exit 1; }
printf 'model' > "$work/model.bin"
cache_dir="$work/analysis-cache"
rm -rf "$cache_dir"

json='{"transcription":[{"offsets":{"from":0,"to":900},"text":" quick brown","tokens":[{"text":" quick","t0":0,"t1":400},{"text":" brown","t0":450,"t1":900}]},{"offsets":{"from":1500,"to":2400},"text":" fox jumps","tokens":[{"text":" fox","t0":1500,"t1":1900},{"text":" jumps","t0":1950,"t1":2400}]},{"offsets":{"from":3000,"to":3700},"text":" over lazy","tokens":[{"text":" over","t0":3000,"t1":3300},{"text":" lazy","t0":3350,"t1":3700}]}]}'
fake="$work/fake-whisper-cli"
{
  printf '#!/bin/sh\n'
  printf 'out=""\nprev=""\nfor a in "$@"; do\n  if [ "$prev" = "-of" ]; then out="$a"; fi\n  prev="$a"\ndone\n'
  printf 'if [ -n "$out" ]; then\n'
  printf "  printf '%%s' '%s' > \"\$out.json\"\n" "$json"
  printf 'fi\nexit 0\n'
} > "$fake"
chmod +x "$fake"

settings_path="$work/settings.json"
rm -f "$settings_path"
room="$work/captions.room"

# 3. Run 1 (English): captions from the fake whisper, C1 track, selection,
# inspector text edit and style/shadow/transform panels.
script="$work/en.txt"
cat > "$script" <<SCRIPT
setting-set app.language en
setting-external analysis.whisperBin $fake
setting-external analysis.whisperModel $work/model.bin
setting-external analysis.whisperFlavor whisper-cpp
setting-external analysis.whisperLanguage en
setting-external analysis.cacheDir $cache_dir
assert captions.present=false
assert captions.status=off
# Clip > Add Captions on the appended audio clip (index 1) — the command's
# own enablement asks for a picked sound clip (cmd.kind / captionTargets).
select 1
command captions
wait 200
assert captions.present=true
assert-min captions.count=3
assert captions.status=ready
assert captions.blocks.0.text="quick brown"
assert captions.blocks.1.text="fox jumps"
assert captions.blocks.2.text="over lazy"
assert captions.blocks.0.start=0
assert captions.blocks.1.start=1.5
seek 0.4
# Pick the first caption block: the captions inspector shows, clips let go.
caption-select 0
assert ui.caption_selection_count=1
assert ui.caption_inspector=true
assert ui.captions_focused=false
assert ui.caption_sections.style=true
assert ui.caption_sections.shadow=false
assert ui.caption_sections.transform=false
shot 01_caption_selected_en
# Double-click the caption: focus the text field, type live, Esc puts the
# words back.
caption-edit 0
assert ui.text_focus=caption_text
assert ui.caption_edit_request=null
assert ui.caption_selection_count=1
assert-min playhead=0.5
shot 02_caption_editing_en
caption-type quick brown fox
assert captions.blocks.0.text="quick brown fox"
caption-cancel
assert captions.blocks.0.text="quick brown"
assert ui.text_focus=none
# Issue 40: the multi-line Caption text field. Cursor movement, Shift
# selection, copy/paste/select-all, an explicit newline (Shift+Enter) and
# Esc rolling the draft back; then plain Enter commits the newline-typed
# words as one undo step.
caption-edit 0
assert ui.text_focus=caption_text
assert ui.caption_text_cursor=11
assert ui.caption_text_selection=null
assert ui.caption_text_lines=1
key shift-home
assert ui.caption_text_selection=[0,11]
key cmd-c
key cmd-a
assert ui.caption_text_selection=[0,11]
key right
assert ui.caption_text_selection=null
assert ui.caption_text_cursor=11
key cmd-v
assert ui.caption_text="quick brownquick brown"
assert captions.blocks.0.text="quick brownquick brown"
key cmd-a
key backspace
assert ui.caption_text=""
key cmd-v
assert ui.caption_text="quick brown"
assert captions.blocks.0.text="quick brown"
key end
key shift-enter
assert ui.caption_text_lines=2
assert ui.caption_text_cursor=12
key up
assert ui.caption_text_cursor=0
key down
assert ui.caption_text_cursor=12
key escape
assert ui.text_focus=none
assert ui.caption_text="quick brown"
assert captions.blocks.0.text="quick brown"
caption-edit 0
key end
key shift-enter
key f->f
key o->o
key x->x
assert ui.caption_text_lines=2
assert ui.caption_text_cursor=15
assert captions.blocks.0.text="quick brown fox"
shot 08_caption_multiline_en
key enter
assert ui.text_focus=none
assert captions.blocks.0.text="quick brown fox"
key cmd-z
assert captions.blocks.0.text="quick brown"
# Style, Shadow and Transform: values through the backend and the panels
# unfolded to show every row.
caption-style size 88
caption-style align left
caption-style reveal true
caption-style color "#FFE066"
caption-style shadow true
caption-style shadow_distance 10
caption-style shadow_angle 30
caption-style x 0.3
caption-style y 0.6
caption-select 0
caption-section shadow true
caption-section transform true
assert ui.caption_sections.shadow=true
assert ui.caption_sections.transform=true
assert captions.style.size=88
assert captions.style.reveal=true
assert captions.style.shadow.on=true
assert captions.style.x=0.3
assert captions.style.y=0.6
seek 0.4
shot 03_caption_panels_en
# Issue 40: a caption slider previews its draft live while dragged (the
# snapshot style follows the knob, no per-frame undo step) and releases as
# one undo step (Size was 88 above; the drag goes up and Undo puts it back).
caption-slider-down size 0.2
assert ui.slider_draft.id=caption-size
assert-min captions.style.size=30
caption-slider-move size 0.9
assert-min captions.style.size=300
shot 12_caption_slider_drag_en
caption-slider-up size 0.9
assert ui.slider_draft=null
assert-min captions.style.size=300
key cmd-z
assert captions.style.size=88
# Scrolled down: the Shadow and Transform rows below the style section.
inspector-scroll 420
shot 04_caption_shadow_transform_en
inspector-scroll 0
# The header's click shows the caption style with nothing picked.
caption-focus
assert ui.captions_focused=true
assert ui.caption_selection_count=0
assert ui.caption_inspector=true
shot 05_caption_style_focus_en
# Issue 40: the Font picker popover (system/loaded families, search,
# unknown family kept, System clears) and the colour palette popover.
caption-select 0
caption-font-open
assert ui.caption_font_picker.open=true
assert ui.text_focus=caption_font_search
assert-min ui.caption_font_picker.fonts=1
caption-font-search zzz-no-such-font
assert ui.caption_font_picker.matches=0
shot 09_caption_font_picker_en
caption-font-search helv
caption-font-pick "Helvetica Neue"
assert ui.caption_font_picker.open=false
assert ui.text_focus=none
assert captions.style.font_name="Helvetica Neue"
caption-font-open
assert ui.caption_font_picker.open=true
caption-font-pick "No Such Font"
assert captions.style.font_name="No Such Font"
assert ui.caption_font_picker.open=false
caption-font-open
assert ui.caption_font_picker.open=true
key escape
assert ui.caption_font_picker.open=false
caption-font-open
caption-font-pick system
assert captions.style.font_name=null
caption-color-open text
assert ui.caption_color_picker=text
shot 10_caption_palette_en
caption-color-pick text 2
assert ui.caption_color_picker=null
assert captions.style.text_color.0=1
assert captions.style.text_color.1=0.84
assert captions.style.text_color.2=0.25
caption-color-open outline
caption-color-pick outline 0
assert captions.style.outline_color.0=1
assert captions.style.outline_color.1=1
assert captions.style.outline_color.2=1
# Back to the earlier colours for the saved project.
caption-style color "#FFE066"
caption-style outline_color "#000000"
# Issue 40: the caption block right-click menu (Edit Caption / Delete
# Caption(s) / Remove Captions from Clip / track items) through the same
# cores the lanes right-click runs.
caption-menu 0
assert ui.context_menu.kind=caption
assert ui.context_menu.items.0.id=caption-edit
assert ui.context_menu.items.1.id=caption-delete
assert ui.context_menu.items.2.id=caption-remove-clip
assert ui.context_menu.items.3.id=caption-hidden
assert ui.context_menu.items.4.id=caption-delete-track
shot 11_caption_context_menu_en
caption-menu-pick caption-edit
assert ui.context_menu=null
assert ui.text_focus=caption_text
assert ui.caption_edit_request=null
assert ui.caption_selection_count=1
key escape
assert ui.text_focus=none
caption-menu 0
caption-menu-pick caption-delete
assert captions.count=2
key cmd-z
assert-min captions.count=3
caption-menu 0
caption-menu-pick caption-remove-clip
assert captions.present=false
key cmd-z
assert captions.present=true
assert-min captions.count=3
# The CAPTION section folds/unfolds like the other inspector sections.
caption-select 0
assert ui.caption_sections.caption=true
caption-section caption false
assert ui.caption_sections.caption=false
shot 13_caption_section_folded_en
caption-section caption true
assert ui.caption_sections.caption=true
save $room
assert-exists $room
SCRIPT

# 4. Runs 2 and 3: the same saved project in Simplified Chinese and Japanese
# (the caption row, panel and viewer caption in each language).
make_i18n_script() { # <lang> <shot-name> <out>
  cat > "$3" <<SCRIPT
setting-set app.language $1
caption-select 0
caption-section shadow true
caption-section transform true
seek 0.4
assert ui.caption_inspector=true
assert captions.count=3
shot $2
SCRIPT
}
script_zh="$work/zh_hans.txt"
script_ja="$work/ja.txt"
make_i18n_script zh-Hans 06_caption_zh_hans "$script_zh"
make_i18n_script ja 07_caption_ja "$script_ja"

log="$out/e2e.log"
: > "$log"
{
  echo "# Captions UI (issue 35) offscreen E2E — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git HEAD: $head_sha"
  echo "tracked changes outside $out_rel: $dirty"
  echo "app: $app"
  echo "script: $script"
  echo "settings file (isolated): $settings_path"
  echo "analysis cache (isolated): $cache_dir"
  echo "shots: $shots"
  echo "lock state: $(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")' 2>/dev/null || echo unknown)"
  echo
  echo "## run 1 script (en)"
  cat "$script"
  echo
} >> "$log"

set +e
EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 \
  --import "$work/clip.mp4" --append \
  --script "$script" --capture-dir "$shots" \
  > "$work/stdout1.txt" 2> "$work/stderr1.txt"
rc1=$?
{
  echo "## run 1 (en)"
  echo "exit=$rc1"
  echo "--- stderr ---"
  cat "$work/stderr1.txt"
  echo "--- end stderr ---"
  echo "stdout bytes: $(wc -c < "$work/stdout1.txt" | tr -d ' ')"
  echo
} >> "$log"

fail=0
if [ "$rc1" -ne 0 ]; then
  echo "e2e-captions-ui FAIL: run 1 exit $rc1"
  fail=1
fi
if [ -s "$work/stdout1.txt" ]; then
  echo "e2e-captions-ui FAIL: run 1 stdout was not clean"
  fail=1
fi

for spec in "zh-Hans:$script_zh:2" "ja:$script_ja:3"; do
  lang="${spec%%:*}"
  rest="${spec#*:}"
  sfile="${rest%%:*}"
  n="${rest##*:}"
  {
    echo "## run $n script ($lang)"
    cat "$sfile"
    echo
  } >> "$log"
  EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 \
    --open "$room" --script "$sfile" --capture-dir "$shots" \
    > "$work/stdout$n.txt" 2> "$work/stderr$n.txt"
  rc=$?
  {
    echo "## run $n ($lang)"
    echo "exit=$rc"
    echo "--- stderr ---"
    cat "$work/stderr$n.txt"
    echo "--- end stderr ---"
    echo "stdout bytes: $(wc -c < "$work/stdout$n.txt" | tr -d ' ')"
    echo
  } >> "$log"
  if [ "$rc" -ne 0 ]; then
    echo "e2e-captions-ui FAIL: run $n ($lang) exit $rc"
    fail=1
  fi
  if [ -s "$work/stdout$n.txt" ]; then
    echo "e2e-captions-ui FAIL: run $n ($lang) stdout was not clean"
    fail=1
  fi
done

{
  echo "## shots"
  for png in "$shots"/*.png; do
    [ -e "$png" ] || continue
    echo "$(basename "$png") $(wc -c < "$png" | tr -d ' ') bytes sha256=$(shasum -a 256 "$png" | cut -d' ' -f1)"
  done
  echo
  echo "## repo state at capture"
  echo "HEAD: $(git rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "tracked changes outside $out_rel: $(git status --porcelain 2>/dev/null | grep -v '^??' | grep -v " $out_rel/" | wc -l | tr -d ' ')"
  echo "worktree diff sha256 (outside $out_rel): $(git diff -- . ":!$out_rel" 2>/dev/null | shasum -a 256 | cut -d' ' -f1)"
} >> "$log"

if [ "$fail" -ne 0 ]; then
  echo "e2e-captions-ui FAIL: see $log"
  exit 1
fi
# Every PNG should stay under 1 MB (docs/evidence keeps screenshots small).
for png in "$shots"/*.png; do
  [ -e "$png" ] || continue
  size="$(wc -c < "$png" | tr -d ' ')"
  if [ "$size" -gt 1048576 ]; then
    echo "e2e-captions-ui FAIL: $(basename "$png") is ${size} bytes (> 1 MB)"
    exit 1
  fi
done
echo "e2e-captions-ui PASS: $(ls "$shots"/*.png | wc -l | tr -d ' ') shots, log $log"
