#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room pfc)
launch pfc "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
raise_app || exit 75
click 400 24      # harmless blank title bar click to make the window key
click 51 684      # A1 M
save
echo "muted=$(qp "$ROOM" 'd["audioTracks"][0]["muted"]') front=$(front_id)"
sleep 1.2
raise_app || exit 75
click 135 619     # V1 eye
save
echo "V1hidden=$(qp "$ROOM" 'd["videoTracks"][0]["hidden"]') front=$(front_id)"
sleep 1.5
click 158 565     # V2 lock (click() raises first)
save
echo "V2locked=$(qp "$ROOM" 'd["videoTracks"][1]["locked"]') front=$(front_id)"
stop
