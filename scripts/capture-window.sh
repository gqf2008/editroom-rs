#!/usr/bin/env bash
# Real screenshot of the editroom-app window with `screencapture`.
#
# Needs an unlocked session and the Screen Recording permission for the app
# that runs this script; behind the lock screen `screencapture -l` fails with
# "could not create image from window". `scripts/smoke.sh` is the fallback
# that works either way.
#
# The window is the aligned demo shell (`--demo`; the default is the real
# editor).
#
#   scripts/capture-window.sh docs/evidence/editroom-app-screencapture.png

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
out="${1:-docs/evidence/editroom-app-screencapture.png}"
. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"

cargo build -p editroom-app -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "CAPTURE FAIL: build exit $status"
  exit "$status"
fi
bin="$CARGO_TARGET_DIR/debug/editroom-app"

"$bin" --demo &
app=$!
trap 'kill "$app" 2>/dev/null' EXIT

# The window number of the frontmost window owned by editroom-app.
window_id() {
  swift - <<'SWIFT' 2>/dev/null
import CoreGraphics
import Foundation
if let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] {
  for window in list where (window["kCGWindowOwnerName"] as? String) == "editroom-app" {
    if let number = window["kCGWindowNumber"] as? Int, (window["kCGWindowLayer"] as? Int) == 0 {
      print(number)
      break
    }
  }
}
SWIFT
}

id=""
for _ in 1 2 3 4 5 6 7 8 9 10; do
  sleep 0.5
  id="$(window_id)"
  [ -n "$id" ] && break
done
if [ -z "$id" ]; then
  echo "CAPTURE FAIL: no on-screen window owned by editroom-app"
  exit 1
fi
sleep 1
mkdir -p "$(dirname "$out")"
if ! screencapture -x -o -l "$id" "$out"; then
  echo "CAPTURE FAIL: screencapture could not capture window $id (session locked, or no Screen Recording permission)"
  exit 1
fi
if [ "$(stat -f %z "$out")" -lt 5000 ]; then
  echo "CAPTURE FAIL: $out is too small to hold a rendered window"
  exit 1
fi
echo "CAPTURE OK: window $id -> $out"
