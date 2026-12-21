#!/usr/bin/env bash
# T-D: caption Font picker popover: opens on the Font button, picking a row
# commits the family and the row click does not reach the Size slider under it.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tD)
launch tD "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0
shot tD-00-panel
ensure_front || exit 75
click 1085 279                     # Font picker button
shot tD-01-font-open
click 1050 400                     # row "Al Bayan" (3rd row in the list)
shot tD-02-after-pick
save
python3 - "$ROOM" <<'PY'
import json, sys
s = json.load(open(sys.argv[1]))['project']['captions']['style']
print('after font pick: fontName=%r size=%r' % (s.get('fontName'), s.get('size')))
PY
stop
