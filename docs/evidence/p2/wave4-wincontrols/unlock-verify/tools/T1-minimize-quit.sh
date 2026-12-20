#!/usr/bin/env bash
# T1: minimize (yellow button) then Quit menu item / ⌘Q.
#   clean: exits immediately (rc 0)
#   dirty: process stays, the unsaved panel is raised (visible after restoring)
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
say() { printf '%s\n' "$*"; }
front() { osascript -e 'tell application "System Events" to get name of first application process whose frontmost is true' 2>/dev/null; }

run_clean() { # run_clean <tag> <method: cmdq|menu>
  local tag="$1" method="$2"
  say "================ $tag (clean, minimize → $method) ================"
  launch "$tag" --new --size 1200x800
  sleep 2.0
  local w; w="$(window_line "$APP_PID" 40)"; say "BEFORE window: $w"
  "$WINCTL" activate "$APP_PID"
  say "AXPress minimize: $(ax_button "minimize button" press)"
  sleep 1.0
  say "AFTER MINIMIZE onscreen (expect 0): $("$WINCTL" info "$APP_PID" | awk -v id="$(echo "$w" | awk '{print $1}')" '$1 == id')"
  say "AXMinimized=$(ax_minimized) frontmost=$(front)"
  if [ "$method" = cmdq ]; then
    say "post ⌘Q via CGEvent.postToPid (keycode 12 + cmd): $("$WINCTL" key "$APP_PID" 12 cmd)"
  else
    say "AXPress Quit menu: $(ax_quit_menu)"
  fi
  say "RESULT: $(wait_exit "$SUB_PID" 8)"
  say "app log: $(cat "$RUNS/$tag.log" 2>/dev/null | tail -3)"
  kill "$APP_PID" 2>/dev/null
}

run_dirty() { # run_dirty <tag> <method> <png>
  local tag="$1" method="$2" png="$3"
  say "================ $tag (dirty, minimize → $method) ================"
  launch "$tag" --new --import "$MEDIA" --append --size 1200x800
  sleep 3.0
  local w; w="$(window_line "$APP_PID" 40)"; say "BEFORE window: $w"
  local wid; wid="$(echo "$w" | awk '{print $1}')"
  "$WINCTL" activate "$APP_PID"
  sleep 0.5
  say "AXPress minimize: $(ax_button "minimize button" press)"
  sleep 1.0
  say "AFTER MINIMIZE onscreen (expect 0): $("$WINCTL" info "$APP_PID" | awk -v id="$wid" '$1 == id')"
  say "AXMinimized=$(ax_minimized) frontmost=$(front)"
  if [ "$method" = cmdq ]; then
    say "post ⌘Q via CGEvent.postToPid: $("$WINCTL" key "$APP_PID" 12 cmd)"
  else
    say "AXPress Quit menu: $(ax_quit_menu)"
  fi
  sleep 2.0
  say "after quit request: process alive=$(alive "$APP_PID" && echo yes || echo no) exit_file=$([ -f "$RUNS/$tag.exit" ] && cat "$RUNS/$tag.exit" || echo none)"
  say "--- restore window (AXMinimized=false) ---"
  ax_set_minimized false
  sleep 1.5
  say "AFTER RESTORE: $("$WINCTL" info "$APP_PID" | awk -v id="$wid" '$1 == id')"
  screencapture -x -o -l "$wid" "$EV/$png"; say "screencapture $png rc=$?"
  say "process still alive (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
  kill "$APP_PID" 2>/dev/null
}

run_clean t1a-clean-cmdq cmdq
run_clean t1b-clean-menu menu
run_dirty t1c-dirty-cmdq cmdq T1c-dirty-minimized-cmdq-panel.png
run_dirty t1d-dirty-menu menu T1d-dirty-minimized-menu-panel.png
