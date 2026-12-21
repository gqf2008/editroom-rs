#!/usr/bin/env bash
# T-G: caption Size slider drag in the real window: live preview during the
# drag (caption overlay + value box) and one undo step on release.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tG)
launch tG "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0
shot tG-00-before
ensure_front || exit 75
press 1048 344                     # Size slider knob (value 88)
moveheld 1070 344
moveheld 1090 344
moveheld 1100 344
sleep 0.25
shot tG-01-drag-live               # still held: live preview
release 1100 344
sleep 0.3
shot tG-02-released
save
python3 - "$ROOM" <<'PY'
import json, sys
s = json.load(open(sys.argv[1]))['project']['captions']['style']
print('after drag release: size=%r' % (s.get('size'),))
PY
ensure_front || exit 75
key 6 cmd                          # Cmd+Z: one step back to 88
save
python3 - "$ROOM" <<'PY'
import json, sys
s = json.load(open(sys.argv[1]))['project']['captions']['style']
print('after undo: size=%r' % (s.get('size'),))
PY
stop
