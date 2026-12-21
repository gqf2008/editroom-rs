#!/usr/bin/env bash
# Reachability diagnosis for the macOS real-window mouse verification
# (compare wave4-wincontrols/unlock-verify/tools/input-diagnosis.sh):
# session lock state, ToDesk processes, CGGetEventTapList, permissions, and
# the minimal AppKit probe (probe-mouse.swift) receiving a .cghidEventTap click.
set -u
. "$(dirname "$0")/lib.sh"
say "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
say "host: $(sysctl -n hw.model) $(sw_vers -productVersion)"
say "lock state: $(ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - | python3 -c 'import json,sys; u=json.load(sys.stdin); print("locked" if any(x.get("CGSSessionScreenIsLocked") for x in u) else "unlocked")')"
say "--- ToDesk processes (comm only) ---"
ps -axo comm | grep -i todesk | sort -u || true
say "--- CGEvent taps: tapPoint 0=hid 1=session 2=annotated; options 0=defaultTap (can modify/drop), 1=listenOnly ---"
swift - <<'SW'
import CoreGraphics
import Foundation
import AppKit
var count: UInt32 = 0
CGGetEventTapList(0, nil, &count)
var infos = [CGEventTapInformation](repeating: CGEventTapInformation(), count: Int(max(count, 1)))
var count2: UInt32 = UInt32(infos.count)
CGGetEventTapList(UInt32(infos.count), &infos, &count2)
print("taps count=\(count2)")
for i in 0..<Int(count2) {
  let t = infos[i]
  let name = NSRunningApplication(processIdentifier: t.tappingProcess)?.localizedName ?? "?"
  print("pid=\(t.tappingProcess) name=\(name) tapPoint=\(t.tapPoint.rawValue) options=\(t.options.rawValue) mask=\(t.eventsOfInterest) enabled=\(t.enabled)")
}
print("AXIsProcessTrusted=\(AXIsProcessTrusted()) CGPreflightPostEventAccess=\(CGPreflightPostEventAccess()) CGPreflightListenEventAccess=\(CGPreflightListenEventAccess())")
print("CGDisplayBounds main=\(CGDisplayBounds(CGMainDisplayID()))")
print("AppleActionOnDoubleClick=\(UserDefaults.standard.persistentDomain(forName: "NSGlobalDomain")?["AppleActionOnDoubleClick"] ?? "unset (system default = Zoom)")")
SW
say "--- probe window (AppKit NSView): .cghidEventTap click vs .cgAnnotatedSessionEventTap click ---"
swiftc -O "$(dirname "$0")/probe-mouse.swift" -o "$T/bin/probe-mouse" 2>&1 | tail -2
rm -f "$T/diag-probe.log"
"$T/bin/probe-mouse" "$T/diag-probe.log" >/dev/null 2>&1 &
PP=$!
sleep 1.5
"$T/bin/appctl" activate "$PP" >/dev/null
read -r _ PX PY PW PH <<< "$("$WINCTL" info "$PP" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $1,$3,$4,$5,$6; exit}')"
say "probe window: origin=($PX,$PY) size=${PW}x${PH}"
CX=$((PX + PW / 2)); CY=$((PY + 28 + (PH - 28) / 2))
"$WINCTL" click "$CX" "$CY" 1 hid >/dev/null; sleep 0.5
say "after hid click at ($CX,$CY): $(grep -E 'MOUSEDOWN|MOUSEUP' "$T/diag-probe.log" | tr '\n' '|')"
"$WINCTL" click "$CX" "$CY" 1 annotated >/dev/null; sleep 0.5
say "after annotated click log (last 4): $(tail -4 "$T/diag-probe.log" | tr '\n' '|')"
kill "$PP" 2>/dev/null
say "--- click on the real app: Search pill opens the Search panel (tA-01-pill-Search.png) ---"
say "see shots tA-00-initial.png / tA-01-pill-*.png"
