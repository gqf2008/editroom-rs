#!/usr/bin/env bash
# T-A: title-bar pills click (Search/MCP/Settings/Magic/Export), title-bar
# blank-area drag, double-click zoom — the issue 27/32 mouse items, driven by
# real .cghidEventTap synthetic mouse events in an unlocked session.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tA)
launch tA "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
shot tA-00-initial
echo "window before: id=$WID origin=($WX,$WY) size=${WW}x${WH}"
for spec in "Search:816" "MCP:876" "Settings:948" "Magic:1057" "Export:1150"; do
  name="${spec%%:*}"; x="${spec#*:}"
  click "$x" 24
  shot "tA-01-pill-$name"
done
# Escape closes the Export sheet; clicking the Search pill shows the Search panel
key 53
sleep 0.3
click 816 24
shot tA-02-escape-then-search
# --- title-bar blank area drag (AppKit native titlebar drag) ---
ensure_front || exit 75
echo "drag title bar (400,24) -> (300,80)"
drag 400 24 300 80
sleep 0.5
NOW=$("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')
echo "window after drag: $NOW (before: $WID $WX $WY $WW $WH)"
read -r _ WX WY WW WH <<< "$NOW"
shot tA-03-after-drag
# --- title-bar blank area double-click (system default AppleActionOnDoubleClick = Zoom) ---
ensure_front || exit 75
click 400 24 2
sleep 1.0
NOW2=$("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')
echo "window after double-click: $NOW2"
read -r _ WX WY WW WH <<< "$NOW2"
shot tA-04-after-dblclick
# double-click the title bar again to restore
click "$(( WW - 500 ))" 24 2
sleep 1.0
NOW3=$("$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')
echo "window after second double-click: $NOW3"
shot tA-05-after-dblclick2
stop
