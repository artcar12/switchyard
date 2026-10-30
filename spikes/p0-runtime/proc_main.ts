// Shape A: one Deno process per plugin. JSON-RPC 2.0, one message per line on stdin/stdout, both
// ways: the host's requests (live, index) come in, and the plugin's host-service calls go out.
// Usage: deno run --allow-read=<plugin dir> proc_main.ts <kind> <root> <name>
import { makePlugin } from "./plugin.ts";

const [kind, root, name] = Deno.args;
const enc = new TextEncoder();
const waiting = new Map<string, (v: any) => void>();
let n = 0;

function send(msg: unknown) {
  Deno.stdout.writeSync(enc.encode(JSON.stringify(msg) + "\n"));
}

const plugin = makePlugin({ kind: kind as "claude" | "procs", root, name }, (method, params) => {
  const id = `h${++n}`;
  send({ jsonrpc: "2.0", id, method, params });
  return new Promise((resolve) => waiting.set(id, resolve));
});

async function serve(req: any) {
  try {
    send({ jsonrpc: "2.0", id: req.id, result: await plugin.handle(req.method, req.params) });
  } catch (e) {
    send({ jsonrpc: "2.0", id: req.id, error: { code: -32000, message: String(e) } });
  }
}

let rest = "";
for await (const chunk of Deno.stdin.readable.pipeThrough(new TextDecoderStream())) {
  rest += chunk;
  let i;
  while ((i = rest.indexOf("\n")) >= 0) {
    const line = rest.slice(0, i);
    rest = rest.slice(i + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method) {
      serve(msg);
    } else {
      waiting.get(msg.id)?.(msg.result);
      waiting.delete(msg.id);
    }
  }
}
