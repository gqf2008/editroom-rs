#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
front() { osascript -e 'tell application "System Events" to get unix id of first process whose frontmost is true' 2>/dev/null; }
ROOM=$(fresh_room pf2)
launch pf2 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
"$T/bin/appctl" activate "$APP_PID" >/dev/null
for i in $(seq 1 25); do echo "t=$((i))0ms front=$(front)"; sleep 0.2; done
stop
