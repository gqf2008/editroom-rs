#!/usr/bin/env bash
# T5: native traffic lights still present and clickable via AX (unlocked session).
#   yellow: onscreen 1→0, AXMinimized=false → 0→1
#   green:  full screen (main window fills the display + a title-bar strip window);
#           AXFullScreen=false restores the window
#   red (clean): process exits rc=0 (its window goes with it)
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
say() { printf '%s\n' "$*"; }
onscreen() { "$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2 == 1' | tr '\n' '|'; }

TAG=t5 launch t5 --new --size 1200x800
sleep 2.5
W="$(window_line "$APP_PID" 40)"; say "BEFORE window: $W"
WID="$(echo "$W" | awk '{print $1}')"
"$WINCTL" activate "$APP_PID" >/dev/null; sleep 0.5
say "--- AX buttons of window 1 ---"
osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to get {name, role, description, position, size} of (UI elements of window 1 whose role is \"AXButton\")" 2>&1
say "--- screenshot of titlebar (T5-titlebar-clean.png) ---"
screencapture -x -o -l "$WID" "$EV/T5-titlebar-clean.png"; say "screencapture rc=$?"
say "--- AXPress minimize (yellow) ---"
ax_button "minimize button" press
sleep 1.0
say "AFTER MINIMIZE onscreen (expect 0): $(onscreen)"
say "AXMinimized=$(ax_minimized)"
say "--- restore (AXMinimized=false) ---"
ax_set_minimized false
sleep 1.0
say "AFTER RESTORE onscreen (expect 1): $(onscreen)"
say "--- AXPress full screen (green) ---"
ax_button "full screen button" press
for _ in $(seq 1 16); do
  sleep 0.5
  if "$WINCTL" info "$APP_PID" | awk '$1 ~ /^[0-9]+$/ && $2 == 1 && $5+0 > 1000 && $6+0 > 800 {found=1} END {exit !found}'; then break; fi
done
say "AFTER GREEN: $(onscreen)"
say "AXFullScreen=$(osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to get value of attribute \"AXFullScreen\" of window 1" 2>&1)"
say "--- leave full screen (AXFullScreen=false on window 1, retried) ---"
for _ in $(seq 1 12); do
  if osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to set value of attribute \"AXFullScreen\" of window 1 to false" >/dev/null 2>&1; then break; fi
  sleep 0.5
done
for _ in $(seq 1 12); do
  sleep 0.5
  if "$WINCTL" info "$APP_PID" | awk -v id="$WID" '$1 == id && $2 == 1 && $5+0 < 1300 {found=1} END {exit !found}'; then break; fi
done
say "AFTER LEAVING FULL SCREEN: $(onscreen)"
say "AXFullScreen=$(osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to get value of attribute \"AXFullScreen\" of window 1" 2>&1)"
say "--- AXPress close (red, clean project): expect process exit rc=0 (window gone with it) ---"
ax_button "close button" press
say "RESULT: $(wait_exit "$SUB_PID" 10)"
echo "exit file $RUNS/$LAST_TAG.exit: $(cat "$RUNS/$LAST_TAG.exit" 2>/dev/null || echo missing)"
say "post-close onscreen windows (expect none): $(onscreen)"
kill "$APP_PID" 2>/dev/null
exit 0
