// WindowServer / AX driver for the issue-27 real-window verification.
// Subcommands:
//   info <pid>                       layer-0 windows of <pid> + permission state
//   activate <pid>                   NSRunningApplication.activate
//   fresh <pid>                      (no-op marker)
//   key <pid> <keycode> [cmd] [shift]  CGEvent keyboard postToPid (works with GPUI)
//   click <x> <y> [count] [hid|session|annotated]  synthetic click at global top-left points
//   drag <x1> <y1> <x2> <y2> [hid|session|annotated]
//   box <pid> <x> <y> <w> <h>        (unused)
import CoreGraphics
import Foundation
import AppKit
import ApplicationServices

func windows(for pid: Int32) -> [[String: Any]] {
    let list = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return list.filter { ($0["kCGWindowOwnerPID"] as? Int32) == pid && ($0["kCGWindowLayer"] as? Int) == 0 }
}

func info(_ pid: Int32) {
    for w in windows(for: pid) {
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

func tapFor(_ s: String) -> CGEventTapLocation {
    switch s {
    case "hid": return .cghidEventTap
    case "session": return .cgSessionEventTap
    default: return .cgAnnotatedSessionEventTap
    }
}

func post(_ e: CGEvent, _ tap: CGEventTapLocation) {
    e.post(tap: tap)
}

// Mouse events created with a nil source inherit the combined session's
// modifier flags (e.g. Shift left set by a previous shift-click event), so
// plain clicks/moves/drags clear the flags explicitly.
func postClear(_ e: CGEvent, _ tap: CGEventTapLocation) {
    e.flags = []
    e.post(tap: tap)
}

func click(_ x: Double, _ y: Double, _ count: Int, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(120_000)
    for i in 1...max(1, count) {
        let d = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)!
        d.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(d, tap)
        usleep(60_000)
        let u = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)!
        u.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(u, tap)
        usleep(60_000)
    }
    print("posted click at (\(x),\(y)) count=\(count) tap=\(tap.rawValue)")
}

func drag(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ tap: CGEventTapLocation) {
    let a = CGPoint(x: x1, y: y1)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: a, mouseButton: .left)!, tap)
    usleep(150_000)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: a, mouseButton: .left)!, tap)
    usleep(150_000)
    let steps = 12
    for i in 1...steps {
        let t = Double(i) / Double(steps)
        let p = CGPoint(x: x1 + (x2 - x1) * t, y: y1 + (y2 - y1) * t)
        postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: p, mouseButton: .left)!, tap)
        usleep(30_000)
    }
    let b = CGPoint(x: x2, y: y2)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: b, mouseButton: .left)!, tap)
    print("posted drag (\(x1),\(y1)) -> (\(x2),\(y2)) tap=\(tap.rawValue)")
}

func key(_ pid: Int32, _ code: Int, _ flags: CGEventFlags, hid: Bool) {
    let d = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: true)!
    d.flags = flags
    let u = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: false)!
    u.flags = flags
    if hid {
        d.post(tap: .cghidEventTap)
        usleep(50_000)
        u.post(tap: .cghidEventTap)
    } else {
        d.postToPid(pid)
        usleep(50_000)
        u.postToPid(pid)
    }
    print("posted key code=\(code) flags=\(flags.rawValue) hid=\(hid)")
}

func typeText(_ pid: Int32, _ text: String) {
    for ch in text {
        var units = Array(String(ch).utf16)
        let d = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: true)!
        d.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        d.postToPid(pid)
        usleep(25_000)
        let u = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: false)!
        u.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        u.postToPid(pid)
        usleep(25_000)
    }
    print("typed \(text.count) chars to pid \(pid)")
}

