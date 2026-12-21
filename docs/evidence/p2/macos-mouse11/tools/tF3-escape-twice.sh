#!/usr/bin/env bash
# T-F3: Escape after typing in the caption text field. With the system's
# Chinese IME input source active the first Escape cancels the IME
# composition (GPUI routes non-printing keys to the input context first);
# a second Escape reaches the workspace and rolls the draft back.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tF3)
launch tF3 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527
click 1040 152
ensure_front || exit 75
click 925 152
key 6
shot tF3-01-typed
key 53
shot tF3-02-escape1
key 53
sleep 0.3
shot tF3-03-escape2
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after 2x Esc: captionFixes=%r' % (p.get('captionFixes'),))
PY
stop
