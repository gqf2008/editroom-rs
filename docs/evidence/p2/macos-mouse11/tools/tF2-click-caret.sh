#!/usr/bin/env bash
# T-F2: clicking inside the focused caption text field places the caret at
# the click position (offset 3 after "qui"): typing a char inserts there;
# Esc rolls the draft back.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tF2)
launch tF2 "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0
click 1040 152                    # focus the text field (caret at end)
ensure_front || exit 75
click 925 152                     # click after "qui": caret offset 3
key 6                             # type 'z' at the caret
shot tF2-01-typed-after-click
key 53                            # Esc: roll the draft back
shot tF2-02-after-escape
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after Esc: captionFixes=%r' % (p.get('captionFixes'),))
PY
stop
