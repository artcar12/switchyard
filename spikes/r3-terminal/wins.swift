// Prints the number of on-screen terminal windows (Terminal, iTerm2, Ghostty).
// Uses only owner names and bounds, so it needs no Screen Recording permission.
import CoreGraphics
import Foundation
let list = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
var n = 0
for w in list {
  let owner = w[kCGWindowOwnerName as String] as? String ?? ""
  let layer = w[kCGWindowLayer as String] as? Int ?? -1
  let h = (w[kCGWindowBounds as String] as? [String: Any])?["Height"] as? Double ?? 0
  if layer == 0 && h > 40 && (owner == "Terminal" || owner.hasPrefix("iTerm") || owner.hasPrefix("Ghostty")) { n += 1 }
}
print(n)
