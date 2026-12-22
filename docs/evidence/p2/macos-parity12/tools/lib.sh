#!/usr/bin/env bash
# Shared helpers for the issue 32/38/41/44 macOS real-window mouse verification.
# Synthetic mouse events are posted at the HID tap point (`.cghidEventTap`,
# "hid" in winctl): in this unlocked session with no remote-control session
# that is the tap point AppKit receives (see REPORT.md §1).
# Window-relative coordinates are in window points (the screenshot / 2 on the
# Retina capture, i.e. 1:1 with the 1200x801 downscaled reference images);
# global = window origin + point, never below the window's top-left.
set -u
REPO=/Volumes/DataExt/GitHub/editroom-rs
# Evidence directory (works from the main checkout or a worktree).
EV="$(cd "$(dirname "$0")/.." && pwd)"
T=${MOUSE11_TMP:-/Volumes/DataExt/tmp/macos-parity12}
# The main gate build (evidence feature) in the repo target dir: mtime
# 2026-12-21 20:00, built from main after merge 99b29b1 and before/at the
# docs-only commits up to 507fac0 (code equivalent to main 507fac0).
APP="${APP:-/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/debug/editroom-app}"
WINCTL="$T/bin/winctl"
SETTINGS="$T/fixture/parity12.settings.json"
FIXTURE="$T/fixture/pristine.room"
RUNS="$T/runs"
SHOTS="${SHOTS:-$EV/shots}"
LOGS="${LOGS:-$EV/logs}"
mkdir -p "$RUNS" "$SHOTS" "$LOGS"
say() { printf '%s\n' "$*"; }

# fresh_room <name> -> echo path of a fresh copy of the captions fixture
fresh_room() {
  local path="$RUNS/$1.room"
  cp "$FIXTURE" "$path"
  printf '%s' "$path"
}

wait_window() { # wait_window <pid> <tries> -> sets WID WX WY WW WH
  # Startup briefly reports a transient 1202x803 surface at (134,94); the real
  # content window is 1200x801 at (135,95). Require the 1200x801 window so the
  # synthetic click coordinates are not off by a point.
  local pid="$1" tries="${2:-80}" line last=""
  for _ in $(seq 1 "$tries"); do
    line="$("$WINCTL" info "$pid" 2>/dev/null | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5==1200 && $6==801 {print $1,$3,$4,$5,$6; exit}')"
    if [ -n "$line" ]; then read -r WID WX WY WW WH <<< "$line"; return 0; fi
    last="$("$WINCTL" info "$pid" 2>/dev/null | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>1000 && $6+0>600 {print $1,$3,$4,$5,$6; exit}')"
    sleep 0.2
  done
  if [ -n "$last" ]; then read -r WID WX WY WW WH <<< "$last"; return 0; fi
  return 1
}

launch() { # launch <tag> <room> [extra args...]
  local tag="$1" room="$2"; shift 2
  rm -f "$RUNS/$tag.exit" "$RUNS/$tag.log"
  ( EDITROOM_SETTINGS_PATH="$SETTINGS" "$APP" --open "$room" --size 1200x800 "$@" > "$RUNS/$tag.log" 2>&1; echo $? > "$RUNS/$tag.exit" ) &
  SUB_PID=$!
  APP_PID=""
  for _ in $(seq 1 80); do APP_PID="$(pgrep -P "$SUB_PID" 2>/dev/null | head -1)"; [ -n "$APP_PID" ] && break; sleep 0.05; done
  LAST_TAG="$tag"
  wait_window "$APP_PID" 80 || { say "launch: no window for pid=$APP_PID"; return 1; }
  say "launch tag=$tag pid=$APP_PID win=$WID geom=$WX,$WY ${WW}x$WH"
  sleep 1.2
}

# bring the app frontmost (the other member's spike windows may be frontmost;
# the caller checks this before a burst and re-runs if a spike took over).
activate() {
  local f="" try
  for try in 1 2 3 4 5 6; do
    osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $APP_PID) to true" >/dev/null 2>&1
    sleep 0.3
    f=$(osascript -e 'tell application "System Events" to get unix id of first process whose frontmost is true' 2>/dev/null)
    if [ "$f" = "$APP_PID" ]; then say "frontmost unix id=$f (app=$APP_PID)"; return 0; fi
    sleep 0.3
  done
  say "frontmost unix id=$f (app=$APP_PID) -> NOT FRONTMOST"
  return 1
}

