import AppKit
import Foundation
let app = NSApplication.shared
app.setActivationPolicy(.regular)
class D: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    var log: URL!
    let lock = NSLock()
    func append(_ s: String) {
        lock.lock(); defer { lock.unlock() }
        if let h = try? FileHandle(forWritingTo: log) { h.seekToEndOfFile(); h.write((s + "\n").data(using: .utf8)!); h.closeFile() }
    }
    func applicationDidFinishLaunching(_ n: Notification) {
        log = URL(fileURLWithPath: CommandLine.arguments[1])
        FileManager.default.createFile(atPath: log.path, contents: nil)
        window = NSWindow(contentRect: NSRect(x: 300, y: 300, width: 400, height: 300), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.title = "ProbeWin5"
        let v = V(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        v.d = self
        window.contentView = v
        window.acceptsMouseMovedEvents = true
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(v)
        app.activate(ignoringOtherApps: true)
        DispatchQueue.main.async {
            NSEvent.addLocalMonitorForEvents(matching: .any) { ev in
                self.append("MON type=\(ev.type.rawValue) loc=\(ev.locationInWindow) button=\(ev.buttonNumber) winNum=\(ev.windowNumber)")
                return ev
            }
        }
        Thread.detachNewThread {
            for _ in 0..<80 {
                Thread.sleep(forTimeInterval: 0.5)
                DispatchQueue.main.async { self.append("tick active=\(app.isActive) key=\(self.window.isKeyWindow) front=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "nil")") }
            }
        }
    }
}
class V: NSView {
    weak var d: D?
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for e: NSEvent?) -> Bool { true }
    override func mouseDown(with e: NSEvent) { d?.append("MOUSEDOWN win=\(e.locationInWindow)") }
    override func mouseUp(with e: NSEvent) { d?.append("MOUSEUP win=\(e.locationInWindow)") }
    override func rightMouseDown(with e: NSEvent) { d?.append("RIGHTDOWN") }
    override func otherMouseDown(with e: NSEvent) { d?.append("OTHERDOWN") }
    override func scrollWheel(with e: NSEvent) { d?.append("SCROLL") }
    override func mouseMoved(with e: NSEvent) { d?.append("MOVE win=\(e.locationInWindow)") }
    override func keyDown(with e: NSEvent) { d?.append("KEYDOWN code=\(e.keyCode)") }
}
let d = D(); app.delegate = d; app.run()
