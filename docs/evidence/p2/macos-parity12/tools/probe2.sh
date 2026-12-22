#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room probe2)
launch probe2 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
shot p2-00-initial
click 500 620
sleep 0.4
shot p2-01-clip-selected
click 1150 24
sleep 0.5
shot p2-02-export-open
stop
