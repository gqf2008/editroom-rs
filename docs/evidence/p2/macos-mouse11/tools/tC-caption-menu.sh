#!/usr/bin/env bash
# T-C: caption-block right-click menu in the real window: opens (rendered
# context_menu card), Delete Caption works through the menu click (no
# click-through to the lanes), Undo restores, Edit Caption focuses the text
# field with the selection kept.
set -u
. "$(dirname "$0")/lib.sh"
ROOM=$(fresh_room tC)
launch tC "$ROOM" || exit 1
trap 'kill "$APP_PID" 2>/dev/null' EXIT
ensure_front || exit 75
click 320 527                      # select caption block 0 ("quick brown")
shot tC-00-selected
ensure_front || exit 75
rclick 320 527                     # right-click the caption block
shot tC-01-menu
click 380 578                      # menu item "Delete Caption"
shot tC-02-after-delete
save
cp "$ROOM" "$RUNS/tC-deleted.room"
python3 - "$RUNS/tC-deleted.room" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
f = p.get('captionFixes')
# captionFixes is Swift's UUID-keyed dictionary: [uuidString, [fixes...], ...]
if f is None:
    print('after delete: captionFixes=None')
elif isinstance(f, list):
    print('after delete: captionFixes pairs:', [(f[i], [(r.get('start'), r.get('text')) for r in f[i+1]]) for i in range(0, len(f), 2)])
else:
    print('after delete: captionFixes map:', {k: [(r.get('start'), r.get('text')) for r in v] for k, v in f.items()})
PY
ensure_front || exit 75
key 6 cmd                          # Cmd+Z undo the deletion
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after undo: captionFixes=%s' % (p.get('captionFixes') is not None))
PY
shot tC-03-after-undo
ensure_front || exit 75
rclick 320 527                     # menu again → Edit Caption
shot tC-04-menu-again
click 380 549                      # menu item "Edit Caption"
shot tC-05-edit-focus
key 53                             # Escape leaves the text field
shot tC-06-after-escape
save
python3 - "$ROOM" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))['project']
print('after edit-focus: captionFixes=%s' % (p.get('captionFixes') is not None))
PY
stop