// US layout keycodes for typing real keys (postToPid): GPUI takes the keychar
// from the keycode/layout, so a unicode string on keycode 0 arrives as 'a'.
let usKeys: [Character: (Int, Bool)] = [
    "a": (0, false), "s": (1, false), "d": (2, false), "f": (3, false), "h": (4, false), "g": (5, false),
    "z": (6, false), "x": (7, false), "c": (8, false), "v": (9, false), "b": (11, false), "q": (12, false),
    "w": (13, false), "e": (14, false), "r": (15, false), "y": (16, false), "t": (17, false), "o": (31, false),
    "u": (32, false), "i": (34, false), "p": (35, false), "l": (37, false), "j": (38, false), "k": (40, false),
    "n": (45, false), "m": (46, false), "1": (18, false), "2": (19, false), "3": (20, false), "4": (21, false),
    "5": (23, false), "6": (22, false), "7": (26, false), "8": (28, false), "9": (25, false), "0": (29, false),
    "-": (27, false), "=": (24, false), "[": (33, false), "]": (30, false), ";": (41, false), "'": (39, false),
    ",": (43, false), ".": (47, false), "/": (44, false), "\\": (42, false), "`": (50, false), " ": (49, false),
    "_": (27, true), "+": (24, true), ":": (41, true), "\"": (39, true), "<": (43, true), ">": (47, true), "?": (44, true), "|": (42, true),
]
func keyCodeFor(_ ch: Character) -> (Int, Bool)? {
    if let k = usKeys[ch] { return k }
    if ch.isUppercase, let k = usKeys[Character(ch.lowercased())] { return (k.0, true) }
    return nil
}
func typeKeys(_ pid: Int32, _ text: String) {
    for ch in text {
        guard let (code, shift) = keyCodeFor(ch) else { print("typekeys: no keycode for \(ch)"); continue }
        var flags: CGEventFlags = []
        if shift { flags.insert(.maskShift) }
        let d = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: true)!
        d.flags = flags
        d.postToPid(pid)
        usleep(20_000)
        let u = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: false)!
        u.flags = flags
        u.postToPid(pid)
        usleep(20_000)
    }
    print("typed \(text.count) keyed chars to pid \(pid): \(text)")
}


// fastDrag: a short, quick drag (about 0.2 s total) so a focus steal by
// another app mid-drag (this machine's Feishu/tty7 take focus back) is much
// less likely to drop the final move events. Same events as `drag`.
func fastDrag(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ tap: CGEventTapLocation) {
    let a = CGPoint(x: x1, y: y1)
    let b = CGPoint(x: x2, y: y2)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: a, mouseButton: .left)!, tap)
    usleep(50_000)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: a, mouseButton: .left)!, tap)
    usleep(60_000)
    let steps = 4
    for i in 1...steps {
        let t = Double(i) / Double(steps)
        let p = CGPoint(x: x1 + (x2 - x1) * t, y: y1 + (y2 - y1) * t)
        postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: p, mouseButton: .left)!, tap)
        usleep(15_000)
    }
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: b, mouseButton: .left)!, tap)
    usleep(20_000)
    print("posted fastdrag (\(x1),\(y1)) -> (\(x2),\(y2)) tap=\(tap.rawValue)")
}

func move(_ x: Double, _ y: Double, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, tap)
    print("posted move to (\(x),\(y)) tap=\(tap.rawValue)")
}

func rclick(_ x: Double, _ y: Double, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .right)!, tap)
    usleep(120_000)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(80_000)
    let d = CGEvent(mouseEventSource: nil, mouseType: .rightMouseDown, mouseCursorPosition: p, mouseButton: .right)!
    d.setIntegerValueField(.mouseEventClickState, value: 1)
    post(d, tap)
    usleep(60_000)
    let u = CGEvent(mouseEventSource: nil, mouseType: .rightMouseUp, mouseCursorPosition: p, mouseButton: .right)!
    u.setIntegerValueField(.mouseEventClickState, value: 1)
    post(u, tap)
    usleep(60_000)
    print("posted right click at (\(x),\(y)) tap=\(tap.rawValue)")
}

// press <x> <y> : mouse move + left down (keep held; pair with move/drag then release)
func press(_ x: Double, _ y: Double, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(120_000)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(60_000)
    print("posted press at (\(x),\(y)) tap=\(tap.rawValue)")
}

// moveheld <x> <y> : leftMouseDragged to the point
func moveheld(_ x: Double, _ y: Double, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(40_000)
    print("posted drag to (\(x),\(y)) tap=\(tap.rawValue)")
}

