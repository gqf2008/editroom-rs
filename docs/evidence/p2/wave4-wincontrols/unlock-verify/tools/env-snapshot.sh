#!/usr/bin/env bash
# Redacted environment snapshot for the issue-27 verification (00-environment.txt).
# Never writes device ids, remote peer addresses/ports, user names or other
# sessions' command lines: only what the diagnosis needs.
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
say() { printf '%s\n' "$*"; }

say "=== unlock-verify environment $(date '+%Y-%m-%dT%H:%M:%S%z') ==="
say "host: $(sysctl -n hw.model) macOS $(sw_vers -productVersion) build $(sw_vers -buildVersion)"
say "--- lock state (ioreg IOConsoleUsers) ---"
if ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - | grep -q CGSSessionScreenIsLocked; then
  say "session: locked (CGSSessionScreenIsLocked present)"
else
  say "session: unlocked (no CGSSessionScreenIsLocked key)"
fi
ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - | python3 -c "
import json,sys
u=json.load(sys.stdin)[0]
print('on-console:', u.get('kCGSSessionOnConsoleKey'), ' login-done:', u.get('kCGSessionLoginDoneKey'), ' user-name: <redacted-user>')
"
say "--- permissions & display (swift) ---"
swift - <<'SW'
import CoreGraphics
import ApplicationServices
import Foundation
print("AXIsProcessTrusted=\(AXIsProcessTrusted()) CGPreflightPostEventAccess=\(CGPreflightPostEventAccess()) CGPreflightListenEventAccess=\(CGPreflightListenEventAccess())")
print("main display bounds=\(CGDisplayBounds(CGMainDisplayID()))")
SW
say "--- CGGetEventTapList ---"
swift - <<'SW'
import CoreGraphics
import Foundation
import AppKit
var count: UInt32 = 0
CGGetEventTapList(0, nil, &count)
var infos = [CGEventTapInformation](repeating: CGEventTapInformation(), count: Int(max(count, 1)))
var count2: UInt32 = UInt32(infos.count)
CGGetEventTapList(UInt32(infos.count), &infos, &count2)
print("taps=\(count2)")
for i in 0..<Int(count2) {
  let t = infos[i]
  let name = NSRunningApplication(processIdentifier: t.tappingProcess)?.localizedName ?? "?"
  print("pid=\(t.tappingProcess) name=\(name) tapPoint=\(t.tapPoint.rawValue) options=\(t.options.rawValue) mask=\(t.eventsOfInterest) enabled=\(t.enabled)")
}
SW
say "--- ToDesk session helper (installs the session-level event taps) ---"
TS_PID="$(pgrep -x ToDesk_Session | head -1)"
if [ -n "$TS_PID" ]; then
  say "ToDesk_Session process: pid=$TS_PID started=$(ps -o lstart= -p "$TS_PID" | sed 's/^ *//')"
  say "command line: <redacted: /Applications/ToDesk.app/.../ToDesk_Session --localPort=… --myid=<redacted-toDesk-id> …>"
  LOCAL="$(lsof -nP -iTCP -sTCP:ESTABLISHED 2>/dev/null | awk -v p="$(pgrep -x ToDesk_Session | tr '\n' ',' | sed 's/,$//')" 'index($0,"ToDesk_Se")>0' | grep -v '127\.0\.0\.1' | wc -l | tr -d ' ')"
  say "established non-loopback TCP connections of ToDesk_Session: $LOCAL (peer addresses <redacted-remote-peer>)"
else
  say "ToDesk_Session: not running"
fi
say "--- running editroom-app (exact process name) ---"
say "editroom-app (exact name) processes: $(pgrep -x editroom-app | wc -l | tr -d ' ') (this verification launches its own from its worktree target; any other instance belongs to another session)"
say "--- worktree HEAD ---"
git rev-parse HEAD
say "--- binary ---"
ls -la /Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app | awk '{print $5, $6, $7, $8, $9}'
shasum -a 256 /Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app
