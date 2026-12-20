#!/usr/bin/env bash
# T2: editroom-app window fully occluded by another opaque window (cover app),
# editroom-app not active → Quit menu / ⌘Q still follows the same flow.
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
. ./tools/lib.sh
MEDIA=/Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
COVER=/Volumes/DataExt/tmp/verify27/cover
AXQUIT=/Volumes/DataExt/tmp/verify27/axquit
COVER_PID=""
say() { printf '%s\n' "$*"; }
front() { osascript -e 'tell application "System Events" to get name of first application process whose frontmost is true' 2>/dev/null; }

zorder() { # print on-screen layer-0 windows of interest, front to back
  swift - <<'SW'
import CoreGraphics
import Foundation
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
for (i, w) in list.enumerated() {
  let owner = w["kCGWindowOwnerName"] as? String ?? ""
  guard owner == "editroom-app" || owner == "cover" else { continue }
  let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]
  print("  z=\(i) owner=\(owner) id=\(w["kCGWindowNumber"] ?? "") layer=\(w["kCGWindowLayer"] ?? "") bounds=\(b["X"] ?? "") ,\(b["Y"] ?? "") \(b["Width"] ?? "")x\(b["Height"] ?? "")")
}
SW
}

start_cover() {
  "$COVER" > "$RUNS/cover.log" 2>&1 &
  COVER_PID=$!
  for _ in $(seq 1 20); do grep -q COVER_READY "$RUNS/cover.log" 2>/dev/null && break; sleep 0.1; done
  sleep 0.6
  say "cover: $(cat "$RUNS/cover.log") | $(zorder | tr '\n' ';')"
}
stop_cover() {
  [ -n "$COVER_PID" ] && kill "$COVER_PID" 2>/dev/null && wait "$COVER_PID" 2>/dev/null
  COVER_PID=""
}

run_clean() { # run_clean <tag> <method>
  local tag="$1" method="$2"
  say "================ $tag (clean, fully occluded → $method) ================"
  launch "$tag" --new --size 1200x800
  sleep 2.0
  local w; w="$(window_line "$APP_PID" 40)"; say "BEFORE window: $w"
  say "AXPress minimize not used; window stays on screen"
  start_cover
  say "frontmost=$(front) (expect cover)"
  if [ "$method" = cmdq ]; then
    "$WINCTL" key "$APP_PID" 12 cmd
  else
    say "AX Press Quit: $("$AXQUIT" "$APP_PID" "Quit editroom-rs")"
  fi
  say "RESULT: $(wait_exit "$SUB_PID" 8)"
  stop_cover
  kill "$APP_PID" 2>/dev/null
}

run_dirty() { # run_dirty <tag> <method> <png>
  local tag="$1" method="$2" png="$3"
  say "================ $tag (dirty, fully occluded → $method) ================"
  launch "$tag" --new --import "$MEDIA" --append --size 1200x800
  sleep 3.0
  local w; w="$(window_line "$APP_PID" 40)"; say "BEFORE window: $w"
  local wid; wid="$(echo "$w" | awk '{print $1}')"
  start_cover
  say "frontmost=$(front) (expect cover)"
  if [ "$method" = cmdq ]; then
    "$WINCTL" key "$APP_PID" 12 cmd
  else
    say "AX Press Quit: $("$AXQUIT" "$APP_PID" "Quit editroom-rs")"
  fi
  sleep 2.0
  say "after quit request (occluded): process alive=$(alive "$APP_PID" && echo yes || echo no) exit_file=$([ -f "$RUNS/$tag.exit" ] && cat "$RUNS/$tag.exit" || echo none)"
  say "--- remove cover, bring editroom-app to front ---"
  stop_cover
  "$WINCTL" activate "$APP_PID"
  sleep 1.5
  say "AFTER UNCOVER: $("$WINCTL" info "$APP_PID" | awk -v id="$wid" '$1 == id')"
  screencapture -x -o -l "$wid" "$EV/$png"; say "screencapture $png rc=$?"
  say "process still alive (expect yes): $(alive "$APP_PID" && echo yes || echo no)"
  kill "$APP_PID" 2>/dev/null
}

run_clean t2a-clean-menu menu
run_clean t2b-clean-cmdq cmdq
run_dirty t2c-dirty-menu menu T2c-dirty-occluded-menu-panel.png
run_dirty t2d-dirty-cmdq cmdq T2d-dirty-occluded-cmdq-panel.png
