#!/usr/bin/env bash
# Issue 38 residual — Wave 6 17-item interaction checklist re-run in the macOS
# real window (1200x800, normal mode, .cghidEventTap synthetic mouse via winctl).
# Mirrors docs/evidence/p2/wave6-ui/verify.sh; coordinates measured from the
# 1200x800 window screenshots (timeline x0=176, 168 px/s). Each item runs in a
# fresh copy of the pristine fixture and is retried if the shared desktop's
# other apps stole focus mid-action (see REPORT.md).
set -u
. "$(dirname "$0")/lib.sh"
LOG="${LOG:-$LOGS/w6-verify.log}"
: > "$LOG"
say() { printf '%s\n' "$*" | tee -a "$LOG"; }
lockstate() { ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - | python3 -c 'import json,sys; u=json.load(sys.stdin); print("locked" if any(x.get("CGSSessionScreenIsLocked") for x in u) else "unlocked")'; }
PIX="$(dirname "$0")/pix.py"
# plock: print locked/unlocked, rc 1 when locked
if [ "$(lockstate)" = "locked" ]; then say "ABORT: screen is locked ($(date '+%H:%M:%S'))"; exit 90; fi
say "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
say "lock: $(lockstate)"
say "binary: $APP sha256 $(shasum -a 256 "$APP" | cut -d' ' -f1)"
PASS_N=0; FAIL_N=0
pass() { PASS_N=$((PASS_N+1)); say "PASS $*"; }
fail() { FAIL_N=$((FAIL_N+1)); say "FAIL $*"; }
jq1() { qp "$ROOM" "$1"; }
# launch_fresh <tag>: fresh room copy + normal-mode window + wake (blanks the
# first-mouse click on the blank title bar)
launch_fresh() {
  ROOM=$(fresh_room "$1")
  launch "$1" "$ROOM" || return 1
  trap 'kill "$APP_PID" 2>/dev/null' EXIT
  wake || { stop; return 1; }
  return 0
}

say "== items 1-4: track header M / S / eye / lock =="
if launch_fresh w6h; then
  shot w6-00-initial
  for i in 1 2 3 4 5; do
    [ "$(jq1 "d['audioTracks'][0]['muted']")" = "True" ] || click 51 684
    [ "$(jq1 "d['audioTracks'][1]['solo']")" = "True" ] || click 75 739
    [ "$(jq1 "d['videoTracks'][0]['hidden']")" = "True" ] || click 135 619
    [ "$(jq1 "d['videoTracks'][1]['locked']")" = "True" ] || click 158 565
    save
    if [ "$(jq1 "d['audioTracks'][0]['muted']")" = "True" ] && \
       [ "$(jq1 "d['audioTracks'][1]['solo']")" = "True" ] && \
       [ "$(jq1 "d['videoTracks'][0]['hidden']")" = "True" ] && \
       [ "$(jq1 "d['videoTracks'][1]['locked']")" = "True" ]; then break; fi
  done
  shot w6-01-track-keys
  [ "$(jq1 "d['audioTracks'][0]['muted']")" = "True" ] && pass "1 track header M (A1 muted) [attempt $i]" || fail "1 track header M (A1 muted) => $(jq1 "d['audioTracks'][0]['muted']")"
  [ "$(jq1 "d['audioTracks'][1]['solo']")" = "True" ] && pass "2 track header S (A2 solo) [attempt $i]" || fail "2 track header S (A2 solo) => $(jq1 "d['audioTracks'][1]['solo']")"
  [ "$(jq1 "d['videoTracks'][0]['hidden']")" = "True" ] && pass "3 track header eye (V1 hidden) [attempt $i]" || fail "3 track header eye (V1 hidden) => $(jq1 "d['videoTracks'][0]['hidden']")"
  [ "$(jq1 "d['videoTracks'][1]['locked']")" = "True" ] && pass "4 track header lock (V2 locked) [attempt $i]" || fail "4 track header lock (V2 locked) => $(jq1 "d['videoTracks'][1]['locked']")"
  stop
else fail "1-4 launch/wake failed"; fi

say "== item 5: gain pill drag +20 px -> gainDB 3.0 =="
for attempt in 1 2 3; do
  launch_fresh w6g || { fail "5 launch/wake failed"; break; }
  drag 132 684 152 684
  save
  shot w6-02-gain-pill
  v=$(jq1 "d['audioTracks'][0]['gainDB']")
  stop
  if python3 -c "import sys; sys.exit(0 if abs($v-3.0)<1e-6 else 1)"; then pass "5 gain pill drag +20px -> gainDB $v [attempt $attempt]"; break; fi
  if [ "$attempt" = 3 ]; then fail "5 gain pill drag +20px -> gainDB $v"; fi
