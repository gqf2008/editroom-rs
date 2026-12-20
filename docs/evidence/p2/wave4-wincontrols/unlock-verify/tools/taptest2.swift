import CoreGraphics
import Foundation
import AppKit

let mask: CGEventMask = (1 << CGEventMask(CGEventType.leftMouseDown.rawValue)) | (1 << CGEventMask(CGEventType.leftMouseUp.rawValue)) | (1 << CGEventMask(CGEventType.mouseMoved.rawValue))
let cb: CGEventTapCallBack = { _, type, event, _ in
  let f = { (field: CGEventField) in event.getIntegerValueField(field) }
  print("TAP type=\(type.rawValue) loc=\(event.location) flags=\(event.flags.rawValue) winUnder=\(f(.mouseEventWindowUnderMousePointer)) canHandle=\(f(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent)) targetPid=\(f(.eventTargetUnixProcessID)) sourcePid=\(f(.eventSourceUnixProcessID)) number=\(f(.mouseEventNumber)) click=\(f(.mouseEventClickState))")
  return Unmanaged.passUnretained(event)
}
guard let tap = CGEvent.tapCreate(tap: .cgAnnotatedSessionEventTap, place: .headInsertEventTap, options: .listenOnly, eventsOfInterest: mask, callback: cb, userInfo: nil) else { print("tapCreate failed"); exit(1) }
let src = CFMachPortCreateRunLoopSource(nil, tap, 0)
CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
CGEvent.tapEnable(tap: tap, enable: true)
print("tap installed (annotated listen-only)")
DispatchQueue.global().asyncAfter(deadline: .now() + 0.4) {
  let p = CGPoint(x: 500, y: 506)
  print("--- post cghid ---")
  CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  usleep(80000)
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  usleep(80000)
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
  usleep(300000)
  print("--- post annotated ---")
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cgAnnotatedSessionEventTap)
  usleep(80000)
  CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cgAnnotatedSessionEventTap)
  DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { CFRunLoopStop(CFRunLoopGetMain()) }
}
CFRunLoopRun()
print("done")
