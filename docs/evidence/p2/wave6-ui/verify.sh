#!/bin/bash
# Issue 38 — real X11 input verification of Wave 6/7 UI controls under Xvfb.
# Run inside the editroom-linux colima container (xdotool, x11-utils, imagemagick,
# python3-pil, ffmpeg installed). Work dir defaults to the external-disk verify dir.
set -uo pipefail
export DISPLAY=:99 HOME=/home/builder
W=${VERIFY_DIR:-/Volumes/DataExt/tmp/editroom-linux/vm/verify}
BIN=${APP_BIN:-/Volumes/DataExt/tmp/editroom-linux/vm/target/debug/editroom-app}
S=$W/final-shots
mkdir -p "$S"
log="$W/verify.log"
: > "$log"
say() { echo "$@" | tee -a "$log"; }
q() { python3 - "$@" <<'PY'
import json,sys
d=json.load(open('/Volumes/DataExt/tmp/editroom-linux/vm/verify/verify.room'))['project']
expr=sys.argv[1]
try: print(eval(expr, {'d':d}))
except Exception as e: print('ERR', e)
PY
}
check() { # check <label> <expr>  (expr must evaluate truthy)
  local label="$1" expr="$2" out
  out=$(q "$expr")
  if [ "$out" = "True" ]; then say "PASS $label"; else say "FAIL $label => $out"; fi
}
start_app() {
  pkill -f 'editroom-app --open' 2>/dev/null; sleep 0.5
  cd "$W"; rm -f verify.room; cp pristine.room verify.room
  EDITROOM_SETTINGS_PATH="$W/settings.json" nohup "$BIN" --open "$W/verify.room" --size 1480x940 > "$W/app.log" 2>&1 &
  sleep 3.5
}
stop_app() { pkill -f 'editroom-app --open' 2>/dev/null; sleep 0.4; }
click() { xdotool mousemove "$1" "$2"; sleep 0.15; xdotool click 1; sleep 0.4; }
drag() { xdotool mousemove "$1" "$2"; sleep 0.15; xdotool mousedown 1; sleep 0.15; for i in 1 2 3 4 5 6 7 8; do xdotool mousemove $(( $1 + ($3-$1)*i/8 )) $(( $2 + ($4-$2)*i/8 )); sleep 0.05; done; xdotool mouseup 1; sleep 0.4; }
save() { xdotool key ctrl+s; sleep 0.9; }
shot() { import -window root "$S/$1.png" 2>/dev/null; }

if ! pgrep -f 'Xvfb :99' >/dev/null; then
  nohup Xvfb :99 -screen 0 1600x1000x24 -nolisten tcp > "$W/xvfb.log" 2>&1 &
  sleep 1
fi

