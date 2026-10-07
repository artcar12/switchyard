// Prints the window server's view of every on-screen window owned by the given pids: layer (level),
// bounds, alpha, on-screen flag. Uses only fields that need no Screen Recording permission
// (no window titles). Usage: wininfo <pid> [pid...]
import CoreGraphics
import Foundation

let pids = Set(CommandLine.arguments.dropFirst().compactMap { Int32($0) })
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
for w in list {
    guard let pid = w[kCGWindowOwnerPID as String] as? Int32, pids.contains(pid) else { continue }
    let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
    print("pid=\(pid) owner=\(w[kCGWindowOwnerName as String] ?? "?") id=\(w[kCGWindowNumber as String] ?? "?")",
          "layer=\(w[kCGWindowLayer as String] ?? "?") onscreen=\(w[kCGWindowIsOnscreen as String] ?? false)",
          "alpha=\(w[kCGWindowAlpha as String] ?? "?") bounds=\(b["X"] ?? "?"),\(b["Y"] ?? "?") \(b["Width"] ?? "?")x\(b["Height"] ?? "?")")
}
print("reference: kCGNormalWindowLevel=\(CGWindowLevelForKey(.normalWindow)) kCGFloatingWindowLevel=\(CGWindowLevelForKey(.floatingWindow))")