done

say "== items 6-7: inspector Exposure slider + Shadows colour wheel =="
for attempt in 1 2 3; do
  launch_fresh w6i || { fail "6-7 launch/wake failed"; break; }
  click 500 620
  sleep 0.4
  drag 1045 378 1078 378
  drag 938 262 950 239
  save
  shot w6-03-inspector-grade
  ex=$(jq1 "(((d['clips'][0].get('grade') or {}).get('exposure')) or 0.0)")
  sy=$(jq1 "abs(((((d['clips'][0].get('grade') or {}).get('shadows') or {}).get('y')) or 0.0))")
  stop
  ok=$(python3 -c "print(0.2 < $ex < 2.0 and abs($ex) > 0.05 and $sy > 0.2)")
  if [ "$ok" = "True" ]; then
    pass "6 inspector Exposure slider commits (exposure=$ex) [attempt $attempt]"
    pass "7 inspector Shadows wheel commits (|shadows.y|=$sy) [attempt $attempt]"
    break
  fi
  if [ "$attempt" = 3 ]; then
    fail "6 inspector Exposure slider commits (exposure=$ex)"
    fail "7 inspector Shadows wheel commits (|shadows.y|=$sy)"
  fi
done

say "== item 8: fade handle drag +30 px -> snapFrame fadeIn 35/30 =="
for attempt in 1 2 3; do
  launch_fresh w6f || { fail "8 launch/wake failed"; break; }
  drag 344 602 374 602
  save
  shot w6-04-fade-drag
  v=$(jq1 "d['clips'][0]['fadeIn']")
  stop
  if python3 -c "import sys; sys.exit(0 if abs($v-35.0/30.0)<1e-6 else 1)"; then pass "8 fade handle drag +30px -> snapFrame fadeIn $v [attempt $attempt]"; break; fi
  if [ "$attempt" = 3 ]; then fail "8 fade handle drag +30px -> fadeIn $v"; fi
done

say "== item 9: gain line drag +15 px down -> gainDB -26.9 =="
for attempt in 1 2 3; do
  launch_fresh w6l || { fail "9 launch/wake failed"; break; }
  drag 300 673 300 688
  save
  shot w6-05-gain-line
  v=$(jq1 "d['clips'][2]['gainDB']")
  stop
  if python3 -c "import sys; sys.exit(0 if abs($v+26.9)<0.2 else 1)"; then pass "9 gain line drag +15px -> gainDB $v [attempt $attempt]"; break; fi
  if [ "$attempt" = 3 ]; then fail "9 gain line drag +15px -> gainDB $v"; fi
done

say "== item 10: marker flag click (panel) + drag by name to 2.0 s =="
for attempt in 1 2 3; do
  launch_fresh w6m || { fail "10 launch/wake failed"; break; }
  shot w6-06-before
  click 347 496
  sleep 0.4
  shot w6-06-marker-panel
  d=$(python3 "$PIX" pdiff "$SHOTS/w6-06-before.png" "$SHOTS/w6-06-marker-panel.png")
  drag 362 497 512 497
  sleep 0.3
  save
  shot w6-07-marker-drag
  t=$(jq1 "d['markers'][0]['time']")
  stop
  ok=$(python3 -c "print($d > 1.0 and abs($t-2.0)<1e-6)")
  if [ "$ok" = "True" ]; then
    pass "10a marker flag click opens panel + seeks (inspector diff=$d) [attempt $attempt]"
    pass "10b marker drag by name -> time $t [attempt $attempt]"
    break
  fi
  if [ "$attempt" = 3 ]; then
    fail "10a marker flag click opens panel (inspector diff=$d)"
    fail "10b marker drag by name -> time $t"
  fi
done

