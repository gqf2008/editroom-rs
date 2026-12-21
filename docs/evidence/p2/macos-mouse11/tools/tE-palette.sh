#!/usr/bin/env bash
# T-E: caption colour palette popover: scroll the inspector to the colour
# rows, open the Text colour swatch (12-colour 6x2 grid), pick swatch 4
# (#FF9500); the click does not reach the Highlight/Outline rows under it.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tE)
launch tE "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0
shot tE-00-panel-top
ensure_front || exit 75
scroll 1040 250 -320               # scroll the inspector down
shot tE-01-scrolled
SCROLL_SHOT="$SHOTS/tE-01-scrolled.png"
ensure_front || exit 75
click 990 190                      # Text colour swatch well
shot tE-02-palette-open
click 1104 222                     # swatch 4 (row 1, col 4) = #FF9500
shot tE-03-after-pick
save
python3 - "$ROOM" <<'PY'
import json, sys
s = json.load(open(sys.argv[1]))['project']['captions']['style']
def rgb(c): return [round(c['r'], 4), round(c['g'], 4), round(c['b'], 4)]
print('after palette pick: textColor=%s highlightColor=%s outlineColor=%s size=%r' % (
    rgb(s['textColor']), rgb(s['highlightColor']), rgb(s['outlineColor']), s.get('size')))
PY
stop
