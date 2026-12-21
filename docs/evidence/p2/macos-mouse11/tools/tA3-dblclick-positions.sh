#!/usr/bin/env bash
# T-A3: double-click on several title-bar blank positions (frontmost verified
# before each click): does AppKit's title-bar double-click action zoom the
# GPUI window? (The probe NSWindow zooms; see REPORT §1.)
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tA3)
launch tA3 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
echo "window before: $WID $WX $WY ${WW}x${WH}"
shot tA3-00-before
for x in 400 200 700 110 740; do
  ensure_front || exit 75
  click "$x" 20 2
  sleep 0.8
  echo "after double-click at x=$x: $("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')"
done
shot tA3-01-after-double-clicks
# control: a drag from the same blank title-bar area DOES move the window
ensure_front || exit 75
drag 400 20 500 80
sleep 0.5
echo "after drag (400,20)->(500,80): $("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')"
stop
