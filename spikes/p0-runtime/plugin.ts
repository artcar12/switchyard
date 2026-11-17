// A stand-in reader doing today's idle work per call (plugin design, Backlog doc-2, §5; SY-44.1):
// `live` every 500 ms, `index` (changed files only) every 2 s. Nothing here is the real reader;
// it only costs what the real one would cost when nothing changes.
//
// As the design requires, the plugin has no file access of its own: every listing, stat and read
// is a host-service call (`host`), answered by the harness standing in for the Rust host.
// Batched calls, as the Rust host would offer them: `fs.list_stat` (readdir plus stat of a whole
// tree, one reply) and `fs.read_many` (several small files, one reply).
//
// kind "claude": live lists and reads every sessions/*.json; index list-stats projects/ and the
//   desktop record dirs, comparing against the last walk.
// kind "procs": live filters the process rows the host passed in; index list-stats its root.

export type Init = { kind: "claude" | "procs"; root: string; name: string };
export type Host = (method: string, params: unknown) => Promise<any>;

export function makePlugin(init: Init, host: Host) {
  const seen = new Map<string, string>(); // path -> "mtime:size"

  async function index() {
    const roots = init.kind === "claude"
      ? [`${init.root}/projects`, `${init.root}/records`]
      : [init.root];
    const files: [string, number, number][] = await host("fs.list_stat", { roots, depth: 1 });
    let changed = 0;
    for (const [p, mtime, size] of files) {
      const key = `${mtime}:${size}`;
      if (seen.get(p) !== key) {
        seen.set(p, key);
        changed++;
      }
    }
    return { upserts: changed, removals: 0, files: files.length };
  }

  async function live(procs: { pid: number; name: string }[]) {
    if (init.kind === "claude") {
      const files: [string, number, number][] = await host("fs.list_stat", {
        roots: [`${init.root}/sessions`],
        depth: 0,
      });
      const texts: string[] = await host("fs.read_many", { paths: files.map((f) => f[0]) });
      return texts.map((t) => {
        const j = JSON.parse(t);
        return { id: j.sessionId, status: j.status };
      });
    }
    return procs.filter((p) => p.name === init.name).map((p) => ({ pid: p.pid }));
  }

  return {
    async handle(method: string, params: any): Promise<unknown> {
      switch (method) {
        case "initialize":
          return { protocol: 1, name: init.name };
        case "index":
          return await index();
        case "live":
          return await live(params?.procs ?? []);
        case "probe":
          // Permission check: try to read a path directly, bypassing the host.
          try {
            Deno.readTextFileSync(params.path);
            return "read";
          } catch (e) {
            return (e as Error).name;
          }
        default:
          throw new Error(`no method ${method}`);
      }
    },
  };
}