say "== items 11-13: vertical / horizontal splitter drags + no sticky after release =="
for attempt in 1 2; do
  launch_fresh w6s || { fail "11-13 launch/wake failed"; break; }
  shot w6-08-before-vsplit
  drag 252 300 292 300
  shot w6-09-after-vsplit
  shot w6-10-before-hsplit
  drag 600 440 600 410
  sleep 0.3
  shot w6-11-after-hsplit
  move 700 300; sleep 0.2; move 600 200; sleep 0.3
  shot w6-12-after-hsplit-move
  save
  vb0=$(python3 "$PIX" vboundary "$SHOTS/w6-08-before-vsplit.png")
  vb1=$(python3 "$PIX" vboundary "$SHOTS/w6-09-after-vsplit.png")
  t0=$(python3 "$PIX" cliptop "$SHOTS/w6-10-before-hsplit.png")
  t1=$(python3 "$PIX" cliptop "$SHOTS/w6-11-after-hsplit.png")
  t2=$(python3 "$PIX" cliptop "$SHOTS/w6-12-after-hsplit-move.png")
  stop
  if [ -n "$vb0" ] && [ -n "$vb1" ] && [ $((vb1-vb0)) -ge 39 ] && [ $((vb1-vb0)) -le 41 ] && \
     [ -n "$t0" ] && [ -n "$t1" ] && [ $((t0-t1)) -ge 29 ] && [ $((t0-t1)) -le 30 ] && \
     [ "$t1" = "$t2" ]; then
    pass "11 vertical splitter drag +40 => boundary $vb0 -> $vb1 [attempt $attempt]"
    pass "12 horizontal splitter drag -30 => clip top $t0 -> $t1 [attempt $attempt]"
    pass "13 no sticky splitter after release => clip top stays $t2"
    break
  fi
  if [ "$attempt" = 2 ]; then
    fail "11 vertical splitter drag +40 => boundary $vb0 -> $vb1"
    fail "12 horizontal splitter drag -30 => clip top $t0 -> $t1"
    fail "13 no sticky splitter after release => clip top $t2"
  fi
done

say "== item 14: + Video zone adds a video track =="
for attempt in 1 2 3; do
  launch_fresh w6v || { fail "14 launch/wake failed"; break; }
  click 40 524
  save
  shot w6-13-add-video-track
  n=$(jq1 "len(d['videoTracks'])")
  stop
  if [ "$n" = "3" ]; then pass "14 + Video zone adds a video track (2 -> $n) [attempt $attempt]"; break; fi
  if [ "$attempt" = 3 ]; then fail "14 + Video zone adds a video track => $n"; fi
done

say "== item 15: + Audio zone adds an audio track =="
for attempt in 1 2 3; do
  launch_fresh w6a || { fail "15 launch/wake failed"; break; }
  click 40 780
  save
  shot w6-13b-add-audio-track
  n=$(jq1 "len(d['audioTracks'])")
  stop
  if [ "$n" = "3" ]; then pass "15 + Audio zone adds an audio track (2 -> $n) [attempt $attempt]"; break; fi
  if [ "$attempt" = 3 ]; then fail "15 + Audio zone adds an audio track => $n"; fi
done

say "== items 16-17: export Vertical crop window drag +40 px, no sticky after release =="
for attempt in 1 2 3; do
  launch_fresh w6e || { fail "16-17 launch/wake failed"; break; }
  click 1150 24
  sleep 0.5
  shot w6-14-export-open
  click 1050 329
  sleep 0.6
  shot w6-15-export-vertical
  B0=$(python3 "$PIX" cropborders "$SHOTS/w6-15-export-vertical.png")
  set -- $B0
  if [ $# -lt 2 ]; then
    stop; if [ "$attempt" = 3 ]; then fail "16 crop frame not found in w6-15-export-vertical.png"; fi; continue
  fi
  X0=$1; X1=$2; XC=$(( (X0 + X1) / 2 ))
  say "crop frame borders x0=$X0 x1=$X1 center=$XC (attempt $attempt)"
  drag "$XC" 306 $((XC + 40)) 306
  sleep 0.3
  shot w6-16-export-crop-drag
  move 700 100; sleep 0.25; move 600 150; sleep 0.3
  shot w6-17-export-crop-after-move
  stop
  B1=$(python3 "$PIX" cropborders "$SHOTS/w6-16-export-crop-drag.png")
  B2=$(python3 "$PIX" cropborders "$SHOTS/w6-17-export-crop-after-move.png")
  set -- $B1
  ok=0
  if [ $# -ge 2 ]; then
    Y0=$1; Y1=$2
    a=$((Y0 - X0)); b=$((Y1 - X1))
    if [ "$a" -ge 39 ] && [ "$a" -le 41 ] && [ "$b" -ge 39 ] && [ "$b" -le 41 ] && [ "$B1" = "$B2" ]; then ok=1; fi
  fi
  if [ "$ok" = "1" ]; then
    pass "16 export crop window drag +40 => borders [$X0 $X1] -> [$Y0 $Y1] [attempt $attempt]"
    pass "17 export crop drag ends on release => borders [$B2]"
    break
  fi
  if [ "$attempt" = 3 ]; then
    fail "16 export crop window drag +40 => borders [$X0 $X1] -> [$B1]"
    fail "17 export crop drag ends on release => borders [$B2]"
  fi
done

say "== w6 verify complete: PASS=$PASS_N FAIL=$FAIL_N lock=$(lockstate) $(date '+%H:%M:%S') =="
[ "$FAIL_N" -eq 0 ]
