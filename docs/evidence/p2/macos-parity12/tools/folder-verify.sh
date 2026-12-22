#!/usr/bin/env bash
# Issue 41 — linked-folder real-window verification (macOS, 1200x800, normal
# mode, .cghidEventTap synthetic mouse/keyboard). Fixtures live in
# /Volumes/DataExt/tmp/macos-parity12/fixture (not committed):
#   folder-base.room      linked folder B-roll (bookmark + relativePath)
#   folder-nobookmark.room  same without bookmark/relativePath (deterministic
#                         missing state: bookmark resolution cannot find it)
# Screenshots/assertions are collected per scenario; coordinates measured from
# the 1200x800 layout screenshots (folder tile at (12..120, 137..240), banner
# Locate button ~(206,150), context-menu card anchors at the right-click point
# with 26 pt rows / 9 pt separators / 6 pt padding).
set -u
. "$(dirname "$0")/lib.sh"
LOG="${LOG:-$LOGS/folder-verify.log}"
: > "$LOG"
say() { printf '%s\n' "$*" | tee -a "$LOG"; }
lockstate() { ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - | python3 -c 'import json,sys; u=json.load(sys.stdin); print("locked" if any(x.get("CGSSessionScreenIsLocked") for x in u) else "unlocked")'; }
PIX="$(dirname "$0")/pix.py"
FIX="$T/fixture"
ORIG="$T/orig/B-roll"
BROLL="$FIX/B-roll"
if [ "$(lockstate)" = "locked" ]; then say "ABORT: screen is locked ($(date '+%H:%M:%S'))"; exit 90; fi
say "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
say "lock: $(lockstate)"
say "binary: $APP sha256 $(shasum -a 256 "$APP" | cut -d' ' -f1)"
PASS_N=0; FAIL_N=0
pass() { PASS_N=$((PASS_N+1)); say "PASS $*"; }
fail() { FAIL_N=$((FAIL_N+1)); say "FAIL $*"; }
jq1() { qp "$ROOM" "$1"; }
names() { jq1 "sorted([a['name'] for a in d['assets']])"; }
reset_broll() { rm -rf "$BROLL"; mkdir -p "$FIX"; cp -R "$ORIG" "$BROLL"; }
act_sync() { # switch focus to another app then bring ours back frontmost:
  # window deactivation/activation fires observe_window_activation ->
  # on_window_activated_core -> backend.sync_folders(). (appctl hide/unhide
  # does not actually take frontmost in this session; probe-activate.sh.)
  local other
  other=$(pgrep -x tty7-app | head -1)
  [ -z "$other" ] && other=$(pgrep -x Feishu | head -1)
  if [ -n "$other" ]; then
    osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $other) to true" >/dev/null 2>&1
    sleep 0.5
  fi
  raise_app || return 1
  sleep 2.5
}
launch_room() { # launch_room <tag> <room-src>
  ROOM="$T/runs/$1.room"; cp "$2" "$ROOM"
  launch "$1" "$ROOM" || return 1
  trap 'kill "$APP_PID" 2>/dev/null' EXIT
  wake || { stop; return 1; }
  return 0
}

say "== F1: Reload Folder from Disk (folder context menu), add + delete files =="
reset_broll
if launch_room f1 "$FIX/folder-base.room"; then
  shot f1-00-initial
  cp "$FIX/clip2.mp4" "$BROLL/new.mp4"
  rm -f "$BROLL/b.mp4"
  rclick 60 170
  sleep 0.3
  shot f1-01-menu
  click 170 215
  sleep 2.5
  shot f1-02-reloaded
  save
  n=$(names)
  say "assets after reload: $n"
  case "$n" in *"'new'"*) pass "F1 reload added new.mp4";; *) fail "F1 reload added new.mp4 => $n";; esac
  case "$n" in *"'b'"*) fail "F1 reload dropped deleted b.mp4 => $n";; *) pass "F1 reload dropped deleted b.mp4";; esac
  case "$n" in *"'a'"*"'c'"*) pass "F1 reload kept a and Drone/c";; *) fail "F1 reload kept a and Drone/c => $n";; esac
  click 60 170
  sleep 0.5
  shot f1-03-folder-open
  stop
else fail "F1 launch/wake failed"; fi

