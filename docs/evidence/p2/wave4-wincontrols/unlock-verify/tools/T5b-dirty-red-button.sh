#!/usr/bin/env bash
# T5b: red (close) button on a dirty project → window stays, unsaved panel
# (PendingAction::CloseWindow wording: "closing the window").
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
say() { printf '%s\n' "$*"; }
launch t5b --new --import "$MEDIA" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "AXPress close (red) on dirty: $(ax_button "close button" press)"
sleep 1.5
say "alive (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
say "window still onscreen: $("$WINCTL" info "$APP_PID" | awk -v id="$WID" '$1 == id')"
screencapture -x -o -l "$WID" "$EV/T5b-dirty-close-panel.png"; say "screencapture rc=$?"
say "--- Escape (Cancel) ---"
say "key 53: $("$WINCTL" key "$APP_PID" 53)"
sleep 1.0
say "alive after Escape (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
kill "$APP_PID" 2>/dev/null
exit 0
