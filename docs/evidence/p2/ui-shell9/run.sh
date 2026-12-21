#!/usr/bin/env bash
# Issue 40 (ui-shell9) offscreen visual check: Media library thumbnails grid,
# list layout rows (folder row + asset rows: thumb, name, duration/size), the
# library search placeholder row and the Search panel's placeholder / hit rows.
#
# Offscreen `--script` capture through an `evidence`-feature build (no window
# focus, no real mouse; the session lock state is logged for the record).
#
#   bash docs/evidence/p2/ui-shell9/run.sh
#   CARGO_JOBS=3 bash docs/evidence/p2/ui-shell9/run.sh
set -uo pipefail

repo="$(cd "$(dirname "$0")/../../../.." && pwd)"
cd "$repo" || exit 1
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-3}"
out="$repo/docs/evidence/p2/ui-shell9"
shots="$out/shots"
log="$out/e2e.log"
mkdir -p "$shots"
rm -f "$shots"/*.png

head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
lock_state="$(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys
try:
    users=json.load(sys.stdin)
    print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")
except Exception:
    print("unknown")' 2>/dev/null || echo unknown)"
{
  echo "ui-shell9 visual evidence"
  echo "date: $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "cwd: $repo"
  echo "head: $head_sha"
  echo "uname: $(uname -a)"
  echo "session lock state: $lock_state (offscreen --script capture; no on-screen claim)"
  echo "rustc: $(rustc --version 2>/dev/null || echo unknown)"
  echo "cargo target: $(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
} > "$log"

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/ui-shell9-evidence"
rm -rf "$work"
mkdir -p "$work/B-roll"

find_ff() {
  for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
    if [ -x "$candidate" ]; then echo "$candidate"; return 0; fi
  done
  command -v ffmpeg 2>/dev/null || true
}
ffmpeg_bin="$(find_ff)"
if [ -z "$ffmpeg_bin" ]; then
  echo "ui-shell9: ffmpeg not found" | tee -a "$log" >&2
  exit 1
fi

cargo build -p editroom-app --features evidence -j "$jobs" >> "$log" 2>&1
status=$?
echo "cargo build -p editroom-app --features evidence -j $jobs exit=$status" >> "$log"
if [ "$status" -ne 0 ]; then
  echo "ui-shell9 FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
[ -x "$app" ] || { echo "ui-shell9 FAIL: app binary missing at $app" >&2; exit 1; }

# Fixtures: two videos (with and without audio), one audio file, one image,
# plus a linked folder with a clip (shows the folder row in both layouts).
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "testsrc2=s=320x180:r=30:d=4" -f lavfi -i "sine=frequency=440:duration=4" \
  -c:v libx264 -pix_fmt yuv420p -g 30 -c:a aac -shortest "$work/clip1.mp4" || exit 1
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "smptebars=size=320x180:rate=30" -t 2 \
  -c:v libx264 -pix_fmt yuv420p -g 30 "$work/clip2.mp4" || exit 1
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "sine=frequency=220:sample_rate=48000:duration=3" -ac 2 -c:a pcm_s16le "$work/tone.wav" || exit 1
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "color=c=0x3a7bd5:s=320x180:d=1" -frames:v 1 "$work/still.png" || exit 1
cp "$work/clip2.mp4" "$work/B-roll/broll.mp4"

script="$work/ui-shell9.txt"
cat > "$script" <<SCRIPT
# Media library: thumbnails grid, list layout rows, search placeholder rows
# and Search panel rows (issue 40 / ui-shell9).
setting-set app.language en
assert ui.i18n.language=en
assert ui.tab_count=1
assert folders.0.name=B-roll
shot 01_library_thumbnails
# List layout (app.mediaLayout): folder row + asset rows.
setting-set app.mediaLayout list
wait 100
shot 02_library_list
# Library search box with a query filters the list rows (placeholder gone).
search clip
shot 03_library_list_filtered
search ""
wait 100
# The Search panel: empty query (placeholder row + explainer), then hits.
panel search
shot 04_search_panel_empty
search clip
wait 100
shot 05_search_panel_hits
panel none
search ""
# The same list layout in Simplified Chinese (localized placeholder + rows).
setting-set app.language zh-Hans
wait 100
shot 06_library_list_zh_hans
setting-set app.language en
wait 100
# TabStrip overflow: 11 tabs cannot all fit at the 1480 pt window width, so
# the strip shows the active run plus the "N more tabs" button.
tab-new
tab-new
tab-new
tab-new
tab-new
tab-new
tab-new
tab-new
tab-new
tab-new
assert ui.tab_count=11
wait 100
shot 07_tabstrip_overflow
SCRIPT
cat "$script" >> "$log"

EDITROOM_SETTINGS_PATH="$work/settings.json" "$app" --size 1480x940 \
  --import "$work/clip1.mp4" --import "$work/clip2.mp4" --import "$work/tone.wav" \
  --import "$work/still.png" --import "$work/B-roll" \
  --script "$script" --capture-dir "$shots" > "$work/stdout.txt" 2>> "$log"
status=$?
{
  echo "editroom-app --script exit=$status"
  echo "stdout bytes: $(wc -c < "$work/stdout.txt" | tr -d ' ')"
} >> "$log"
{
  echo "## screenshots"
  ls -l "$shots"/*.png 2>&1
  echo "## sha256"
  shasum -a 256 "$shots"/*.png 2>&1
} >> "$log"
if [ "$status" -ne 0 ]; then
  echo "ui-shell9 FAIL: app exit $status"
  exit "$status"
fi
count="$(find "$shots" -name '*.png' | wc -l | tr -d ' ')"
echo "ui-shell9 OK: $count screenshots in $shots"
