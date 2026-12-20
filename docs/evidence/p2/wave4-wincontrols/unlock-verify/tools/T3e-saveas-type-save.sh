#!/usr/bin/env bash
# T3e: untitled dirty → ⌘Q → panel → Enter (Save) → Save As dialog → type a path → Enter
# → saves the .room and quits (exit 0).
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
OUT=/Volumes/DataExt/tmp/verify27/runs/untitled-saved-room
say() { printf '%s\n' "$*"; }
shot() { screencapture -x -o -l "$1" "$EV/$2" >/dev/null 2>&1; echo "screencapture $2 rc=$?"; }
rm -f "$OUT"
launch t3e --new --import "$MEDIA" --append --size 1200x800
sleep 3.0
W="$(window_line "$APP_PID" 40)"; say "window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "⌘Q: $("$WINCTL" key "$APP_PID" 12 cmd)"
sleep 1.2
say "Enter (Save → Save As): $("$WINCTL" key "$APP_PID" 36)"
sleep 1.2
say "type path (real keycodes): $("$WINCTL" typekeys "$APP_PID" "$OUT")"
sleep 1.0
shot "$WID" T3e-saveas-typed.png
say "Enter (submit path): $("$WINCTL" key "$APP_PID" 36)"
say "RESULT: $(wait_exit "$SUB_PID" 10)"
say "saved file: $(stat -f "%z bytes, mtime %Sm" "$OUT" 2>&1)"
[ -f "$OUT" ] && say "media_refs=$(grep -c '"path"' "$OUT")"
kill "$APP_PID" 2>/dev/null
rm -f "$OUT"
exit 0
