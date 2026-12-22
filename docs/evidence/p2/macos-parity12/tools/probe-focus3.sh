#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room pf3)
launch pf3 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
raise_app || exit 75
click 51 684
save
echo "muted1=$(qp "$ROOM" 'd["audioTracks"][0]["muted"]')  front=$(front_id)"
click 51 684
save
echo "muted2=$(qp "$ROOM" 'd["audioTracks"][0]["muted"]')  front=$(front_id)"
click 135 619
save
echo "V1hidden=$(qp "$ROOM" 'd["videoTracks"][0]["hidden"]')"
drag 344 602 374 602
save
echo "fadeIn=$(qp "$ROOM" 'd["clips"][0]["fadeIn"]')"
stop
