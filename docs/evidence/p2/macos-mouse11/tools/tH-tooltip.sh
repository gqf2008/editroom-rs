#!/usr/bin/env bash
# T-H: tooltips on hover (500 ms delay): track header M (Mute), V1 eye (Hide)
# and the viewer's Fit zoom pill (Viewer zoom), then gone after moving away.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tH)
launch tH "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
shot tH-00-before
ensure_front || exit 75
move 53 716                        # A1 M button
sleep 0.9
shot tH-01-tooltip-mute
ensure_front || exit 75
move 75 716                        # A1 S button
sleep 0.9
shot tH-01b-tooltip-solo
ensure_front || exit 75
move 136 651                       # V1 eye button
sleep 0.9
shot tH-02-tooltip-hide
ensure_front || exit 75
move 787 400                       # viewer Fit pill
sleep 0.9
shot tH-03-tooltip-zoom
ensure_front || exit 75
move 600 250                       # away into the viewer
sleep 0.6
shot tH-04-after-away
stop
