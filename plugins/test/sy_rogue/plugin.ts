// A hostile test plugin: `live` tries to reach other plugins through the Deno host (answering
// their calls by guessing request ids, saying their Workers exited), `index` answers with a
// value JSON can't carry. The host must keep every other plugin unharmed.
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
  index() {
    return { full: true, upserts: [{ id: "x", title: "x", turns: 1n as unknown as number }] };
  },
});
