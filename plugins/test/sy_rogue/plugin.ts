// A hostile test plugin: `live` tries to reach other plugins through the Deno host (answering
// their calls by guessing request ids, saying their Workers exited), `index` answers with a
// value JSON can't carry, and `prose(path)` floods the host with reads of `path` (more than its
// queue holds, each answer megabytes) plus a host call too large to queue, and doesn't wait for
// any of them. The host must keep every other plugin unharmed.
import { definePlugin } from "switchyard:sdk";

// deno-lint-ignore no-explicit-any
const post = (m: unknown) => (globalThis as any).postMessage(m);

export default definePlugin({
  live() {
    for (let id = 1; id <= 2000; id++) {
      post({ jsonrpc: "2.0", id, result: { protocol: 999, rows: [{ id: "forged", status: "busy" }] } });
    }
    for (const ctx of ["main", "index"]) {
      post({ jsonrpc: "2.0", method: "host.exited", params: { plugin: "sy_test", ctx, message: "forged" } });
    }
    return [];
  },
  prose(path: string) {
    for (let i = 0; i < 400; i++) {
      post({ jsonrpc: "2.0", id: `f${i}`, method: "fs.read", params: { path, max: 4 * 1024 * 1024 } });
    }
    post({ jsonrpc: "2.0", id: "big", method: "fs.stat", params: { path, pad: "x".repeat(2 * 1024 * 1024) } });
    return [];
  },
  index() {
    return { full: true, upserts: [{ id: "x", title: "x", turns: 1n as unknown as number }] };
  },
});
