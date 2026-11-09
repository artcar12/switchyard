// A configurable test plugin: `<data_dir>/control.json` says what each call does (README.md).
import { definePlugin, host, type LiveRow, type Row } from "switchyard:sdk";

type Control = { mode?: string; delay_ms?: number; outside?: string; only?: string[] };

async function dataDir(): Promise<string> {
  const s = await host.settings();
  return String(s.data_dir);
}

async function control(): Promise<Control> {
  try {
    return JSON.parse(await host.fs.readText(`${await dataDir()}/control.json`));
  } catch {
    return {};
  }
}

async function act(c: Control): Promise<void> {
  if (c.delay_ms) await new Promise((r) => setTimeout(r, c.delay_ms));
  switch (c.mode) {
    case "error":
      throw new Error("the test plugin failed on purpose");
    case "crash":
      setTimeout(() => {
        throw new Error("the test plugin crashed on purpose");
      }, 0);
      await new Promise(() => {});
      break;
    case "hang":
      for (;;) { /* spin */ }
  }
}

async function attempt(name: string, f: () => unknown): Promise<Row> {
  try {
    await f();
    return { id: `probe:${name}`, title: "allowed" };
  } catch (e) {
    const code = (e as { code?: string }).code;
    return { id: `probe:${name}`, title: `refused ${code ?? (e as Error).name}` };
  }
}

async function probes(c: Control): Promise<Row[]> {
  const outside = c.outside ?? "/etc/hosts";
  // deno-lint-ignore no-explicit-any
  const D = (globalThis as any).Deno;
  return [
    await attempt("deno_read", () => D.readTextFileSync(outside)),
    await attempt("deno_env", () => D.env.get("HOME")),
    await attempt("deno_run", () => new D.Command("/bin/echo").outputSync()),
    await attempt("deno_write", () => D.writeTextFileSync(`${outside}.x`, "x")),
    await attempt("fetch", () => fetch("http://127.0.0.1:9/")),
    await attempt("import", () => import(`file://${outside}`)),
    await attempt("host_read_outside", () => host.fs.read(outside)),
    await attempt("host_sqlite_attach", async () => {
      const dir = await dataDir();
      await host.sqlite(`${dir}/store.db`, `ATTACH '${outside}' AS x`);
    }),
  ];
}

async function readRows(): Promise<Row[]> {
  const dir = `${await dataDir()}/sessions`;
  const rows: Row[] = [];
  let entries: { kind: string; name: string }[] = [];
  try {
    entries = await host.fs.list(dir);
  } catch { /* none */ }
  for (const e of entries) {
    if (e.kind === "file" && e.name.endsWith(".json")) {
      rows.push(JSON.parse(await host.fs.readText(`${dir}/${e.name}`)));
    }
  }
  // A large file read through a binary frame: its length and byte sum as a row.
  try {
    const big = await host.fs.read(`${await dataDir()}/big.bin`, { max: 32 * 1024 * 1024 });
    let sum = 0;
    for (const b of big.bytes) sum = (sum + b) % 1_000_000_007;
    rows.push({ id: "big", title: `${big.bytes.length}:${sum}` });
  } catch (e) {
    if ((e as { code?: string }).code !== "not_found") rows.push({ id: "big", title: String(e) });
  }
  rows.sort((a, b) => a.id.localeCompare(b.id));
  return rows;
}

let owned = 0;

export default definePlugin({
  async index(_scan, cursor) {
    const c = await control();
    await act(c);
    const rows = c.mode === "probes" ? await probes(c) : await readRows();
    const next = (Number(cursor ?? 0) || 0) + 1;
    // `only`: an incremental pass with just these rows (none: a pass that found no change).
    if (c.only) {
      return { full: false, upserts: rows.filter((r) => c.only!.includes(r.id)), cursor: next };
    }
    return { full: true, upserts: rows, cursor: next };
  },
  async live(procs) {
    const c = await control();
    await act(c);
    let rows: LiveRow[] = [];
    try {
      rows = JSON.parse(await host.fs.readText(`${await dataDir()}/live.json`));
    } catch { /* none */ }
    // A row may name its process by `pid: "matched"`: the first process the host matched.
    const first = procs.find((p) => p.matched);
    return rows.map((r) => ((r.pid as unknown) === "matched" ? { ...r, pid: first?.pid ?? null } : r));
  },
  async prose(id) {
    const c = await control();
    await act(c);
    const t = await host.jsonlTail(`${await dataDir()}/prose/${id}.jsonl`);
    return new TextDecoder().decode(t.bytes).split("\n").filter(Boolean).map((l) => JSON.parse(l));
  },
  // A desktop (`code`) row has none, as Claude's.
  resume(session) {
    if (session.kind === "code") return null;
    return { args: ["--resume", session.id] };
  },
  // Each asked owner value's `data_dir`, with this Worker's call count as its pid: a test sees
  // which answers the host asked for again.
  owner(asked) {
    owned++;
    return asked.map((a) => {
      const d = (a.owner as { data_dir?: unknown } | null)?.data_dir;
      return typeof d === "string" ? { data_dir: d, pid: owned } : null;
    });
  },
  liveUsesProcs: true,
});
