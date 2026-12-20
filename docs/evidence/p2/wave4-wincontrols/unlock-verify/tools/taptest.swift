import CoreGraphics
import Foundation
import AppKit

var count: UInt32 = 0
CGGetEventTapList(0, nil, &count)
var infos = [CGEventTapInformation](repeating: CGEventTapInformation(), count: Int(max(count, 1)))
var count2: UInt32 = UInt32(infos.count)
CGGetEventTapList(UInt32(infos.count), &infos, &count2)
count = count2
print("taps count=\(count)")
for i in 0..<Int(count) {
  let t = infos[i]
  print("tap pid=\(t.tappingProcess) (\(NSRunningApplication(processIdentifier: t.tappingProcess)?.localizedName ?? "?")) tapPoint=\(t.tapPoint) options=\(t.options) eventsOfInterest=\(t.eventsOfInterest) enabled=\(t.enabled)")
}

let mask: CGEventMask = (1 << CGEventMask(CGEventType.leftMouseDown.rawValue)) | (1 << CGEventMask(CGEventType.leftMouseUp.rawValue)) | (1 << CGEventMask(CGEventType.mouseMoved.rawValue))
let cb: CGEventTapCallBack = { _, type, event, _ in
  let loc = event.location
  print("TAP saw type=\(type.rawValue) loc=\(loc) flags=\(event.flags.rawValue) sourceState=\(event.getIntegerValueField(.eventSourceStateID))")
  return Unmanaged.passUnretained(event)
}
guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly, eventsOfInterest: mask, callback: cb, userInfo: nil) else {
  print("tapCreate failed")
  exit(1)
}
let src = CFMachPortCreateRunLoopSource(nil, tap, 0)
CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
CGEvent.tapEnable(tap: tap, enable: true)
print("tap installed")

// post a click after a short delay on a background queue
DispatchQueue.global().asyncAfter(deadline: .now() + 0.5) {
  let p = CGPoint(x: 500, y: 506)
  print("posting at \(p)")
  CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  usleep(100_000)
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  usleep(100_000)
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { CFRunLoopStop(CFRunLoopGetMain()) }
}
CFRunLoopRun()
print("done")
