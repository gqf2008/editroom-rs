// Hide / unhide / activate an app process by pid (for keeping our verification
// window off the screen while the other session's on-screen spikes run).
import AppKit
import Foundation
let args = CommandLine.arguments
guard args.count >= 3, let pid = Int32(args[2]), let app = NSRunningApplication(processIdentifier: pid) else {
    print("usage: appctl activate|hide|unhide|info <pid>"); exit(2)
}
switch args[1] {
case "activate":
    let ok = app.activate(options: [.activateAllWindows])
    usleep(250_000)
    print("activate ok=\(ok) active=\(app.isActive) hidden=\(app.isHidden)")
case "hide":
    let ok = app.hide()
    usleep(100_000)
    print("hide ok=\(ok) hidden=\(app.isHidden)")
case "unhide":
    app.unhide()
    let ok = app.activate(options: [.activateAllWindows])
    usleep(250_000)
    print("unhide ok=\(ok) hidden=\(app.isHidden) active=\(app.isActive)")
case "info":
    print("hidden=\(app.isHidden) active=\(app.isActive)")
default:
    exit(2)
}