say "== session 1: track header keys, gain pill, clip grade (slider + wheel), fade handle, gain line, marker panel + drag, splitters =="
rm -f "$S"/*.png
start_app
shot 00-initial
click 114 852; click 136 907; click 197 788; click 220 733   # A1 M, A2 S, V1 eye, V2 lock
save
check "track header M (A1 muted)" "d['audioTracks'][0]['muted'] is True"
check "track header S (A2 solo)" "d['audioTracks'][1]['solo'] is True"
check "track header eye (V1 hidden)" "d['videoTracks'][0]['hidden'] is True"
check "track header lock (V2 locked)" "d['videoTracks'][1]['locked'] is True"
shot 01-track-keys
drag 194 852 214 852   # gain pill A1 +20 px
save
check "gain pill drag +20px -> track gainDB 3.0" "abs(d['audioTracks'][0]['gainDB'] - 3.0) < 1e-6"
shot 02-gain-pill
click 700 790          # select V1 clip0
sleep 0.3
drag 1387 407 1420 407 # Exposure slider
drag 1284 293 1296 270 # Shadows colour wheel
save
check "inspector Exposure slider commits (0.2..2.0)" "0.2 < d['clips'][0]['grade']['exposure'] < 2.0"
check "inspector Shadows wheel commits" "abs(d['clips'][0]['grade']['shadows']['y']) > 0.2"
shot 03-inspector-grade
drag 453 772 483 772   # fade handle V1 clip0 (fadeIn 1.0) +30 px
save
check "fade handle drag +30px -> snapFrame fadeIn 1.1333" "abs(d['clips'][0]['fadeIn'] - 1.1333333333333333) < 1e-6"
shot 04-fade-drag
drag 400 844 400 859   # gain line A1 tone +15 px down
save
check "gain line drag +15px -> gainDB -26.9" "abs(d['clips'][2]['gainDB'] + 26.9) < 0.2"
shot 05-gain-line
click 453 668          # marker flag click -> panel + seek
shot 06-marker-panel
drag 470 668 667 668   # drag marker by its name label to 2.0s
save
check "marker drag -> time 2.0" "abs(d['markers'][0]['time'] - 2.0) < 1e-6"
shot 07-marker-drag
shot 08-before-vsplit
drag 314 300 354 300   # vertical splitter +40
shot 09-after-vsplit
shot 10-before-hsplit
drag 800 610 800 580   # horizontal splitter -30
sleep 0.3
shot 11-after-hsplit
xdotool mousemove 700 300; sleep 0.2; xdotool mousemove 800 450; sleep 0.3
shot 12-after-hsplit-move
save
python3 - "$S" <<'PY' | tee -a "$log"
import sys
from PIL import Image
from collections import Counter
S=sys.argv[1]+'/'
def load(n): return Image.open(S+n).convert('RGB')
def vboundary(im):
    prev=None
    for x in range(240,480):
        c=im.getpixel((x,300))
        if prev and sum(abs(c[i]-prev[i]) for i in range(3))>12: return x
        prev=c
    return None
def clip_top(im):
    for y in range(680,960):
        sat=sum(1 for x in range(260,900,7) if (lambda c: max(c)-min(c)>60)(im.getpixel((x,y))))
        if sat>30: return y
    return None
b0=load('08-before-vsplit.png'); b1=load('09-after-vsplit.png')
h0=load('10-before-hsplit.png'); h1=load('11-after-hsplit.png'); h2=load('12-after-hsplit-move.png')
vb0,vb1=vboundary(b0),vboundary(b1)
t0,t1,t2=clip_top(h0),clip_top(h1),clip_top(h2)
print(('PASS' if vb0==314 and vb1==354 else 'FAIL'), 'vertical splitter drag +40 => boundary', vb0, '->', vb1)
print(('PASS' if t0==766 and t1==736 else 'FAIL'), 'horizontal splitter drag -30 => clip top', t0, '->', t1)
print(('PASS' if t1==t2 else 'FAIL'), 'no sticky splitter after release => clip top stays', t2)
PY
stop_app

say "== session 2: + Video / + Audio zones =="
start_app
click 100 694; save
check "+ Video zone adds a video track (2 -> 3)" "len(d['videoTracks']) == 3"
shot 13-add-video-track
stop_app
start_app
click 100 949; save
check "+ Audio zone adds an audio track (2 -> 3)" "len(d['audioTracks']) == 3"
shot 13b-add-audio-track
stop_app

say "== session 3: export panel crop window drag (issue 7 regression guard) =="
start_app
click 1490 55          # Export pill
sleep 0.4
shot 14-export-open
click 1250 427         # Resolution next -> Vertical 9:16
sleep 0.4
shot 15-export-vertical
CROP=$(python3 - "$S/15-export-vertical.png" <<'PY'
import sys
from PIL import Image
from collections import Counter
im=Image.open(sys.argv[1]).convert('RGB')
pts=[(x,y) for y in range(290,580) for x in range(320,720) if all(c>200 for c in im.getpixel((x,y)))]
cx=Counter(p[0] for p in pts)
xs=sorted(x for x,c in cx.items() if c>100)
print(xs[0], (xs[0]+xs[-1])//2, 405)
PY
)
read -r X0 XC YC <<< "$CROP"
say "crop window border x0=$X0 center=$XC y=$YC"
drag "$XC" "$YC" $((XC+40)) "$YC"
sleep 0.3
shot 16-export-crop-drag
xdotool mousemove 800 450; sleep 0.3
shot 17-export-crop-after-move
python3 - "$S" <<'PY' | tee -a "$log"
import sys
from PIL import Image
from collections import Counter
S=sys.argv[1]+'/'
def lines(n):
    im=Image.open(S+n).convert('RGB')
    pts=[(x,y) for y in range(290,580) for x in range(320,720) if all(c>200 for c in im.getpixel((x,y)))]
    cx=Counter(p[0] for p in pts)
    return sorted(x for x,c in cx.items() if c>100)
a=lines('15-export-vertical.png'); b=lines('16-export-crop-drag.png'); c=lines('17-export-crop-after-move.png')
print(('PASS' if len(a)>=2 and len(b)>=2 and b[0]-a[0]==40 else 'FAIL'), 'export crop window drag +40 => border', a, '->', b)
print(('PASS' if b==c else 'FAIL'), 'export crop drag ends on release => border', c)
PY
stop_app
say "== verify complete =="
