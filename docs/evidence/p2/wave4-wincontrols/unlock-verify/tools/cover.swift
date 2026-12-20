// Opaque full-screen window used by T2 (occluded-window Quit) to cover the
// editroom-app window completely and take the active status, without changing
// any system setting. Exits when killed (SIGTERM).
import AppKit
import Foundation
let app = NSApplication.shared
app.setActivationPolicy(.regular)
class D: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    func applicationDidFinishLaunching(_ n: Notification) {
        let screen = NSScreen.main!
        window = NSWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.level = .normal
        window.backgroundColor = NSColor(calibratedRed: 0.06, green: 0.05, blue: 0.11, alpha: 1.0)
        window.isOpaque = true
        window.hasShadow = false
        window.title = "verify27-cover"
        window.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        print("COVER_READY pid=\(getpid()) frame=\(screen.frame)")
        fflush(stdout)
    }
}
let d = D(); app.delegate = d; app.run()
