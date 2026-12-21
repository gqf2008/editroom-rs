#!/usr/bin/env bash
# T-A2: title-bar double-click zoom (the issue 27/32 mouse item left from tA,
# which was interrupted mid-run by another session's app window).
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tA2)
launch tA2 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
echo "window before: $WID $WX $WY ${WW}x${WH}"
shot tA2-00-before
click 400 24 2
sleep 1.0
NOW=$("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')
echo "window after double-click: $NOW"
read -r _ WX WY WW WH <<< "$NOW"
shot tA2-01-after-dblclick
click "$(( WW - 500 ))" 24 2
sleep 1.0
NOW2=$("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')
echo "window after second double-click: $NOW2"
shot tA2-02-after-dblclick2
stop
