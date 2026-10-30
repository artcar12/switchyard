// A plugin inside shape B's host. Receives its spec, then JSON-RPC requests by postMessage; its
// host-service calls go out the same way (the host's main thread forwards them to stdout).
import { makePlugin } from "./plugin.ts";

let plugin: ReturnType<typeof makePlugin> | null = null;
const waiting = new Map<string, (v: any) => void>();
let n = 0;
let tag = "";

self.onmessage = async (e: MessageEvent) => {
  const msg = e.data;
  if (msg.init) {
    tag = `w${msg.index}-`;
    plugin = makePlugin(msg.init, (method, params) => {
      const id = `${tag}${++n}`;
      self.postMessage({ jsonrpc: "2.0", id, method, params });
      return new Promise((resolve) => waiting.set(id, resolve));
    });
    return;
  }
  if (!msg.method) {
    waiting.get(msg.id)?.(msg.result);
    waiting.delete(msg.id);
    return;
  }
  try {
    self.postMessage({ jsonrpc: "2.0", id: msg.id, result: await plugin!.handle(msg.method, msg.params) });
  } catch (err) {
    self.postMessage({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: String(err) } });
  }
};