// release <x> <y> : leftMouseUp at the point
func release(_ x: Double, _ y: Double, _ tap: CGEventTapLocation) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(40_000)
    print("posted release at (\(x),\(y)) tap=\(tap.rawValue)")
}


func scrollAt(_ x: Double, _ y: Double, _ dy: Int32, _ dx: Int32) {
    let p = CGPoint(x: x, y: y)
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, .cghidEventTap)
    usleep(80_000)
    for _ in 0..<1 {
        if let e = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0) {
            e.flags = []
            e.post(tap: .cghidEventTap)
        }
    }
    usleep(60_000)
    print("posted scroll at (\(x),\(y)) dy=\(dy) dx=\(dx)")
}

func clickMod(_ x: Double, _ y: Double, _ count: Int, _ shift: Bool) {
    let p = CGPoint(x: x, y: y)
    let tap: CGEventTapLocation = .cghidEventTap
    postClear(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!, tap)
    usleep(120_000)
    let flags: CGEventFlags = shift ? .maskShift : []
    for i in 1...max(1, count) {
        let d = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)!
        d.flags = flags
        d.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(d, tap)
        usleep(60_000)
        let u = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)!
        u.flags = flags
        u.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        post(u, tap)
        usleep(60_000)
    }
    print("posted clickmod at (\(x),\(y)) shift=\(shift)")
}

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("usage: winctl info <pid> | activate <pid> | key <pid> <code> [cmd] [shift] [hid] | click x y [count] [tap] | drag x1 y1 x2 y2 [tap]\n".data(using: .utf8)!)
    exit(2)
}
switch args[1] {
case "info": info(Int32(args[2]) ?? 0)
case "activate":
    if let a = NSRunningApplication(processIdentifier: Int32(args[2]) ?? 0) {
        let ok = a.activate(options: [.activateAllWindows])
        usleep(300_000)
        print("activate rc=\(ok) active=\(a.isActive) front=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "nil")")
    } else { print("no such app"); exit(1) }
case "key":
    var flags: CGEventFlags = []
    var hid = false
    for f in args.dropFirst(4) {
        if f == "cmd" { flags.insert(.maskCommand) }
        if f == "shift" { flags.insert(.maskShift) }
        if f == "hid" { hid = true }
    }
    key(Int32(args[2]) ?? 0, Int(args[3]) ?? 0, flags, hid: hid)
case "type":
    typeText(Int32(args[2]) ?? 0, args[3])
case "typekeys":
    typeKeys(Int32(args[2]) ?? 0, args[3])
case "move":
    move(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? tapFor(args[4]) : .cghidEventTap)
case "rclick":
    rclick(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? tapFor(args[4]) : .cghidEventTap)
case "press":
    press(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? tapFor(args[4]) : .cghidEventTap)
case "moveheld":
    moveheld(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? tapFor(args[4]) : .cghidEventTap)
case "release":
    release(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? tapFor(args[4]) : .cghidEventTap)
case "scroll":
    scrollAt(Double(args[2]) ?? 0, Double(args[3]) ?? 0, Int32(args[4]) ?? 0, args.count > 5 ? (Int32(args[5]) ?? 0) : 0)
case "clickmod":
    clickMod(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? (Int(args[4]) ?? 1) : 1, args.count > 5 && args[5] == "shift")
case "click":
    click(Double(args[2]) ?? 0, Double(args[3]) ?? 0, args.count > 4 ? (Int(args[4]) ?? 1) : 1, args.count > 5 ? tapFor(args[5]) : .cghidEventTap)
case "drag":
    drag(Double(args[2]) ?? 0, Double(args[3]) ?? 0, Double(args[4]) ?? 0, Double(args[5]) ?? 0, args.count > 6 ? tapFor(args[6]) : .cghidEventTap)
case "fastdrag":
    fastDrag(Double(args[2]) ?? 0, Double(args[3]) ?? 0, Double(args[4]) ?? 0, Double(args[5]) ?? 0, args.count > 6 ? tapFor(args[6]) : .cghidEventTap)
default: exit(2)
}
