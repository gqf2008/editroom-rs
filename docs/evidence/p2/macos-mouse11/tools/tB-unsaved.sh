#!/usr/bin/env bash
# T-B: unsaved-changes panel Cancel / Discard / Save mouse clicks (issue 32
# leftover) via Cmd+Q on a dirty project (dirty = real click on A1's M).
set -u
. "$(dirname "$0")/lib.sh"

say "== B1: Cancel click (panel closes, app alive), then Discard click (exits, file unchanged) =="
ROOM=$(fresh_room tB1)
BEFORE_SHA=$(shasum -a 256 "$ROOM" | cut -d' ' -f1)
launch tB "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 53 716                      # A1 Mute → dirty
shot tB-00-dirty
quit_app                          # Cmd+Q (postToPid keys) → unsaved panel
sleep 0.4
shot tB-01-quit-panel
ensure_front || exit 75
click 633 430                     # Cancel
sleep 0.4
shot tB-02-after-cancel
kill -0 "$APP_PID" 2>/dev/null && echo "after Cancel: app alive=yes" || echo "after Cancel: app alive=NO"
quit_app
sleep 0.4
shot tB-03-quit-panel2
click 719 430                     # Discard
wait_exit 8
AFTER_SHA=$(shasum -a 256 "$ROOM" | cut -d' ' -f1)
echo "room sha before=$BEFORE_SHA after=$AFTER_SHA unchanged=$([ "$BEFORE_SHA" = "$AFTER_SHA" ] && echo yes || echo no)"
trap - EXIT

say "== B2: Save click (saves the edit, then exits) =="
ROOM2=$(fresh_room tB2)
launch tB2 "$ROOM2" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 53 716                      # A1 Mute → dirty
quit_app
sleep 0.4
shot tB-04-save-panel
click 788 430                     # Save
wait_exit 8
echo "saved room muted(a1)=$(qp "$ROOM2" 'd["audioTracks"][0]["muted"]')"
stop
