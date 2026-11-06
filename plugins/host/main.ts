// The Deno plugin host (plugin design §5, P0 shape B): one process, each plugin context in its own
// Worker with no permissions at all. It only routes: the Rust host talks JSON-RPC 2.0 over
// newline-delimited stdio, and each message to or from a plugin carries two routing members,
// `plugin` (its id) and `ctx` ("main" for live, prose, resume and the optional calls; "index" for
// index, so a long scan never blocks live; "serve" for calls made in place of a Rust provider
// and the shadow's prose sample).
//
// Rust to this host: `host.load` {plugin, ctx, entry} starts a Worker whose bootstrap imports the
// plugin's entry and the SDK runtime; `host.unload` {plugin, ctx} terminates it (a hung plugin
// included). Anything else with `plugin` and `ctx` goes to that Worker. A message whose result
// holds `$bytes` (a binary frame) is followed on stdin by exactly that many raw bytes, which are
// transferred to the Worker as `bytes`.
//
// This host to Rust: what the Workers send, with `plugin` and `ctx` added; `host.exited`
// {plugin, ctx, message} when a Worker dies. stdout carries the protocol only.
//
// Run by the Rust host as:
//   deno run --no-remote --no-npm --no-config --no-lock --no-prompt --unstable-worker-options \
//     --allow-read=<sdk dir>,<plugin dirs> --import-map=<map> main.ts

const enc = new TextEncoder();
const dec = new TextDecoder();

function writeAll(bytes: Uint8Array) {
  let off = 0;
  while (off < bytes.length) off += Deno.stdout.writeSync(bytes.subarray(off));
}

function send(msg: Record<string, unknown>) {
  writeAll(enc.encode(JSON.stringify(msg) + "\n"));
}

/** Under the Rust host's line limit (64 MiB), so one plugin's oversized answer fails that call
 * instead of ending the process for every plugin. */
const MESSAGE_MAX = 48 * 1024 * 1024;

const workers = new Map<string, Worker>();
const key = (plugin: string, ctx: string) => `${plugin}/${ctx}`;

function load(plugin: string, ctx: string, entry: string) {
  unload(plugin, ctx);
  const src = `import plugin from ${JSON.stringify(entry)};\n` +
    `import { serve } from "switchyard:sdk-runtime";\nserve(plugin);\n`;
  const w = new Worker(`data:application/typescript,${encodeURIComponent(src)}`, {
    type: "module",
    name: key(plugin, ctx),
    // @ts-ignore: `deno` Worker options are typed only under --unstable-worker-options.
    deno: { permissions: "none" },
  });
  w.onmessage = (e: MessageEvent) => {
    const m = e.data as Msg;
    // A Worker may not speak for the host (`host.exited` naming another plugin) or send
    // protocol notifications of its own.
    if (typeof m !== "object" || m === null) return;
    if (typeof m.method === "string" && (m.method.startsWith("host.") || m.method.startsWith("$/"))) return;
    let line: Uint8Array;
    try {
      line = enc.encode(JSON.stringify({ ...m, plugin, ctx }) + "\n");
    } catch (err) {
      // BigInt, a cycle, or too big to encode: this plugin's fault, not every plugin's.
      fail(m, `its message could not be sent: ${String(err).slice(0, 200)}`);
      return;
    }
    if (line.length > MESSAGE_MAX) {
      fail(m, `its message is over ${MESSAGE_MAX} bytes`);
      return;
    }
    writeAll(line);
  };
  const fail = (m: Msg, message: string) => {
    if (typeof m.id === "number" && m.method === undefined) {
      send({ jsonrpc: "2.0", id: m.id, plugin, ctx, error: { code: -32002, message } });
    } else died(message);
  };
  const died = (message: string) => {
    if (workers.get(key(plugin, ctx)) !== w) return;
    workers.delete(key(plugin, ctx));
    w.terminate();
    send({ jsonrpc: "2.0", method: "host.exited", params: { plugin, ctx, message } });
  };
  w.onerror = (e: ErrorEvent) => {
    e.preventDefault();
    died(String(e.message).slice(0, 500));
  };
  w.onmessageerror = () => died("a message could not be read");
  workers.set(key(plugin, ctx), w);
}

