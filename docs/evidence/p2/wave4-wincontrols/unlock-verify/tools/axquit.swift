// Presses the app menu's Quit item of <pid> through the Accessibility API
// directly (no System Events, works while the app is not active).
// usage: axquit <pid> [menu-title]
import ApplicationServices
import Foundation

let pid = Int32(CommandLine.arguments[1]) ?? 0
let target = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "Quit"
let appEl = AXUIElementCreateApplication(pid)
var value: CFTypeRef?
guard AXUIElementCopyAttributeValue(appEl, kAXMenuBarAttribute as CFString, &value) == .success, let bar = value else {
    print("axquit: no AXMenuBar (rc!=success)"); exit(1)
}
let menuBar = bar as! AXUIElement
var children: CFTypeRef?
guard AXUIElementCopyAttributeValue(menuBar, kAXChildrenAttribute as CFString, &children) == .success, let items = children as? [AXUIElement] else {
    print("axquit: no menubar children"); exit(1)
}
func attr(_ el: AXUIElement, _ name: String) -> String {
    var v: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, name as CFString, &v) == .success else { return "" }
    return (v as? String) ?? ""
}
for item in items {
    var sub: CFTypeRef?
    guard AXUIElementCopyAttributeValue(item, kAXChildrenAttribute as CFString, &sub) == .success, let subs = sub as? [AXUIElement] else { continue }
    for menu in subs {
        var entries: CFTypeRef?
        guard AXUIElementCopyAttributeValue(menu, kAXChildrenAttribute as CFString, &entries) == .success, let list = entries as? [AXUIElement] else { continue }
        for entry in list {
            let title = attr(entry, kAXTitleAttribute)
            if title.hasPrefix(target) {
                let rc = AXUIElementPerformAction(entry, kAXPressAction as CFString)
                print("axquit: pressed \(title) rc=\(rc.rawValue)")
                exit(rc == .success ? 0 : 1)
            }
        }
    }
}
print("axquit: menu item '\(target)' not found"); exit(1)
