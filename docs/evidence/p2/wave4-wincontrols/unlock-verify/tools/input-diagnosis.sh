#!/usr/bin/env bash
# Input-delivery diagnosis for the issue-27 real-window verification.
# Runs a minimal AppKit probe window (not the app) and records how synthetic
# mouse/keyboard events posted at each CGEvent tap location are delivered.
# Nothing here changes system settings.
set -u
cd "$(dirname "$0")/.." && EV="$PWD"
T=/Volumes/DataExt/tmp/verify27
W="$T/winctl"
say() { printf '%s\n' "$*"; }
mkdir -p "$T"

say "=== 1) permissions / display ==="
swift - <<'SW'
import CoreGraphics
import ApplicationServices
import Foundation
print("AXIsProcessTrusted=\(AXIsProcessTrusted()) CGPreflightPostEventAccess=\(CGPreflightPostEventAccess()) CGPreflightListenEventAccess=\(CGPreflightListenEventAccess())")
print("CGDisplayBounds main=\(CGDisplayBounds(CGMainDisplayID()))")
SW

say "=== 2) event taps (CGGetEventTapList): tapPoint 0=hid 1=session 2=annotated; options 0=defaultTap (can modify/drop), 1=listenOnly ==="
swift - <<'SW'
import CoreGraphics
import Foundation
import AppKit
var count: UInt32 = 0
CGGetEventTapList(0, nil, &count)
var infos = [CGEventTapInformation](repeating: CGEventTapInformation(), count: Int(max(count, 1)))
var count2: UInt32 = UInt32(infos.count)
CGGetEventTapList(UInt32(infos.count), &infos, &count2)
for i in 0..<Int(count2) {
  let t = infos[i]
  let name = NSRunningApplication(processIdentifier: t.tappingProcess)?.localizedName ?? "?"
  print("pid=\(t.tappingProcess) name=\(name) tapPoint=\(t.tapPoint.rawValue) options=\(t.options.rawValue) mask=\(t.eventsOfInterest) enabled=\(t.enabled)")
}
SW
say "ToDesk remote session helper: $(ps -o pid=,lstart=,command= -p $(pgrep -x ToDesk_Session | head -1) 2>/dev/null | cut -c1-140)"
say "ToDesk_Session established TCP: $(lsof -nP -iTCP -sTCP:ESTABLISHED 2>/dev/null | grep ToDesk_Se | grep -v 127.0.0.1 | wc -l | tr -d ' ') remote connections"

say "=== 3) minimal AppKit probe window: which CGEvent posts reach an NSView? ==="
swiftc -O tools/probe-mouse.swift -o "$T/probe-mouse" 2>&1 | tail -2
rm -f "$T/probe-mouse.log"
"$T/probe-mouse" "$T/probe-mouse.log" >/dev/null 2>&1 &
PP=$!
sleep 1.5
swift - "$PP" <<'SW'
import AppKit
import Foundation
let pid = Int32(CommandLine.arguments[1])!
if let a = NSRunningApplication(processIdentifier: pid) { _ = a.activate(options: [.activateAllWindows]) }
usleep(400_000)
let f = NSWorkspace.shared.frontmostApplication
print("probe pid=\(pid) front=\(f?.localizedName ?? "nil") active=\(f?.isActive ?? false)")
SW
# window 400x300 at (300,324) top-left; content centre is global (500, 506)
for tap in hid session annotated; do
  say "--- post mouseMoved + leftMouseDown + leftMouseUp at (500,506) tap=$tap ---"
  swift - "$tap" <<'SW'
import CoreGraphics
import Foundation
let tap: CGEventTapLocation = CommandLine.arguments[1] == "hid" ? .cghidEventTap : (CommandLine.arguments[1] == "session" ? .cgSessionEventTap : .cgAnnotatedSessionEventTap)
let p = CGPoint(x: 500, y: 506)
CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?.post(tap: tap)
usleep(120_000)
let d = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)!
d.setIntegerValueField(.mouseEventClickState, value: 1)
d.post(tap: tap)
usleep(120_000)
let u = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)!
u.setIntegerValueField(.mouseEventClickState, value: 1)
u.post(tap: tap)
SW
  sleep 0.5
  say "probe log lines (last 4): $(tail -4 "$T/probe-mouse.log" | tr '\n' '|')"
done
say "--- keyboard via CGEvent.postToPid (keycode 53) ---"
"$W" key "$PP" 53 >/dev/null
sleep 0.4
say "probe log lines with KEYDOWN: $(grep KEYDOWN "$T/probe-mouse.log" | tail -2 | tr '\n' '|')"
say "--- System Events click at {500,506} on the probe window (AX hit-test based) ---"
osascript -e 'tell application "System Events" to click at {500, 506}' 2>&1
sleep 0.4
say "probe log after System Events click (expect no MOUSEDOWN): $(grep -c MOUSEDOWN "$T/probe-mouse.log") mouseDown lines"
kill $PP 2>/dev/null

say "=== 4) where are the HID-posted events dropped? ==="
say "(a listen-only tap at the SESSION tap point sees the HID-posted events; a tap at the ANNOTATED tap point does not)"
swiftc -O tools/taptest.swift -o "$T/taptest" 2>&1 | tail -2
say "--- listen-only tap at kCGEventTapLocation.cgSessionEventTap (tapPoint 1), posting at cghid ---"
"$T/taptest" 2>&1 | grep -E "taps count|tap pid=92434|TAP saw|posting" | head -12
swiftc -O tools/taptest2.swift -o "$T/taptest2" 2>&1 | tail -2
say "--- listen-only tap at kCGEventTapLocation.cgAnnotatedSessionEventTap (tapPoint 2), posting at cghid then annotated ---"
"$T/taptest2" 2>&1 | head -12

say "=== 5) virtual HID device (IOHIDUserDevice) ==="
swiftc -O tools/hidtest.swift -o "$T/hidtest" 2>&1 | tail -2
"$T/hidtest" 2>&1 | head -3

