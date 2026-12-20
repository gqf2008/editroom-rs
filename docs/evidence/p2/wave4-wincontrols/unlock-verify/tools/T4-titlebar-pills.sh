#!/usr/bin/env bash
# T4: title-bar blank-area drag, double-click zoom, and title-bar pill clicks.
# Synthetic mouse events cannot be delivered on this machine (see input-diagnosis.txt);
# this records the raw attempts and whether the window/UI changed at all.
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
say() { printf '%s\n' "$*"; }
shot() { screencapture -x -o -l "$1" "$EV/$2" >/dev/null 2>&1; echo "screencapture $2 rc=$?"; }

launch t4 --new --size 1200x800
sleep 2.5
W="$(window_line "$APP_PID" 40)"; say "BEFORE window: $W"
read -r WID _ WX WY WW WH <<< "$W"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
# title bar blank area: 52 pt tall bar at the window top; pick x = +250, y = +26 (clear of
# the traffic lights at x≈16..77 and of the centred title text)
BX=$((WX + 250)); BY=$((WY + 26))
say "--- 1) drag title bar blank area from ($BX,$BY) by (+100,+60) ---"
for tap in hid annotated; do
  say "drag tap=$tap: $("$WINCTL" drag "$BX" "$BY" "$((BX + 100))" "$((BY + 60))" "$tap")"
  sleep 0.8
  say "  window now: $("$WINCTL" info "$APP_PID" | awk -v id="$WID" '$1 == id')"
done
say "--- 2) double-click title bar blank area ---"
say "click count=2 tap=hid: $("$WINCTL" click "$BX" "$BY" 2 hid)"
sleep 1.0
say "window after double-click: $("$WINCTL" info "$APP_PID" | awk -v id="$WID" '$1 == id')"
say "--- 3) click title-bar pills (Search/MCP/Settings/Magic/Export) ---"
# pill centres measured from the 2400x1602 screenshot of the 1200x801 window:
# Search (+812,+24), MCP (+870,+24), Settings (+948,+24), Magic (+1057,+24), Export (+1150,+24)
for spec in "Search:812:24" "MCP:870:24" "Settings:948:24" "Magic:1057:24" "Export:1150:24"; do
  name="${spec%%:*}"; rest="${spec#*:}"; dx="${rest%%:*}"; dy="${rest#*:}"
  PX=$((WX + dx)); PY=$((WY + dy))
  say "click $name pill at ($PX,$PY) tap=hid: $("$WINCTL" click "$PX" "$PY" 1 hid)"
  sleep 0.5
  say "click $name pill at ($PX,$PY) tap=annotated: $("$WINCTL" click "$PX" "$PY" 1 annotated)"
  sleep 0.6
  shot "$WID" "T4-pill-$name-after-click.png"
done
# (No script-driver comparison is recorded here: the script `panel` verb sets
#  ui.panel directly, not through the pill click handler.)
kill "$APP_PID" 2>/dev/null
