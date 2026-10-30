// Shape B: one Deno host process; each plugin in a Worker with no permissions at all (it reads
// agent data only through host services, design §5). Requests to a plugin carry `plugin` (its
// index); a plugin's host-service calls carry ids "w<index>-<n>", which route the replies back.
// Usage: deno run --allow-read=<plugin dir> --unstable-worker-options host_main.ts <specs json>
type Spec = { kind: "claude" | "procs"; root: string; name: string };
const specs: Spec[] = JSON.parse(Deno.args[0]);
const enc = new TextEncoder();

function send(msg: unknown) {
  Deno.stdout.writeSync(enc.encode(JSON.stringify(msg) + "\n"));
}

const workers = specs.map((spec, index) => {
  const w = new Worker(new URL("./worker.ts", import.meta.url).href, {
    type: "module",
    // @ts-ignore: `deno` options are typed only under --unstable-worker-options
    deno: { permissions: "none" },
  });
  w.onmessage = (e) => send(e.data);
  w.onerror = (e) => {
    send({ jsonrpc: "2.0", id: null, error: { code: -32001, message: `worker: ${e.message}` } });
    e.preventDefault();
  };
  w.postMessage({ init: spec, index });
  return w;
});

let rest = "";
for await (const chunk of Deno.stdin.readable.pipeThrough(new TextDecoderStream())) {
  rest += chunk;
  let i;
  while ((i = rest.indexOf("\n")) >= 0) {
    const line = rest.slice(0, i);
    rest = rest.slice(i + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method) workers[msg.plugin].postMessage(msg);
    else workers[Number(String(msg.id).slice(1, String(msg.id).indexOf("-")))].postMessage(msg);
  }
}
// stdin closed: the engine is gone, so stop the plugins (Workers keep the loop alive otherwise).
for (const w of workers) w.terminate();
