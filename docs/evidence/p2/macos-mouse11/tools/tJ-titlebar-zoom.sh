#!/usr/bin/env bash
# T-J (post-fix): title-bar double-click zoom in the real window.
#  - plain double-click on the blank title bar zooms the window at three
#    positions (200 / 400 / 700 pt in the 1200 pt bar), and a second
#    double-click restores it each time
#  - ⇧-held double-click on the blank bar does not zoom
#  - double-click on the Search pill does NOT zoom (the pill keeps its
#    clicks: two toggles); a single click still opens the panel
#  - double-click on a tab chip does NOT zoom; a single click still switches
#  - title-bar drag still moves the window
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tJ)
launch tJ "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
geom() { "$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}'; }
bounds() { geom | awk '{print $2,$3,$4,$5}'; }
regeom() { read -r WID WX WY WW WH <<< "$(geom)"; }
ensure_front || exit 75
regeom
echo "window before: $WID $WX $WY ${WW}x${WH}"
shot tJ-00-before
for x in 200 400 700; do
  ensure_front || exit 75
  regeom
  click "$x" 24 2
  sleep 1.0
  Z=$(bounds)
  echo "after double-click at x=$x: window id=$(geom | awk '{print $1}') bounds=$Z"
  shot "tJ-01-zoomed-x$x"
  ensure_front || exit 75
  regeom
  click "$x" 24 2
  sleep 1.0
  echo "after 2nd double-click at x=$x: window id=$(geom | awk '{print $1}') bounds=$(bounds)"
  shot "tJ-02-restored-x$x"
done
# ⇧-held double-click on the blank bar: no zoom
ensure_front || exit 75
regeom
"$WINCTL" clickmod $((WX + 400)) $((WY + 24)) 2 shift >/dev/null; sleep 0.8
echo "after shift-double-click on blank bar: bounds=$(bounds)"
shot tJ-03-after-shift-double-click
# double-click on the Search pill: no zoom; the pill toggles twice
ensure_front || exit 75
regeom
click 816 24 2
sleep 0.8
echo "after double-click on Search pill: bounds=$(bounds)"
shot tJ-04-after-pill-double-click
ensure_front || exit 75
click 816 24                      # single click opens the panel
shot tJ-05-pill-single-click
key 53                            # Esc closes it
# two tabs: double-click on a tab chip does not zoom; single click switches
ensure_front || exit 75
key 17 cmd                        # ⌘T → second tab (Untitled)
sleep 0.6
shot tJ-06-two-tabs
ensure_front || exit 75
regeom
click 484 24 2                    # double-click the active tab chip (2nd)
sleep 0.8
echo "after double-click on tab chip: bounds=$(bounds)"
shot tJ-07-after-tab-chip-double-click
ensure_front || exit 75
click 396 24                      # single click the first tab chip → switches back
sleep 0.6
shot tJ-08-after-tab-chip-click
# title-bar drag still moves the window
ensure_front || exit 75
regeom
drag 400 24 300 80
sleep 0.5
echo "after drag (400,24)->(300,80): window id=$(geom | awk '{print $1}') bounds=$(bounds)"
shot tJ-09-after-drag
stop
