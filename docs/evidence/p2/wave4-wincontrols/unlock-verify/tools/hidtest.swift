import Foundation
import IOKit
import IOKit.hid
import CoreGraphics
import Darwin

// boot-mouse report descriptor: 3 buttons, 8-bit relative X/Y, 8-bit wheel
let desc: [UInt8] = [
  0x05, 0x01,        // Usage Page (Generic Desktop)
  0x09, 0x02,        // Usage (Mouse)
  0xA1, 0x01,        // Collection (Application)
  0x09, 0x01,        //   Usage (Pointer)
  0xA1, 0x00,        //   Collection (Physical)
  0x05, 0x09,        //     Usage Page (Button)
  0x19, 0x01,        //     Usage Minimum (Button 1)
  0x29, 0x03,        //     Usage Maximum (Button 3)
  0x15, 0x00,        //     Logical Minimum (0)
  0x25, 0x01,        //     Logical Maximum (1)
  0x95, 0x03,        //     Report Count (3)
  0x75, 0x01,        //     Report Size (1)
  0x81, 0x02,        //     Input (Data,Var,Abs)
  0x95, 0x01,        //     Report Count (1)
  0x75, 0x05,        //     Report Size (5)
  0x81, 0x01,        //     Input (Const)
  0x05, 0x01,        //     Usage Page (Generic Desktop)
  0x09, 0x30,        //     Usage (X)
  0x09, 0x31,        //     Usage (Y)
  0x09, 0x38,        //     Usage (Wheel)
  0x15, 0x81,        //     Logical Minimum (-127)
  0x25, 0x7F,        //     Logical Maximum (127)
  0x75, 0x08,        //     Report Size (8)
  0x95, 0x03,        //     Report Count (3)
  0x81, 0x06,        //     Input (Data,Var,Rel)
  0xC0, 0xC0
]
let props: [String: Any] = [
  kIOHIDReportDescriptorKey as String: Data(desc),
  kIOHIDVendorIDKey as String: 0x1234,
  kIOHIDProductIDKey as String: 0x5678,
  kIOHIDPrimaryUsagePageKey as String: 0x01,
  kIOHIDPrimaryUsageKey as String: 0x02,
  kIOHIDTransportKey as String: "Virtual",
  kIOHIDProductKey as String: "verify27 virtual mouse",
  kIOHIDSerialNumberKey as String: "verify27",
  kIOHIDVersionNumberKey as String: 1,
  kIOHIDManufacturerKey as String: "verify27",
]
let devMaybe = IOHIDUserDeviceCreateWithProperties(kCFAllocatorDefault, props as CFDictionary, 0)
guard let dev = devMaybe else {
  print("IOHIDUserDeviceCreate failed (nil)")
  exit(1)
}
print("created virtual mouse \(dev)")
// move right 10 px, 20 reports
for _ in 0..<20 {
  var rep: [UInt8] = [0, 10, 0, 0]
  let r = IOHIDUserDeviceHandleReportWithTimeStamp(dev, mach_absolute_time(), &rep, rep.count)
  if r != kIOReturnSuccess { print("handleReport rc=\(r)"); break }
  usleep(20_000)
}
print("sent; cursor=\(CGEvent(source: nil)?.location ?? .zero)")
sleep(1)
