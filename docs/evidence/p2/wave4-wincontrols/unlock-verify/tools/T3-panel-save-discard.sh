#!/usr/bin/env bash
# T3: unsaved panel Save / Discard / Cancel on a dirty project.
#   T3a  saved .room + edit → ⌘Q → panel → Enter (Save) → saves then quits
#   T3b  untitled dirty → ⌘Q → panel → Enter (Save) → Save As dialog
#   T3c  untitled dirty → ⌘Q → panel → Escape (Cancel) → panel closes, stays
#   T3d  untitled dirty → ⌘Q → panel → synthetic mouse click on Discard/Save
#        (records whether the click is delivered at all)
#
# Fixture for T3a (a saved .room the app itself wrote; clip-a.mp4 in the
# playable timeline). Generate it once before running:
#   APP=/Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app
#   R=/Volumes/DataExt/tmp/verify27/runs
#   printf 'save %s\nassert-exists %s\n' "$R/saved.room" "$R/saved.room" > "$R/build-project.txt"
#   printf '{\n  "app.language": "en"\n}\n' > "$R/build.settings.json"
#   EDITROOM_SETTINGS_PATH="$R/build.settings.json" "$APP" --new \
#       --import /Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4 --append \
#       --script "$R/build-project.txt"
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
MEDIA_B=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-b.mp4
ROOM=/Volumes/DataExt/tmp/verify27/runs/saved.room
say() { printf '%s\n' "$*"; }
[ -f "$ROOM" ] || { say "missing fixture $ROOM — generate it first (see the header of this script)"; exit 1; }
[ -f "$MEDIA_B" ] || { say "missing media $MEDIA_B"; exit 1; }
shot() { screencapture -x -o -l "$1" "$EV/$2"; echo "screencapture $2 rc=$?"; }

say "================ t3a (saved .room + append edit, ⌘Q → panel → Enter=Save) ================"
cp "$ROOM" "$ROOM.before"
say "room before: $(ls -l "$ROOM.before" | awk '{print $5, $6, $7, $8}') sha256=$(shasum -a 256 "$ROOM.before" | awk '{print $1}') media_refs=$(grep -c '"path"' "$ROOM.before")"
launch t3a --open "$ROOM" --import "$MEDIA_B" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null
sleep 0.5
shot "$WID" T3a-saved-dirty-before.png
say "send ⌘Q (postToPid): $("$WINCTL" key "$APP_PID" 12 cmd)"
sleep 1.5
say "alive after ⌘Q (expect yes, panel): $(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3a-saved-panel.png
say "press Enter (Save): $("$WINCTL" key "$APP_PID" 36)"
say "RESULT: $(wait_exit "$SUB_PID" 10)"
say "room after: $(ls -l "$ROOM" | awk '{print $5, $6, $7, $8}') sha256=$(shasum -a 256 "$ROOM" | awk '{print $1}') media_refs=$(grep -c '"path"' "$ROOM")"
kill "$APP_PID" 2>/dev/null

say "================ t3b (untitled dirty, ⌘Q → panel → Enter=Save → Save As dialog) ================"
launch t3b --new --import "$MEDIA" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "send ⌘Q: $("$WINCTL" key "$APP_PID" 12 cmd)"
sleep 1.5
say "alive after ⌘Q: $(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3b-untitled-panel.png
say "press Enter (Save on untitled → Save As): $("$WINCTL" key "$APP_PID" 36)"
sleep 1.5
say "alive after Enter (expect yes, Save As dialog): $(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3b-saveas-dialog.png
say "press Escape (close Save As dialog): $("$WINCTL" key "$APP_PID" 53)"
sleep 1.0
say "alive after Escape (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3b-after-saveas-escape.png
kill "$APP_PID" 2>/dev/null

say "================ t3c (untitled dirty, ⌘Q → panel → Escape=Cancel) ================"
launch t3c --new --import "$MEDIA" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "send ⌘Q: $("$WINCTL" key "$APP_PID" 12 cmd)"
sleep 1.5
shot "$WID" T3c-panel.png
say "press Escape (Cancel): $("$WINCTL" key "$APP_PID" 53)"
sleep 1.0
say "alive after Escape (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3c-after-cancel.png
kill "$APP_PID" 2>/dev/null

say "================ t3d (untitled dirty, panel, synthetic mouse clicks on Discard/Save) ================"
launch t3d --new --import "$MEDIA" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
read -r WID _ WX WY WW WH <<< "$W"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "send ⌘Q: $("$WINCTL" key "$APP_PID" 12 cmd)"
sleep 1.5
shot "$WID" T3d-panel-before-click.png
# panel (480 pt wide, centred horizontally) button row bottom-right: buttons Cancel/Discard/Save,
# measured from the 2400x1602 screenshot of the same 1200x801 window: Discard centre ≈ (+715,+431),
# Save ≈ (+790,+431), Cancel ≈ (+640,+431) in window points from the top-left.
DX=$((WX + 715)); DY=$((WY + 431)); SX=$((WX + 790)); SY=$((WY + 431))
for tap in annotated hid session; do
  say "click Discard at ($DX,$DY) tap=$tap: $("$WINCTL" click "$DX" "$DY" 1 "$tap")"
  sleep 0.8
  say "  alive=$(alive "$APP_PID" && echo yes || echo no)"
done
say "System Events click at Discard: $(osascript -e "tell application \"System Events\" to click at {$DX, $DY}" 2>&1)"
sleep 0.8
say "  alive=$(alive "$APP_PID" && echo yes || echo no)"
say "click Save at ($SX,$SY) tap=hid: $("$WINCTL" click "$SX" "$SY" 1 hid)"
sleep 0.8
say "  alive=$(alive "$APP_PID" && echo yes || echo no)"
shot "$WID" T3d-panel-after-clicks.png
echo "panel shots sha256:"; shasum -a 256 "$EV/T3d-panel-before-click.png" "$EV/T3d-panel-after-clicks.png"
kill "$APP_PID" 2>/dev/null
