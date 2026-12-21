#!/usr/bin/env bash
# T-I: TabStrip overflow with 13 tabs in a 1200 pt window: the "N more tabs"
# capsule appears, clicking it opens the hidden-tabs menu, clicking the first
# hidden tab switches to it (the opened room's timeline comes back).
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tI)
launch tI "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
shot tI-00-single
for _ in $(seq 1 12); do key 17 cmd; sleep 0.15; done   # 12 × Cmd+T
sleep 0.5
shot tI-01-many-tabs
ensure_front || exit 75
click 190 24                       # "N more tabs" capsule (row is centred; see REPORT)
shot tI-02-overflow-menu
click 300 43                       # first hidden tab entry (26 pt rows from +6 padding)
shot tI-03-switched
stop
