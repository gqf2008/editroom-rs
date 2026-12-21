#!/bin/bash
set -euo pipefail
export PATH="/usr/local/bin:/usr/bin:/bin"
W=/Volumes/DataExt/tmp/editroom-linux/vm/verify
BIN=/Volumes/DataExt/tmp/editroom-linux/vm/target/debug/editroom-app
cd "$W"
ffmpeg -y -hide_banner -loglevel error -f lavfi -i "testsrc2=size=320x180:rate=30" -t 4 -c:v libx264 -pix_fmt yuv420p -g 30 clip1.mp4
ffmpeg -y -hide_banner -loglevel error -f lavfi -i "smptebars=size=320x180:rate=30" -t 2 -c:v libx264 -pix_fmt yuv420p -g 30 clip2.mp4
ffmpeg -y -hide_banner -loglevel error -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 3 -ac 2 -c:a pcm_s16le tone.wav
cat > init.txt <<'SCRIPT'
setting-set app.language en
save /Volumes/DataExt/tmp/editroom-linux/vm/verify/base.room
SCRIPT
rm -f "$W/settings.json" "$W/base.room"
EDITROOM_SETTINGS_PATH="$W/settings.json" xvfb-run -a -s "-screen 0 1600x1000x24" \
  "$BIN" --size 1480x940 --import "$W/clip1.mp4" --import "$W/clip2.mp4" --import "$W/tone.wav" --append \
  --script "$W/init.txt" > "$W/init.log" 2>&1
echo "init rc=$?"
ls -la "$W/base.room"
# Verify fixture: clip1 (V1) gains a 1.0 s fade-in and the project a marker at 1.0 s
# ("Cue") so the fade handle and marker drag are testable. verify.sh copies
# pristine.room to verify.room on every session restart.
python3 - <<'PY'
import json
w='/Volumes/DataExt/tmp/editroom-linux/vm/verify'
d=json.load(open(w+'/base.room'))
p=d['project']
p['clips'][0]['fadeIn']=1.0
p['markers']=[{'id':'11111111-2222-3333-4444-555555555555','name':'Cue','time':1.0,'tint':'yellow'}]
json.dump(d,open(w+'/pristine.room','w'),indent=2)
print('pristine written')
PY
