#!/usr/bin/env bash
# Issue 26 real-window verification (macOS, unlocked session):
# external termination (NSRunningApplication.terminate() = kAEQuitApplication
# AppleEvent, the Dock Quit / logout / shutdown path) must reach the same
# Save / Discard / Cancel panel as ⌘Q; in-app paths must keep working.
# Usage: docs/evidence/p2/appquit14/tools/run.sh
# Requires: swiftc-built winctl + terminate in $T/bin (built by build-tools.sh),
# this checkout's evidence-enabled debug binary ($APP, derived from
# scripts/lib/target-dir.sh; override with APP=...), an unlocked session.
set -u
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
EV="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO="$(cd "$EV/../../../.." && pwd)"
cd "$REPO" || exit 1
. "$REPO/scripts/lib/target-dir.sh"
T=/Volumes/DataExt/tmp/appquit14
BIN="$T/bin"
WINCTL="$BIN/winctl"
TERMINATE="$BIN/terminate"
FRONTPID="$BIN/frontpid"
APP="${APP:-${CARGO_TARGET_DIR:-$REPO/target}/debug/editroom-app}"
SETTINGS="$T/fixture/appquit14.settings.json"
FIXTURE="$T/fixture/appquit14.room"
MEDIA="$T/media/clip-b.mp4"
RUNS="$T/runs"
SHOTS="$EV/shots"
LOGS="$EV/logs"
mkdir -p "$RUNS" "$SHOTS" "$LOGS"
# Every shot in the final round must be written by this run: drop earlier
# images so a failed capture can never be checked against a stale file.
rm -f "$SHOTS"/*.png
LOG="$LOGS/run.log"
: > "$LOG"
say() { printf '%s\n' "$*" | tee -a "$LOG"; }
run() { "$@" 2>&1 | tee -a "$LOG"; }
PANELCHECK="$EV/tools/panelcheck.py"

SUB_PID=""
APP_PID=""
WID=""
WX=0; WY=0; WW=0; WH=0
LAST_TAG=""
SHOT_FAILS=0

lock_state() {
  local s
  s="$(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | grep -o 'CGSSessionScreenIsLocked[^,}]*' || true)"
  if [ -z "$s" ]; then echo "unlocked (no CGSSessionScreenIsLocked key)"; else echo "LOCKED ($s)"; fi
}

cleanup_app() {
  [ -n "$APP_PID" ] || return 0
  if kill -0 "$APP_PID" 2>/dev/null; then
    kill "$APP_PID" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$SUB_PID" 2>/dev/null || break; sleep 0.05; done
    kill -9 "$APP_PID" 2>/dev/null
  fi
  APP_PID=""; SUB_PID=""; WID=""
}

launch() { # launch <tag> [app args...]
  local tag="$1"; shift
  cleanup_app
  LAST_TAG="$tag"
  rm -f "$RUNS/$tag.exit" "$RUNS/$tag.log"
  ( EDITROOM_SETTINGS_PATH="$SETTINGS" "$APP" "$@" > "$RUNS/$tag.log" 2>&1; echo $? > "$RUNS/$tag.exit" ) &
  SUB_PID=$!
  APP_PID=""
  for _ in $(seq 1 100); do APP_PID="$(pgrep -P "$SUB_PID" 2>/dev/null | head -1)"; [ -n "$APP_PID" ] && break; sleep 0.05; done
  local line=""
  for _ in $(seq 1 100); do
    line="$("$WINCTL" info "$APP_PID" 2>/dev/null | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$2,$3,$4,$5,$6; exit}')"
    [ -n "$line" ] && break
    sleep 0.25
  done
  if [ -z "$line" ]; then say "launch $tag FAILED: no window for pid=$APP_PID"; return 1; fi
  read -r WID _ WX WY WW WH <<< "$line"
  sleep 1.4
  say "launch tag=$tag pid=$APP_PID win=$WID geom=$WX,$WY ${WW}x${WH}"
  front || true
}

# Brings our app frontmost and checks it really is (another session's app or
# chat client can take focus / cover the window; a covered window screenshots
# stale content or fails to capture, and synthetic clicks land on the cover).
# Tries NSRunningApplication.activate, AXRaise and System Events frontmost.
front() {
  local f="" try
  for try in 1 2 3 4 5 6 7 8; do
    "$WINCTL" activate "$APP_PID" >/dev/null 2>&1 || true
    osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to perform action \"AXRaise\" of window 1" >/dev/null 2>&1 || true
    sleep 0.25
    f="$("$FRONTPID" 2>/dev/null)"
    if [ "$f" = "$APP_PID" ]; then say "frontmost=$f (app=$APP_PID)"; return 0; fi
    osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $APP_PID) to true" >/dev/null 2>&1 || true
    sleep 0.25
    f="$("$FRONTPID" 2>/dev/null)"
    if [ "$f" = "$APP_PID" ]; then say "frontmost=$f (app=$APP_PID)"; return 0; fi
  done
  say "frontmost=$f (app=$APP_PID) -> NOT FRONTMOST"
  return 1
}

alive() { [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; }

wait_exit() { # wait_exit <timeout-seconds> -> prints "exited rc=<n>" / "still alive"
  local timeout="${1:-10}" waited=0 rc="(no exit file)"
  while kill -0 "$SUB_PID" 2>/dev/null && [ "$waited" -lt $((timeout * 10)) ]; do sleep 0.1; waited=$((waited + 1)); done
  if kill -0 "$SUB_PID" 2>/dev/null; then echo "still alive after ${timeout}s"; return 1; fi
  for _ in $(seq 1 15); do
    if [ -f "$RUNS/$LAST_TAG.exit" ]; then rc="$(cat "$RUNS/$LAST_TAG.exit")"; break; fi
    sleep 0.1
  done
  echo "exited rc=$rc"
  [ "$rc" = "0" ]
}

# Takes a fresh screenshot: any previous file of the same name is removed
# first, so neither a failed capture nor a stale earlier-round image can
# satisfy panelcheck. Fails (and increments SHOT_FAILS) when screencapture
# returns non-zero or no non-empty file was written this call.
shot() { # shot <name> -> 0 only when a fresh screenshot was written now
  local name="$1" path="$SHOTS/$1.png" rc size mtime
  rm -f "$path"
  front >/dev/null 2>&1 || true
  sleep 0.15
  screencapture -x -o -l "$WID" "$path" 2>/dev/null
  rc=$?
  if [ "$rc" -ne 0 ] || [ ! -s "$path" ]; then
    size="$(wc -c < "$path" 2>/dev/null | tr -d ' ')"
    say "shot $name FAIL rc=$rc file=${size:-missing} (removed)"
    rm -f "$path"
    SHOT_FAILS=$((SHOT_FAILS + 1))
    return 1
  fi
  size="$(wc -c < "$path" | tr -d ' ')"
  mtime="$(stat -f '%Sm' -t '%F %T' "$path")"
  say "shot $name rc=$rc size=$size mtime=$mtime"
  return 0
}

panel_button() { # panel_button cancel|discard|save -> global click point
  local left=$(( WX + (WW - 480) / 2 )) cy=$(( WY + 429 ))
  case "$1" in
    cancel) echo "$(( left + 271 )) $cy" ;;
    discard) echo "$(( left + 359 )) $cy" ;;
    save) echo "$(( left + 428 )) $cy" ;;
  esac
}

click_button() { # click_button cancel|discard|save
  local x y
  read -r x y <<< "$(panel_button "$1")"
  front || true
  "$WINCTL" click "$x" "$y" 1 hid >/dev/null 2>&1
  sleep 0.8
  say "click $1 at global $x,$y"
}

key() { # key <keycode> [cmd]
  local flags=""
  [ "${2:-}" = "cmd" ] && flags="cmd"
  "$WINCTL" key "$APP_PID" "$1" $flags >/dev/null 2>&1
  sleep 0.6
  say "key code=$1 ${flags}"
}

fresh_room() { local p="$RUNS/$1.room"; cp "$FIXTURE" "$p"; echo "$p"; }
room_sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
room_counts() { python3 -c 'import json,sys; d=json.load(open(sys.argv[1]))["project"]; print("assets=%d clips=%d" % (len(d.get("assets",[])), len(d.get("clips",[]))))' "$1"; }

check_panel() { # check_panel <name> <before.png>
  if [ ! -s "$SHOTS/$2.png" ] || [ ! -s "$SHOTS/$1.png" ]; then
    say "panelcheck $1: missing screenshot (before=$([ -s "$SHOTS/$2.png" ] && echo ok || echo missing) panel=$([ -s "$SHOTS/$1.png" ] && echo ok || echo missing))"
    return 1
  fi
  python3 "$PANELCHECK" "$SHOTS/$2.png" "$SHOTS/$1.png" | tee -a "$LOG"
  return "${PIPESTATUS[0]}"
}

terminate_app() {
  "$TERMINATE" "$APP_PID" 2>&1 | tee -a "$LOG"
  sleep 0.9
}

"$EV/tools/setup.sh" | tee -a "$LOG"
say "=== issue 26 external termination verification ==="
say "date=$(date '+%F %T %z') session=$(lock_state) app=$APP"
say "app_sha256=$(shasum -a 256 "$APP" | cut -d' ' -f1)"
caffeinate -d -i -u -t 1800 & CAFF=$!
trap 'cleanup_app; kill "$CAFF" 2>/dev/null' EXIT
PASS=0; FAIL=0
verdict() { if [ "$1" = "1" ]; then say "VERDICT $2: PASS"; PASS=$((PASS + 1)); else say "VERDICT $2: FAIL"; FAIL=$((FAIL + 1)); fi; }

# ---- T1: clean project, external termination -> immediate exit, no panel --
say ""
say "== T1 clean project external termination (no panel, immediate rc 0) =="
ROOM=$(fresh_room t1)
launch t1 --open "$ROOM" --size 1200x800 --stats || exit 1
HOOK_N=$(grep -c 'external termination hook installed' "$RUNS/t1.log")
say "log: $HOOK_N hook-installed line(s); $(grep 'hook' "$RUNS/t1.log" | head -1)"
terminate_app
OUT=$(wait_exit 10); say "$OUT"
STATS_N=$(grep -c '^editroom-app: stats' "$RUNS/t1.log")
say "clean external termination --stats lines=$STATS_N: $(grep '^editroom-app: stats' "$RUNS/t1.log" | head -1)"
if echo "$OUT" | grep -q 'exited rc=0' && [ "$HOOK_N" = 1 ] && [ "$STATS_N" = 1 ]; then
  verdict 1 T1-clean-external-terminate
else
  verdict 0 T1-clean-external-terminate
fi

# ---- T2: dirty project, external termination -> Later + panel; Cancel mouse
say ""
say "== T2 dirty project external termination: panel (Later), Cancel by mouse click, then Discard by ⌘D =="
SHOT_FAILS=0
ROOM=$(fresh_room t2)
SHA_BEFORE=$(room_sha "$ROOM")
COUNTS_BEFORE=$(room_counts "$ROOM")
launch t2 --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
shot T2-before
terminate_app
if alive; then say "alive after external terminate (NSTerminateLater): yes"; else say "alive after external terminate: NO"; fi
shot T2-panel
check_panel T2-panel T2-before; PC=$?
terminate_alive=0; alive && terminate_alive=1
click_button cancel
alive && cancel_alive=1 || cancel_alive=0
say "alive after Cancel click: $([ "$cancel_alive" = 1 ] && echo yes || echo NO)"
shot T2-after-cancel
say "after-cancel sha vs before: $(shasum -a 256 "$SHOTS/T2-before.png" "$SHOTS/T2-after-cancel.png" | awk '{print $1}' | uniq | wc -l | tr -d ' ') distinct(s)"
# a second external terminate must find the dirty project still dirty and ask again
terminate_app
alive && after_cancel_dirty=1 || after_cancel_dirty=0
shot T2-panel2
check_panel T2-panel2 T2-before; PC2=$?
key 2 cmd   # ⌘D = Discard
OUT=$(wait_exit 12); say "$OUT"
SHA_AFTER=$(room_sha "$ROOM")
say "room sha before=$SHA_BEFORE after=$SHA_AFTER unchanged=$([ "$SHA_BEFORE" = "$SHA_AFTER" ] && echo yes || echo no)"
if [ "$SHOT_FAILS" = 0 ] && [ "$terminate_alive" = 1 ] && [ "$PC" = 0 ] && [ "$cancel_alive" = 1 ] && [ "$after_cancel_dirty" = 1 ] && [ "$PC2" = 0 ] && [ "$SHA_BEFORE" = "$SHA_AFTER" ] && echo "$OUT" | grep -q 'exited rc=0'; then
  verdict 1 T2-external-cancel-discard
else
  verdict 0 T2-external-cancel-discard
fi

# ---- T3: dirty project, external termination -> Save (Enter) writes + exits
say ""
say "== T3 dirty project external termination: Save (Enter) writes the edit and exits rc 0 =="
SHOT_FAILS=0
ROOM=$(fresh_room t3)
SHA_BEFORE=$(room_sha "$ROOM")
COUNTS_BEFORE=$(room_counts "$ROOM")
launch t3 --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
shot T3-before
terminate_app
alive && t3_alive=1 || t3_alive=0
shot T3-panel
check_panel T3-panel T3-before; PC=$?
key 36   # Enter = Save
OUT=$(wait_exit 15); say "$OUT"
SHA_AFTER=$(room_sha "$ROOM")
COUNTS_AFTER=$(room_counts "$ROOM")
say "room sha before=$SHA_BEFORE after=$SHA_AFTER changed=$([ "$SHA_BEFORE" != "$SHA_AFTER" ] && echo yes || echo no) counts $COUNTS_BEFORE -> $COUNTS_AFTER"
if [ "$SHOT_FAILS" = 0 ] && [ "$t3_alive" = 1 ] && [ "$PC" = 0 ] && echo "$OUT" | grep -q 'exited rc=0' && [ "$SHA_BEFORE" != "$SHA_AFTER" ] && [ "$COUNTS_BEFORE" != "$COUNTS_AFTER" ]; then
  verdict 1 T3-external-save
else
  verdict 0 T3-external-save
fi

# ---- T4: in-app ⌘Q regression (panel, Escape cancel, Discard exits once)
say ""
say "== T4 in-app ⌘Q regression: dirty panel, Escape Cancel, then ⌘Q + ⌘D Discard exits rc 0 (no re-ask) =="
SHOT_FAILS=0
ROOM=$(fresh_room t4)
SHA_BEFORE=$(room_sha "$ROOM")
launch t4 --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
shot T4-before
key 12 cmd   # ⌘Q
alive && t4_alive=1 || t4_alive=0
shot T4-panel
check_panel T4-panel T4-before; PC=$?
key 53   # Escape = Cancel
alive && t4_cancel_alive=1 || t4_cancel_alive=0
shot T4-after-cancel
key 12 cmd   # ⌘Q again
sleep 0.4
key 2 cmd    # ⌘D Discard
OUT=$(wait_exit 12); say "$OUT"
SHA_AFTER=$(room_sha "$ROOM")
say "room sha unchanged=$([ "$SHA_BEFORE" = "$SHA_AFTER" ] && echo yes || echo no)"
if [ "$SHOT_FAILS" = 0 ] && [ "$t4_alive" = 1 ] && [ "$PC" = 0 ] && [ "$t4_cancel_alive" = 1 ] && [ "$SHA_BEFORE" = "$SHA_AFTER" ] && echo "$OUT" | grep -q 'exited rc=0'; then
  verdict 1 T4-inapp-quit-discard
else
  verdict 0 T4-inapp-quit-discard
fi

# ---- T4b: in-app ⌘Q Save (Enter) still saves and exits once ---------------
say ""
say "== T4b in-app ⌘Q regression: Save (Enter) writes the edit and exits rc 0 =="
ROOM=$(fresh_room t4b)
SHA_BEFORE=$(room_sha "$ROOM")
COUNTS_BEFORE=$(room_counts "$ROOM")
launch t4b --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
key 12 cmd
sleep 0.3
key 36   # Enter = Save
OUT=$(wait_exit 15); say "$OUT"
SHA_AFTER=$(room_sha "$ROOM")
COUNTS_AFTER=$(room_counts "$ROOM")
say "room sha changed=$([ "$SHA_BEFORE" != "$SHA_AFTER" ] && echo yes || echo no) counts $COUNTS_BEFORE -> $COUNTS_AFTER"
if echo "$OUT" | grep -q 'exited rc=0' && [ "$SHA_BEFORE" != "$SHA_AFTER" ]; then
  verdict 1 T4b-inapp-quit-save
else
  verdict 0 T4b-inapp-quit-save
fi

# ---- T5: red button on a dirty project still raises the panel -------------
say ""
say "== T5 red window button on a dirty project (AXPress close button) =="
SHOT_FAILS=0
ROOM=$(fresh_room t5)
launch t5 --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
sleep 1.0
shot T5-before
front || true
AXOUT=$(osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to click (first UI element of window 1 whose description is \"close button\")" 2>&1)
say "AXPress close: $AXOUT"
sleep 1.8
alive && t5_alive=1 || t5_alive=0
say "alive after red button on dirty: $([ "$t5_alive" = 1 ] && echo yes || echo NO) window: $("$WINCTL" info "$APP_PID" 2>/dev/null | awk '$1 ~ /^[0-9]+$/ && $2==1 {print $1" onscreen="$2; exit}')"
shot T5-panel
check_panel T5-panel T5-before; PC=$?
key 53
alive && t5_cancel=1 || t5_cancel=0
if [ "$SHOT_FAILS" = 0 ] && [ "$t5_alive" = 1 ] && [ "$PC" = 0 ] && [ "$t5_cancel" = 1 ]; then verdict 1 T5-red-button-dirty; else verdict 0 T5-red-button-dirty; fi

# ---- T6: Quit menu on a dirty project still raises the panel --------------
say ""
say "== T6 Quit menu item on a dirty project (System Events menu click) =="
SHOT_FAILS=0
ROOM=$(fresh_room t6)
launch t6 --open "$ROOM" --import "$MEDIA" --append --size 1200x800 || exit 1
shot T6-before
M="$(osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to click menu item \"Quit editroom-rs\" of menu 1 of menu bar item \"editroom-app\" of menu bar 1" 2>&1)"
say "menu Quit click: $M"
sleep 1.0
alive && t6_alive=1 || t6_alive=0
if ! shot T6-panel; then
  # Focus was stolen (e.g. a chat app took frontmost and covered the window):
  # wake the app, re-trigger the Quit menu item (the panel is already up;
  # a repeated Quit keeps it) and try the fresh capture once more.
  say "T6 retry: waking app and re-triggering Quit menu"
  front || true
  sleep 0.5
  M2="$(osascript -e "tell application \"System Events\" to tell (first process whose unix id is $APP_PID) to click menu item \"Quit editroom-rs\" of menu 1 of menu bar item \"editroom-app\" of menu bar 1" 2>&1)"
  say "menu Quit click (retry): $M2"
  sleep 0.8
  alive && t6_alive=1 || t6_alive=0
  shot T6-panel || true
fi
check_panel T6-panel T6-before; PC=$?
key 53
if [ "$SHOT_FAILS" = 0 ] && [ "$t6_alive" = 1 ] && [ "$PC" = 0 ]; then verdict 1 T6-quit-menu-dirty; else verdict 0 T6-quit-menu-dirty; fi

cleanup_app
say ""
say "=== summary: PASS=$PASS FAIL=$FAIL session_end=$(lock_state) date_end=$(date '+%F %T %z') ==="
[ "$FAIL" = 0 ]