say "== F2: missing folder -> banner -> Locate… dialog (banner button) -> relinked =="
reset_broll
rm -rf "$T/moved/broll2"; mkdir -p "$T/moved"
NOBM="$FIX/folder-nobookmark.room"
if launch_room f2 "$NOBM"; then
  shot f2-00-top
  click 60 170
  sleep 0.5
  shot f2-01-inside
  cp -R "$BROLL" "$T/moved/broll2"
  rm -rf "$BROLL"
  act_sync
  shot f2-02-missing-banner
  save
  ld=$(python3 "$PIX" ldiff "$SHOTS/f2-01-inside.png" "$SHOTS/f2-02-missing-banner.png")
  say "library panel diff after missing sync: $ld"
  if python3 -c "import sys; sys.exit(0 if $ld > 1.0 else 1)"; then
    pass "F2 activation sync shows the missing banner (library diff=$ld)"
  else
    fail "F2 activation sync shows the missing banner (library diff=$ld)"
  fi
  fp=$(jq1 "d['folders'][0]['path']")
  say "folder path after missing sync: $fp"
  case "$fp" in *"/fixture/B-roll") pass "F2 sync kept the missing folder path";; *) fail "F2 sync kept the missing folder path => $fp";; esac
  click 26 74
  sleep 0.5
  shot f2-03-top-missing
  rclick 60 170
  sleep 0.3
  shot f2-04-menu-missing
  key 53
  sleep 0.3
  click 60 170
  sleep 0.5
  shot f2-05-banner-again
  click 206 150
  sleep 0.6
  shot f2-06-locate-dialog
  typekeys "/volumes/dataext/tmp/macos-parity12/moved/broll2"
  shot f2-07-typed
  key 36
  sleep 2.5
  shot f2-08-located
  save
  fp=$(jq1 "d['folders'][0]['path']")
  paths=$(jq1 "sorted([a['path'] for a in d['assets']])")
  say "folder path after locate: $fp"
  say "asset paths after locate: $paths"
  case "$fp" in *"/moved/broll2") pass "F2 banner Locate relinked the folder ($fp)";; *) fail "F2 banner Locate relinked the folder => $fp";; esac
  case "$paths" in *"/moved/broll2/a.mp4"*) pass "F2 located assets moved with the folder";; *) fail "F2 located assets moved with the folder => $paths";; esac
  stop
else fail "F2 launch/wake failed"; fi

say "== F2b: missing at top level -> folder context menu Locate… -> relinked =="
reset_broll
rm -rf "$T/moved/broll3"
cp -R "$BROLL" "$T/moved/broll3"
rm -rf "$BROLL"
if launch_room f2b "$NOBM"; then
  sleep 0.5
  shot f2b-00-top-missing
  rclick 60 170
  sleep 0.3
  shot f2b-01-menu-missing
  click 170 189
  sleep 0.6
  shot f2b-02-dialog
  typekeys "/volumes/dataext/tmp/macos-parity12/moved/broll3"
  shot f2b-03-typed
  key 36
  sleep 2.5
  shot f2b-04-located
  save
  fp=$(jq1 "d['folders'][0]['path']")
  say "folder path after menu locate: $fp"
  case "$fp" in *"/moved/broll3") pass "F2b context-menu Locate relinked the folder ($fp)";; *) fail "F2b context-menu Locate relinked the folder => $fp";; esac
  stop
else fail "F2b launch/wake failed"; fi

say "== F3: window activation sync (file added + unused file deleted while background) =="
reset_broll
if launch_room f3 "$FIX/folder-base.room"; then
  shot f3-00-initial
  cp "$FIX/clip1.mp4" "$BROLL/d.mp4"
  rm -f "$BROLL/b.mp4"
  act_sync
  shot f3-01-synced
  save
  n=$(names)
  say "assets after activation sync: $n"
  case "$n" in *"'d'"*) pass "F3 activation sync added d.mp4";; *) fail "F3 activation sync added d.mp4 => $n";; esac
  case "$n" in *"'b'"*) fail "F3 activation sync dropped deleted b.mp4 => $n";; *) pass "F3 activation sync dropped deleted b.mp4";; esac
  case "$n" in *"'a'"*"'c'"*) pass "F3 activation sync kept a and Drone/c";; *) fail "F3 activation sync kept a and Drone/c => $n";; esac
  stop
else fail "F3 launch/wake failed"; fi

say "== folder verify complete: PASS=$PASS_N FAIL=$FAIL_N lock=$(lockstate) $(date '+%H:%M:%S') =="
[ "$FAIL_N" -eq 0 ]
