// Prints the unix pid of the frontmost application (NSWorkspace), for the
// verification script's frontmost check (no System Events dependency).
import AppKit
let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? -1
print(Int(pid))