# raise_app: put our window in front right before an action (another app on
# this machine, Feishu, periodically takes focus back within ~1 s).
front_id() { osascript -e 'tell application "System Events" to get unix id of first process whose frontmost is true' 2>/dev/null; }
raise_app() {
  # Other apps on this shared desktop (Feishu, tty7-app, desk-ui-rune) take
  # focus back often; keep re-activating until ours is frontmost (up to ~4 s).
  local try f
  for try in $(seq 1 24); do
    osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $APP_PID) to true" >/dev/null 2>&1
    f=$(front_id)
    if [ "$f" = "$APP_PID" ]; then return 0; fi
    sleep 0.1
  done
  say "raise_app: NOT FRONTMOST (front=$f app=$APP_PID)"
  return 1
}
click() { # click <x> <y> [count] (trailing release: if the mouse-up was lost
  # to a focus steal, the release still completes the click)
  raise_app || return 1
  "$WINCTL" click $((WX + $1)) $((WY + $2)) "${3:-1}" hid >/dev/null
  sleep 0.08
  raise_app >/dev/null 2>&1 || true
  "$WINCTL" release $((WX + $1)) $((WY + $2)) hid >/dev/null 2>&1
  sleep 0.3
}
rclick() { raise_app || return 1; "$WINCTL" rclick $((WX + $1)) $((WY + $2)) hid >/dev/null; sleep 0.45; }
move() { "$WINCTL" move $((WX + $1)) $((WY + $2)) hid >/dev/null; sleep 0.15; }
press() { raise_app || return 1; "$WINCTL" press $((WX + $1)) $((WY + $2)) hid >/dev/null; }
moveheld() { "$WINCTL" moveheld $((WX + $1)) $((WY + $2)) hid >/dev/null; }
release() { "$WINCTL" release $((WX + $1)) $((WY + $2)) hid >/dev/null; }
drag() { # drag x1 y1 x2 y2 (fast drag; a trailing release makes sure a lost
  # mouse-up cannot leave the app in a drag state)
  raise_app || return 1
  "$WINCTL" fastdrag $((WX + $1)) $((WY + $2)) $((WX + $3)) $((WY + $4)) hid >/dev/null
  sleep 0.08
  raise_app >/dev/null 2>&1 || true
  "$WINCTL" release $((WX + $3)) $((WY + $4)) hid >/dev/null 2>&1
  sleep 0.3
}
scroll() { # scroll <x> <y> <dy>
  "$WINCTL" scroll $((WX + $1)) $((WY + $2)) "$3" >/dev/null; sleep 0.35
}
clickmod() { # clickmod <x> <y> shift
  "$WINCTL" clickmod $((WX + $1)) $((WY + $2)) 1 "${3:-}" >/dev/null; sleep 0.35
}
hide_app() { "$T/bin/appctl" hide "$APP_PID" >/dev/null 2>&1; }
unhide_app() { "$T/bin/appctl" activate "$APP_PID" >/dev/null 2>&1; sleep 0.2; }
typekeys() { # typekeys <ascii text> (US keycodes via winctl typekeys/postToPid)
  raise_app >/dev/null 2>&1 || true
  "$WINCTL" typekeys "$APP_PID" "$1" >/dev/null; sleep 0.25
}
key() { # key <keycode> [cmd|shift|cmd-shift]
  local flags="" mods="${2:-}" f
  for f in cmd shift; do case " $mods " in *" $f "*) flags="$flags $f";; esac; done
  "$WINCTL" key "$APP_PID" "$1" $flags >/dev/null; sleep 0.3
}
# Wake the window after launch: the first synthetic click on a freshly
# activated window is swallowed to make it key (AppKit first-mouse), so spend
# it on the blank title bar.
wake() {
  raise_app || return 1
  click 400 24
  sleep 0.25
}
# Cmd+S save; normal mode writes the opened project in place.
save() { key 1 cmd; sleep 0.7; }
# Cmd+Q quit (raises the unsaved panel when dirty).
quit_app() { "$WINCTL" key "$APP_PID" 12 cmd >/dev/null; sleep 0.6; }
shot() { screencapture -x -o -l "$WID" "$SHOTS/$1.png" >/dev/null 2>&1; echo "shot $1.png rc=$? size=$(wc -c < "$SHOTS/$1.png" 2>/dev/null | tr -d ' ')"; }
stop() {
  kill "$APP_PID" 2>/dev/null
  # the subshell writes the exit file and exits; do not wait forever
  for _ in $(seq 1 20); do kill -0 "$SUB_PID" 2>/dev/null || break; sleep 0.1; done
  kill -9 "$APP_PID" 2>/dev/null
  say "stopped tag=$LAST_TAG exit=$(cat "$RUNS/${LAST_TAG}.exit" 2>/dev/null || echo killed)"
}

# other_busy -> rc 0 when another session's editroom-app or on-screen spike
# process is running (its window would go frontmost / cover the screen).
other_busy() {
  ps -axo pid=,comm= | awk -v me="${APP_PID:-0}" '$1 != me && ($2 ~ /\/editroom-app$/ || $2 ~ /\/spike-[ab]-/) { found = 1 } END { exit !found }'
}
wait_quiet() { # wait_quiet [max-tenths]
  local max="${1:-600}" n=0
  while other_busy && [ "$n" -lt "$max" ]; do sleep 0.2; n=$((n + 1)); done
  [ "$n" -lt "$max" ]
}
wait_exit() { # wait_exit [timeout-s]
  local t="${1:-10}" waited=0
  while kill -0 "$SUB_PID" 2>/dev/null && [ "$waited" -lt $((t * 10)) ]; do sleep 0.1; waited=$((waited + 1)); done
  sleep 0.3
  if kill -0 "$SUB_PID" 2>/dev/null; then echo "still alive"; return 1; fi
  echo "exited rc=$(cat "$RUNS/${LAST_TAG}.exit" 2>/dev/null || echo '?')"
  return 0
}
qp() { python3 -c "import json,sys; d=json.load(open(sys.argv[1]))['project']; print(eval(sys.argv[2], {'d':d}))" "$1" "$2"; }
# spike_busy -> rc 0 while the other member's on-screen spike run is active
spike_busy() { ps -axo comm | grep -qE '/spike-[ab]-|spike-[ab]-(audio|video)$'; }

# ensure_front -> rc 0 when our window is frontmost (ready for
# .cghidEventTap clicks). Another session's script-mode window may be up at
# the same time; it ignores real mouse events, so we only need to be on top
# (activate retries until the frontmost application is ours).
ensure_front() {
  activate
}
# guard_quiet -> rc 0 when no other session's app is currently running
guard_quiet() {
  if other_busy; then say "ABORT: another editroom-app/spike process is running"; return 1; fi
  return 0
}

# wait_quiet_soft <max-tenths> -> rc 0 when quiet, rc 1 if still busy but carry on
wait_quiet_soft() {
  local max="${1:-150}" n=0
  while other_busy && [ "$n" -lt "$max" ]; do sleep 0.2; n=$((n + 1)); done
  [ "$n" -lt "$max" ]
}
