#!/usr/bin/env bash
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room pcrop)
launch pcrop "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
wake || exit 75
click 1150 24; sleep 0.5
click 1050 329; sleep 0.7
shot pc-00-vertical
raise_app
"$WINCTL" press $((WX+311)) $((WY+306)) hid >/dev/null; sleep 0.15
"$WINCTL" moveheld $((WX+321)) $((WY+306)) hid >/dev/null; sleep 0.15
"$WINCTL" moveheld $((WX+331)) $((WY+306)) hid >/dev/null; sleep 0.15
"$WINCTL" moveheld $((WX+351)) $((WY+306)) hid >/dev/null; sleep 0.3
shot pc-01-held
"$WINCTL" release $((WX+351)) $((WY+306)) hid >/dev/null; sleep 0.4
shot pc-02-released
sleep 1.5
shot pc-03-later
stop