function unload(plugin: string, ctx: string) {
  const w = workers.get(key(plugin, ctx));
  if (w) {
    workers.delete(key(plugin, ctx));
    w.terminate();
  }
}

type Msg = Record<string, unknown> & {
  id?: unknown;
  method?: string;
  params?: Record<string, unknown>;
  result?: Record<string, unknown>;
  plugin?: string;
  ctx?: string;
};

function route(msg: Msg, bytes: Uint8Array | null) {
  if (msg.method === "host.load" || msg.method === "host.unload") {
    const p = msg.params ?? {};
    try {
      if (msg.method === "host.load") load(String(p.plugin), String(p.ctx), String(p.entry));
      else unload(String(p.plugin), String(p.ctx));
      if (msg.id !== undefined) send({ jsonrpc: "2.0", id: msg.id, result: {} });
    } catch (err) {
      if (msg.id !== undefined) {
        send({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: String(err) } });
      }
    }
    return;
  }
  if (msg.method === "host.ping") {
    send({ jsonrpc: "2.0", id: msg.id, result: { workers: workers.size } });
    return;
  }
  const { plugin, ctx, ...rest } = msg;
  const w = workers.get(key(String(plugin), String(ctx)));
  if (!w) {
    if (msg.method !== undefined && msg.id !== undefined) {
      send({
        jsonrpc: "2.0",
        id: msg.id,
        plugin,
        ctx,
        error: { code: -32001, message: "plugin not loaded" },
      });
    }
    return;
  }
  if (bytes) {
    w.postMessage({ ...rest, bytes }, [bytes.buffer as ArrayBuffer]);
  } else {
    w.postMessage(rest);
  }
}

// stdin: lines, and after a `$bytes` line, that many raw bytes. The buffer grows by doubling,
// so a large frame arriving in many chunks is copied a few times, not once per chunk.
let buf = new Uint8Array(64 * 1024);
let start = 0;
let end = 0;
let pending: { msg: Msg; need: number } | null = null;

function append(chunk: Uint8Array) {
  if (end + chunk.length > buf.length) {
    const live = end - start;
    let cap = buf.length;
    while (cap < live + chunk.length) cap *= 2;
    const next = cap === buf.length ? buf : new Uint8Array(cap);
    next.set(buf.subarray(start, end), 0);
    buf = next;
    start = 0;
    end = live;
  }
  buf.set(chunk, end);
  end += chunk.length;
}

/** The buffer's size at rest: one grown for a large frame goes back to this once drained, so
 * the process doesn't keep the largest frame it ever read (SY-44.12). */
const BUF_REST = 64 * 1024;

function drain() {
  for (;;) {
    if (start === end && buf.length > BUF_REST) {
      buf = new Uint8Array(BUF_REST);
      start = end = 0;
    }
    if (pending) {
      if (end - start < pending.need) return;
      const bytes = buf.slice(start, start + pending.need);
      start += pending.need;
      const { msg } = pending;
      pending = null;
      route(msg, bytes);
      continue;
    }
    const nl = buf.subarray(start, end).indexOf(10);
    if (nl < 0) return;
    const line = dec.decode(buf.subarray(start, start + nl));
    start += nl + 1;
    if (!line.trim()) continue;
    let msg: Msg;
    try {
      msg = JSON.parse(line);
    } catch {
      continue;
    }
    const need = (msg.result as { $bytes?: unknown } | undefined)?.$bytes;
    if (typeof need === "number" && need >= 0) pending = { msg, need };
    else route(msg, null);
  }
}

for await (const chunk of Deno.stdin.readable) {
  append(chunk);
  drain();
}
// stdin closed: the app is gone, so stop the plugins (Workers keep the loop alive otherwise).
for (const w of workers.values()) w.terminate();
Deno.exit(0);
