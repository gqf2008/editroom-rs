#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room probe3)
launch probe3 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 347 496
sleep 0.4
shot p3-00-marker-flag
click 1150 24
sleep 0.5
click 1050 329
sleep 0.5
shot p3-01-res-next
click 1050 329
sleep 0.5
shot p3-02-res-next2
click 1050 329
sleep 0.5
shot p3-03-res-next3
click 1050 329
sleep 0.5
shot p3-04-res-next4
stop
