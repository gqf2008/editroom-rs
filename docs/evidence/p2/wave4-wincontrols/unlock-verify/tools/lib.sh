#!/usr/bin/env bash
# Shared helpers for the issue-27 unlock-verify runs (source this file).
# Every app launch gets an isolated settings file with app.language=en.
APP="${APP:-/Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app}"
WINCTL="${WINCTL:-/Volumes/DataExt/tmp/verify27/winctl}"
RUNS="${RUNS:-/Volumes/DataExt/tmp/verify27/runs}"
mkdir -p "$RUNS"

# launch <tag> [app args...] -> sets APP_PID (the app process) and SUB_PID
launch() {
  local tag="$1"; shift
  local settings="$RUNS/$tag.settings.json"
  printf '{\n  "app.language": "en"\n}\n' > "$settings"
  rm -f "$RUNS/$tag.exit" "$RUNS/$tag.log"
  ( EDITROOM_SETTINGS_PATH="$settings" "$APP" "$@" > "$RUNS/$tag.log" 2>&1; echo $? > "$RUNS/$tag.exit" ) &
  SUB_PID=$!
  APP_PID=""
  for _ in $(seq 1 40); do
    APP_PID="$(pgrep -P "$SUB_PID" 2>/dev/null | head -1)"
    [ -n "$APP_PID" ] && break
    sleep 0.05
  done
  LAST_TAG="$tag"
  echo "launch tag=$tag sub=$SUB_PID app=$APP_PID args: $*"
}

# window_line <pid> [tries] -> "id onscreen x y w h" of the on-screen layer-0
# window (largest-area candidate that is onscreen), or empty.
window_line() {
  local pid="$1" tries="${2:-40}" line
  for _ in $(seq 1 "$tries"); do
    line="$("$WINCTL" info "$pid" 2>/dev/null | awk '$1 ~ /^[0-9]+$/ && $2 == 1 && $5+0 > 100 {print $1, $2, $3, $4, $5, $6; exit}')"
    if [ -n "$line" ]; then printf '%s' "$line"; return 0; fi
    sleep 0.25
  done
  return 1
}

# alive <pid> -> rc 0 when the process exists
alive() { kill -0 "$1" 2>/dev/null; }

# wait_exit <subshell-pid> <timeout-seconds> -> prints "exited rc=<n>" or "still alive"
# After the subshell is gone the exit file is retried for up to 1 s (the
# subshell writes it right before exiting; this also covers a polling race).
wait_exit() {
  local sub="$1" timeout="${2:-10}" waited=0 rc="(no exit file)"
  while alive "$sub" && [ "$waited" -lt $((timeout * 10)) ]; do
    sleep 0.1; waited=$((waited + 1))
  done
  if alive "$sub"; then
    echo "still alive after ${timeout}s"
    return 1
  fi
  for _ in $(seq 1 10); do
    if [ -f "$RUNS/${LAST_TAG:-x}.exit" ]; then
      rc="$(cat "$RUNS/${LAST_TAG:-x}.exit")"
      break
    fi
    sleep 0.1
  done
  echo "exited rc=$rc"
}

# AX helpers via System Events, addressing the app process by $APP_PID
# (unix id) so a second editroom-app from another session can never be hit.
ax_button() { # ax_button <description> press|get
  local desc="$1" verb="$2"
  case "$verb" in
    press)
      osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to click (first UI element of window 1 whose description is \"$desc\")" 2>&1 ;;
    get)
      osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to get {role, description, position, size} of (first UI element of window 1 whose description is \"$desc\")" 2>&1 ;;
  esac
}

ax_minimized() { # print AXMinimized of window 1
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to get value of attribute \"AXMinimized\" of window 1" 2>&1
}
ax_set_minimized() { # ax_set_minimized false
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to set value of attribute \"AXMinimized\" of window 1 to $1" 2>&1
}

ax_quit_menu() { # press the app menu's Quit item through AX (works for background apps)
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to click menu item \"Quit editroom-rs\" of menu 1 of menu bar item \"editroom-app\" of menu bar 1" 2>&1
}
