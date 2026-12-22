#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room pg)
launch pg "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
sleep 1
"$T/bin/winctl" info "$APP_PID"
sleep 1
"$T/bin/winctl" info "$APP_PID"
stop
