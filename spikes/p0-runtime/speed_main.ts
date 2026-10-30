// The claude_index_speed corpus through a TS reader (SY-44.1 AC #5). The full index runs in its
// own Worker; meanwhile this thread keeps a 500 ms live tick (each tick's distance from 500 ms
// after the previous one, so timer drift doesn't add up) and serves a prose tail every 2 s
// (duration measured). Direct file reads: the comparison point for speed_host.ts, which reads
// through the host as the design requires.
//
// Usage: deno run --allow-read=<corpus home>,. speed_main.ts <corpus home> [naive|skip]
//   naive: JSON.parse every line.  skip: don't parse lines the reader never needs whole (a
//   tool-result line is recognised by a prefix scan), the TS analogue of pyjson::loads_wanted.
const home = Deno.args[0];
const mode = Deno.args[1] ?? "naive";
const dir = `${home}/.claude/projects/-corpus`;
const files = [...Deno.readDirSync(dir)].map((e) => `${dir}/${e.name}`).sort();

const gaps: number[] = [];
const prose: number[] = [];
let prev = performance.now();
const live = setInterval(() => {
  const now = performance.now();
  gaps.push(now - prev - 500);
  prev = now;
}, 500);

const tail = setInterval(() => {
  const t = performance.now();
  const f = Deno.openSync(files[7]);
  const size = f.statSync().size;
  const want = Math.min(size, 256 * 1024);
  const buf = new Uint8Array(want);
  f.seekSync(size - want, Deno.SeekMode.Start);
  let got = 0;
  while (got < want) {
    const r = f.readSync(buf.subarray(got));
    if (r === null) break;
    got += r;
  }
  f.close();
  const lines = new TextDecoder().decode(buf).split("\n").filter((l) => l.startsWith("{"));
  lines.slice(-50).map((l) => JSON.parse(l).type);
  prose.push(performance.now() - t);
}, 2000);

const runs: number[] = [];
for (let i = 0; i < 5; i++) {
  const w = new Worker(new URL("./speed_worker.ts", import.meta.url).href, { type: "module" });
  const res: any = await new Promise((resolve) => {
    w.onmessage = (e) => resolve(e.data);
    w.postMessage({ files, mode });
  });
  w.terminate();
  if (res.sessions !== 400 || res.turns !== 30 || res.project !== "garden") {
    throw new Error(`wrong result: ${JSON.stringify(res)}`);
  }
  runs.push(res.secs);
}
clearInterval(live);
clearInterval(tail);
const max = (a: number[]) => Math.max(...a);
console.log(JSON.stringify({
  mode,
  best_s: Math.min(...runs).toFixed(3),
  runs_s: runs.map((r) => r.toFixed(2)),
  live_ticks: gaps.length,
  live_gap_max_ms: max(gaps).toFixed(1),
  prose_calls: prose.length,
  prose_max_ms: max(prose).toFixed(1),
}));
