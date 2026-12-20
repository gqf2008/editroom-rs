// Little WindowServer driver for the real-window window-controls evidence:
// lists the app's layer-0 windows (id / onscreen / bounds), posts synthetic
// mouse clicks, drags, double-clicks and key events with CGEvent, and prints
// the AX-trusted / CGEvent-post permission state. Used only by the
// docs/evidence/p2/wave4-wincontrols verification; it never changes system
// settings.
//
//   swift winctl.swift info <pid>
//   swift winctl.swift click <x> <y> [count]
//   swift winctl.swift drag <x1> <y1> <x2> <y2>
//   swift winctl.swift key <keycode> [cmd] [shift]
//   swift winctl.swift type <text>
import CoreGraphics
import Foundation
import ApplicationServices

func windows(for pid: Int32) -> [[String: Any]] {
    let list = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return list.filter { ($0["kCGWindowOwnerPID"] as? Int32) == pid && ($0["kCGWindowLayer"] as? Int) == 0 }
}

func info(_ pid: Int32) {
    let ws = windows(for: pid)
    for w in ws {
        let id = w["kCGWindowNumber"] as? Int ?? 0
        let onscreen = (w["kCGWindowIsOnscreen"] as? Bool ?? false) ? 1 : 0
        let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]
        let x = (b["X"] as? Double) ?? 0, y = (b["Y"] as? Double) ?? 0
        let width = (b["Width"] as? Double) ?? 0, height = (b["Height"] as? Double) ?? 0
        let owner = w["kCGWindowOwnerName"] as? String ?? ""
        print("\(id) \(onscreen) \(Int(x)) \(Int(y)) \(Int(width)) \(Int(height)) \(owner)")
    }
    print("postEvent=\(CGPreflightPostEventAccess()) axTrusted=\(AXIsProcessTrusted())")
}

func post(_ e: CGEvent?) {
    e?.post(tap: .cghidEventTap)
}

func click(_ x: Double, _ y: Double, _ count: Int) {
    let p = CGPoint(x: x, y: y)
    let move = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)
    post(move)
    usleep(120_000)
    for i in 1...max(1, count) {
        let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)
        down?.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(down)
        usleep(60_000)
        let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)
        up?.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(up)
        usleep(60_000)
    }
}

func drag(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double) {
    let a = CGPoint(x: x1, y: y1)
    post(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: a, mouseButton: .left))
    usleep(150_000)
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: a, mouseButton: .left))
    usleep(150_000)
    let steps = 12
    for i in 1...steps {
        let t = Double(i) / Double(steps)
        let p = CGPoint(x: x1 + (x2 - x1) * t, y: y1 + (y2 - y1) * t)
        post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: p, mouseButton: .left))
        usleep(30_000)
    }
    let b = CGPoint(x: x2, y: y2)
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: b, mouseButton: .left))
}

func key(_ code: Int, _ flags: CGEventFlags) {
    let down = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: true)
    down?.flags = flags
    post(down)
    usleep(50_000)
    let up = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: false)
    up?.flags = flags
    post(up)
}

func type(_ text: String) {
    for ch in text {
        var units = Array(String(ch).utf16)
        let down = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: true)
        down?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        post(down)
        usleep(25_000)
        let up = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: false)
        up?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        post(up)
        usleep(25_000)
    }
}

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("usage: winctl.swift info <pid> | click x y [n] | drag x1 y1 x2 y2 | key <code> [cmd] [shift] | type <text>\n".data(using: .utf8)!)
    exit(2)
}
switch args[1] {
case "info": info(Int32(args[2]) ?? 0)
case "click": click(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? (Int(args[4]) ?? 1) : 1)
case "drag": drag(Double(args[2]) ?? 0, Double(args[3]) ?? 0, Double(args[4]) ?? 0, Double(args[5]) ?? 0)
case "key":
    var flags: CGEventFlags = []
    for f in args.dropFirst(3) {
        if f == "cmd" { flags.insert(.maskCommand) }
        if f == "shift" { flags.insert(.maskShift) }
    }
    key(Int(args[2]) ?? 0, flags)
case "type": type(args[2])
default: exit(2)
}
