// External quit request for the issue-26 real-window verification.
//
// `NSRunningApplication(processIdentifier:).terminate()` posts the
// kAEQuitApplication AppleEvent to the app, the same path Dock Quit /
// logout / shutdown use; AppKit handles it in -[NSApplication terminate:],
// which asks the delegate -applicationShouldTerminate:.
import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 2, let pid = Int32(args[1]) else {
    FileHandle.standardError.write("usage: terminate <pid>\n".data(using: .utf8)!)
    exit(2)
}
guard let app = NSRunningApplication(processIdentifier: pid) else {
    print("no running application with pid \(pid)")
    exit(1)
}
let accepted = app.terminate()
print("NSRunningApplication.terminate() pid=\(pid) name=\(app.localizedName ?? "-") accepted=\(accepted)")
