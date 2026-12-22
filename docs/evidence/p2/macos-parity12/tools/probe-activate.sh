#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
FIX="$T/fixture"; ORIG="$T/orig/B-roll"; BROLL="$FIX/B-roll"
rm -rf "$BROLL"; cp -R "$ORIG" "$BROLL"
ROOM="$T/runs/pa.room"; cp "$FIX/folder-base.room" "$ROOM"
launch pa "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
wake || exit 75
cp "$FIX/clip1.mp4" "$BROLL/d.mp4"
rm -f "$BROLL/b.mp4"
OTHER=$(pgrep -x tty7-app | head -1)
[ -z "$OTHER" ] && OTHER=$(pgrep -x Feishu | head -1)
echo "other=$OTHER"
osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $OTHER) to true" >/dev/null 2>&1
sleep 0.5
echo "front after switch=$(front_id) (app=$APP_PID)"
raise_app || echo "raise failed"
echo "front after raise=$(front_id)"
sleep 3.0
save
echo "assets=$(qp "$ROOM" "sorted([a['name'] for a in d['assets']])")"
shot pa-after
stop
