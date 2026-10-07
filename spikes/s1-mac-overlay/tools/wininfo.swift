// The window server's view of windows, using only fields that need no Screen Recording permission
// (no window titles are read).
//   wininfo <pid> [pid...]   every window of those pids: layer, bounds, alpha, on-screen flag
//   wininfo --check <pid>    one line about the panel of <pid> on the current Space:
//       panelOnscreen  the pid has a visible window (alpha > 0, >= 100 pt wide) in the on-screen list
//       panelLayer / frontNormalLayer / frontApp  the panel's layer vs the frontmost other app window
//       occluders      other windows in front of the panel (z-order) that overlap it, app levels only
//                      (layer < 20: Dock, menu bar and other system chrome excluded)
//       underlaps      other app windows behind the panel that overlap it (proof it stays on top)
//       fullscreenFront  the frontmost other app window covers a whole display (a full-screen Space)
import CoreGraphics
import Foundation

func bounds(_ w: [String: Any]) -> CGRect {
    guard let d = w[kCGWindowBounds as String] as? NSDictionary, let r = CGRect(dictionaryRepresentation: d) else { return .null }
    return r
}
func int(_ w: [String: Any], _ k: CFString) -> Int { (w[k as String] as? NSNumber)?.intValue ?? -1 }
func dbl(_ w: [String: Any], _ k: CFString) -> Double { (w[k as String] as? NSNumber)?.doubleValue ?? 0 }
func owner(_ w: [String: Any]) -> String { w[kCGWindowOwnerName as String] as? String ?? "?" }

let args = Array(CommandLine.arguments.dropFirst())
if args.first == "--check", args.count == 2, let pid = Int(args[1]) {
    // Front-to-back order, current Space only.
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    guard let pi = list.firstIndex(where: { int($0, kCGWindowOwnerPID) == pid && dbl($0, kCGWindowAlpha) > 0 && bounds($0).width >= 100 }) else {
        print("panelOnscreen=0")
        exit(0)
    }
    let panel = list[pi], pb = bounds(panel)
    let normal = list.first { int($0, kCGWindowOwnerPID) != pid && int($0, kCGWindowLayer) == 0 && dbl($0, kCGWindowAlpha) > 0 && bounds($0).width > 50 }
    let overlapping = { (w: [String: Any]) in
        int(w, kCGWindowOwnerPID) != pid && int(w, kCGWindowLayer) < 20 && dbl(w, kCGWindowAlpha) > 0 && bounds(w).intersects(pb)
    }
    let occluders = list[..<pi].filter(overlapping)
    let underlaps = list[(pi + 1)...].filter(overlapping)
    let fmt = { (ws: [[String: Any]]) in
        "\(ws.count)" + (ws.isEmpty ? "" : " [" + ws.map { "\(owner($0))@\(int($0, kCGWindowLayer))" }.joined(separator: ",") + "]")
    }
    var ids = [CGDirectDisplayID](repeating: 0, count: 16); var n: UInt32 = 0
    CGGetActiveDisplayList(16, &ids, &n)
    let displays = ids.prefix(Int(n)).map { CGDisplayBounds($0) }
    let fullscreen = normal.map { w in displays.contains { $0.equalTo(bounds(w)) } } ?? false
    print("panelOnscreen=1 panelWin=\(int(panel, kCGWindowNumber)) panelLayer=\(int(panel, kCGWindowLayer))",
          "panelBounds=\(Int(pb.minX)),\(Int(pb.minY)),\(Int(pb.width))x\(Int(pb.height))",
          "frontNormalLayer=\(normal.map { int($0, kCGWindowLayer) } ?? -1) frontApp=\"\(normal.map(owner) ?? "none")\"",
          "occluders=\(fmt(occluders)) underlaps=\(fmt(underlaps))",
          "fullscreenFront=\(fullscreen)")
    exit(0)
}

let pids = Set(args.compactMap { Int32($0) })
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
for w in list {
    guard let pid = w[kCGWindowOwnerPID as String] as? Int32, pids.contains(pid) else { continue }
    let b = bounds(w)
    print("pid=\(pid) owner=\(owner(w)) id=\(int(w, kCGWindowNumber)) layer=\(int(w, kCGWindowLayer))",
          "onscreen=\(int(w, kCGWindowIsOnscreen)) alpha=\(dbl(w, kCGWindowAlpha))",
          "bounds=\(Int(b.minX)),\(Int(b.minY)) \(Int(b.width))x\(Int(b.height))")
}
print("reference: kCGNormalWindowLevel=\(CGWindowLevelForKey(.normalWindow)) kCGFloatingWindowLevel=\(CGWindowLevelForKey(.floatingWindow))")
