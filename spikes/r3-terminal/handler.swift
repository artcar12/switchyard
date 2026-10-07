// Read-only LaunchServices query: which app opens a given file (default and candidates),
// and the default handler per UTI. Usage: swift handler.swift FILE...
import AppKit
import UniformTypeIdentifiers
let ws = NSWorkspace.shared
for f in CommandLine.arguments.dropFirst() {
  let u = URL(fileURLWithPath: f)
  let t = (try? u.resourceValues(forKeys: [.contentTypeKey]))?.contentType
  print("\(u.lastPathComponent): UTI=\(t?.identifier ?? "nil") default=\(ws.urlForApplication(toOpen: u)?.lastPathComponent ?? "nil")")
  print("  candidates=\(ws.urlsForApplications(toOpen: u).map { $0.lastPathComponent }.prefix(4).joined(separator: ", "))")
}
for uti in ["com.apple.terminal.shell-script", "public.unix-executable", "public.shell-script"] {
  if let t = UTType(uti) { print("UTI \(uti) -> \(ws.urlForApplication(toOpen: t)?.lastPathComponent ?? "nil")") }
}
