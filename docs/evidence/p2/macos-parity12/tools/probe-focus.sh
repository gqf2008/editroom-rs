#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
front() { osascript -e 'tell application "System Events" to get unix id of first process whose frontmost is true' 2>/dev/null; }
ROOM=$(fresh_room pf)
launch pf "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
for i in 1 2 3 4 5; do echo "t$i front=$(front) app=$APP_PID"; sleep 1; done
click 51 684
echo "after click1 front=$(front)"
save
echo "after save front=$(front)"
echo "muted=$(qp "$ROOM" 'd["audioTracks"][0]["muted"]')"
echo "--- second attempt: reactivate before click"
APP_PID=$APP_PID ensure_front
click 51 684
save
echo "muted2=$(qp "$ROOM" 'd["audioTracks"][0]["muted"]')"
stop
