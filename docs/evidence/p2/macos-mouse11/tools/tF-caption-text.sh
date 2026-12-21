#!/usr/bin/env bash
# T-F: caption text field mouse: click to place the caret, drag to select,
# shift-click to extend; the text does not change; a typed char then a click
# elsewhere commits on blur as one undo step.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tF)
launch tF "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0
click 1040 152                    # click the text field → focus (caret at end)
shot tF-01-field-focus
click 925 152                     # unfocused→focused click inside the text (after 3 chars)
shot tF-02-click-caret
ensure_front || exit 75
# press at x=945 (after 5 chars), drag left to 925 (after 3 chars) → selects "ck"? (chars 3..5)
press 945 152
moveheld 935 152
moveheld 925 152
release 925 152
sleep 0.3
shot tF-03-drag-selection
ensure_front || exit 75
clickmod 975 152 shift            # Shift-click at char 9 extends the selection
shot tF-04-shift-click
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after mouse ops: captionFixes=%s' % (p.get('captionFixes') is not None))
PY
# type a char at the end of the text, then click elsewhere to blur+commit
ensure_front || exit 75
click 1150 152                    # click far right inside the field → caret at end
key 7                             # 'x'
shot tF-05-typed
click 700 700                     # click in an empty timeline lane → blur commit
save
cp "$ROOM" "$RUNS/tF-committed.room"
python3 - "$RUNS/tF-committed.room" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
f = p.get('captionFixes')
if isinstance(f, list):
    print('after blur commit: captionFixes pairs:', [(f[i], [(r.get('start'), r.get('text')) for r in f[i+1]]) for i in range(0, len(f), 2)])
else:
    print('after blur commit: captionFixes=%r' % (f,))
PY
shot tF-06-after-commit
ensure_front || exit 75
key 6 cmd                         # Cmd+Z undo the committed edit (one step)
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after undo: captionFixes=%s' % (p.get('captionFixes') is not None))
PY
stop
