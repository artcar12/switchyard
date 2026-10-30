// The speed corpus read through a host service instead of Deno's own file access (design §5:
// plugins read agent data only through the host). Shape B: this main thread routes; the index runs
// in a Worker with no permissions at all. speed_host.py stands in for the Rust host.
//
// Out on stdout, one JSON line each: {"id","file"} (a transcript for the index), {"id","ping"}
// (a live round trip, every 500 ms), {"id","prose"} (a JSONL tail, every 2 s).
// In on stdin, one header line each, answered in order:
//   json wire: {"id","result":"<file text>"} for a file (plain JSON-RPC);
//   bin wire:  {"id","len"} and then len raw bytes, transferred to the Worker without a copy;
//   {"id","pong":true} for a ping; {"id","len"} plus bytes for a prose tail (both wires).
// Usage: deno run --allow-read=. --unstable-worker-options speed_host.ts <json|bin> <naive|skip> <n>
const [wire, mode, nFiles] = [Deno.args[0], Deno.args[1], Number(Deno.args[2])];
const enc = new TextEncoder();
const dec = new TextDecoder();
let nid = 0;
const pending = new Map<number, (h: any, bytes: Uint8Array | null) => void>();

function request(body: Record<string, unknown>, cb: (h: any, bytes: Uint8Array | null) => void) {
  const id = ++nid;
  pending.set(id, cb);
  Deno.stdout.writeSync(enc.encode(JSON.stringify({ id, ...body }) + "\n"));
}

// Live: a round trip through the host every 500 ms. Gap: how far each tick fired from 500 ms after
// the previous one (so timer drift doesn't add up); rtt: the round trip itself.
const gaps: number[] = [];
const rtts: number[] = [];
let prev = performance.now();
const tick = setInterval(() => {
  const now = performance.now();
  gaps.push(now - prev - 500);
  prev = now;
  request({ ping: true }, () => rtts.push(performance.now() - now));
}, 500);

// Prose: a 256 KB tail of one transcript through the host every 2 s, parsed to its last 50 entries.
const prose: number[] = [];
const tail = setInterval(() => {
  const t = performance.now();
  request({ prose: 7 }, (_h, bytes) => {
    const lines = dec.decode(bytes!).split("\n").filter((l) => l.startsWith("{"));
    lines.slice(-50).map((l) => JSON.parse(l).type);
    prose.push(performance.now() - t);
  });
}, 2000);

// One reader for everything on stdin.
(async () => {
  const reader = Deno.stdin.readable.getReader();
  let buf = new Uint8Array(1 << 20);
  let have = 0;
  async function fill(min: number) {
    while (have < min) {
      const { value, done } = await reader.read();
      if (done) return false;
      if (have + value.length > buf.length) {
        const nb = new Uint8Array(Math.max(buf.length * 2, have + value.length));
        nb.set(buf.subarray(0, have));
        buf = nb;
      }
      buf.set(value, have);
      have += value.length;
    }
    return true;
  }
  function take(n: number) {
    const out = buf.slice(0, n);
    buf.copyWithin(0, n, have);
    have -= n;
    return out;
  }
  for (;;) {
    let i = buf.subarray(0, have).indexOf(10);
    while (i < 0) {
      const from = have;
      if (!(await fill(have + 1))) return;
      const j = buf.subarray(from, have).indexOf(10);
      if (j >= 0) i = from + j;
    }
    const head = JSON.parse(dec.decode(take(i + 1)));
    let bytes: Uint8Array | null = null;
    if (head.len !== undefined) {
      await fill(head.len);
      bytes = take(head.len);
    }
    const cb = pending.get(head.id);
    pending.delete(head.id);
    cb?.(head, bytes);
  }
})();

const runs: number[] = [];
for (let r = 0; r < 3; r++) {
  const w = new Worker(new URL("./speed_hworker.ts", import.meta.url).href, {
    type: "module",
    // @ts-ignore: unstable worker options
    deno: { permissions: "none" },
  });
  const done: any = await new Promise((resolve) => {
    w.onmessage = (e) => {
      const m = e.data;
      if (m.done) return resolve(m);
      request({ file: m.file }, (h, bytes) => {
        if (bytes) w.postMessage({ id: m.id, bytes }, [bytes.buffer]);
        else w.postMessage({ id: m.id, text: h.result });
      });
    };
    w.postMessage({ start: true, n: nFiles, mode });
  });
  w.terminate();
  if (done.sessions !== nFiles || done.turns !== 30 || done.project !== "garden") {
    throw new Error(`wrong result: ${JSON.stringify(done)}`);
  }
  runs.push(done.secs);
}
clearInterval(tick);
clearInterval(tail);
Deno.stdout.writeSync(enc.encode(JSON.stringify({ end: true }) + "\n"));
const max = (a: number[]) => (a.length ? Math.max(...a) : NaN).toFixed(1);
console.error(JSON.stringify({
  wire,
  mode,
  best_s: Math.min(...runs).toFixed(3),
  runs_s: runs.map((x) => x.toFixed(2)),
  live_ticks: gaps.length,
  live_gap_max_ms: max(gaps),
  live_rtt_max_ms: max(rtts),
  prose_calls: prose.length,
  prose_max_ms: max(prose),
}));
Deno.exit(0);
