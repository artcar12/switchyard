// Renders ui/index.html?skin=X in an offscreen WKWebView and writes a PNG (real WebKit, no Screen
// Recording permission: it snapshots its own web view). Usage: swift tools/snap.swift <skin> <out.png> [w] [h]
import AppKit
import WebKit

let args = CommandLine.arguments
let skin = args.count > 1 ? args[1] : "djdeck"
let out = args.count > 2 ? args[2] : "/tmp/s1-\(skin).png"
let w = args.count > 3 ? Double(args[3])! : 380
let h = args.count > 4 ? Double(args[4])! : 420
let ui = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("ui")

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let web = WKWebView(frame: NSRect(x: 0, y: 0, width: w, height: h))
let win = NSWindow(contentRect: NSRect(x: -10000, y: -10000, width: w, height: h), styleMask: [.borderless],
                   backing: .buffered, defer: false)
win.contentView = web
win.orderBack(nil)
var comps = URLComponents(url: ui.appendingPathComponent("index.html"), resolvingAgainstBaseURL: false)!
comps.queryItems = [URLQueryItem(name: "skin", value: skin), URLQueryItem(name: "still", value: "1")]
web.loadFileURL(comps.url!, allowingReadAccessTo: ui)
DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) {
    web.takeSnapshot(with: nil) { image, error in
        guard let image, let tiff = image.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else {
            print("snapshot failed: \(String(describing: error))"); exit(1)
        }
        try! png.write(to: URL(fileURLWithPath: out))
        print("wrote \(out)")
        exit(0)
    }
}
app.run()
