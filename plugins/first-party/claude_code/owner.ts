// Which desktop instance owns a session (ccsession `owner.py`): its data dir, and that
// instance's main process, found by walking the ppid chain up from the live session's pid, else
// by matching the data dir to a running main process. A port of
// `crates/core/src/providers/claude_code/owner.rs`.
//
// The host gives the processes the manifest matches (`Claude`, `claude-desktop`: every desktop
// main process is one) with their argv, and their ancestors; the chain above a live session's
// own pid (a `claude` CLI, which isn't matched) comes from `proc.lookup`.

import { host, type Owner, type OwnerAsk, type Proc, pytext } from "switchyard:sdk";

/** macOS main executable suffix. */
const MAIN_EXE = "/Contents/MacOS/Claude";
/** Linux main executable name. */
const LINUX_EXE = "claude-desktop";
const ARG = "--user-data-dir=";

/** `--user-data-dir=(.+?)(?= --|$)` on the joined argv. */
function dataDirArg(args: string): string | undefined {
  let at = args.indexOf(ARG);
  while (at >= 0) {
    const rest = args.slice(at + ARG.length);
    let i = 0;
    for (const c of rest) {
      if (c === "\n") break;
      const e = i + c.length;
      if (rest.startsWith(" --", e) || e === rest.length || rest.slice(e) === "\n") {
        return rest.slice(0, e);
      }
      i = e;
    }
    at = args.indexOf(ARG, at + 1);
  }
  return undefined;
}

/** `os.path.normpath(os.path.expanduser(value.strip().strip('"')))`. */
function cleanDir(value: string, home: string | null): string {
  const v = pytext.strip(value).replace(/^"+|"+$/g, "");
  let expanded = v;
  if (v.startsWith("~") && home !== null) {
    const rest = v.slice(1);
    if (rest === "" || rest.startsWith("/")) expanded = home.replace(/\/+$/, "") + rest;
  }
  return pytext.normpath(expanded);
}

function mainDataDirMac(args: string, dflt: string, home: string | null): string | null {
  const at = args.indexOf(" --");
  const exe = at < 0 ? args : args.slice(0, at);
  if (!exe.endsWith(MAIN_EXE) || args.includes("--type=")) return null;
  const d = dataDirArg(args);
  return d === undefined ? dflt : cleanDir(d, home);
}

function mainDataDirLinux(
  exe: string | null,
  args: string,
  dflt: string,
  home: string | null,
): string | null {
  let name: string;
  if (exe !== null) {
    name = pytext.basename(exe);
  } else {
    const at = args.indexOf(" --");
    const a = at < 0 ? args : args.slice(0, at);
    name = a.slice(a.lastIndexOf("/") + 1);
  }
  if (name !== LINUX_EXE || args.includes("--type=")) return null;
  const d = dataDirArg(args);
  return d === undefined ? dflt : cleanDir(d, home);
}

const LINUX = (globalThis as { Deno?: { build?: { os?: string } } }).Deno?.build?.os === "linux";

/** The default data dir: `<data_root>/Claude`. */
export function defaultDataDir(root: string): string {
  return pytext.normpath(`${root.replace(/\/+$/, "")}/Claude`);
}

const ANCESTORS_MAX = 64;
/** The most pids one `proc.lookup` call takes. */
const LOOKUP_MAX = 256;

/** ccsession `resolve` for each session: the live session's chain wins when it reaches the
 * instance holding the record; otherwise the record's data dir is matched to a running instance
 * (the lowest main pid). */
export async function owners(
  asked: OwnerAsk[],
  procs: Proc[],
  dataRoot: string,
  home: string | null,
): Promise<(Owner | null)[]> {
  const dflt = defaultDataDir(dataRoot);
  const ppid = new Map<number, number>();
  const mainOf = new Map<number, string>();
  for (const p of procs) {
    ppid.set(p.pid, p.ppid);
    if (!p.matched) continue;
    const args = (p.argv ?? []).join(" ");
    const d = LINUX ? mainDataDirLinux(p.exe, args, dflt, home) : mainDataDirMac(args, dflt, home);
    if (d !== null) mainOf.set(p.pid, d);
  }
  const instances = new Map<string, number>();
  for (const [pid, d] of [...mainOf].sort((a, b) => a[0] - b[0])) {
    if (!instances.has(d)) instances.set(d, pid);
  }
  // The chains above the live sessions' own pids.
  const pids = [
    ...new Set(asked.map((a) => a.pid).filter((p): p is number => typeof p === "number")),
  ];
  const known = new Set<number>(ppid.keys());
  for (let at = 0; at < pids.length; at += LOOKUP_MAX) {
    for (const l of await host.proc.lookup(pids.slice(at, at + LOOKUP_MAX))) {
      if (!l.running) continue;
      known.add(l.pid);
      let child = l.pid;
      for (const a of l.ancestors) {
        if (!ppid.has(child)) ppid.set(child, a.pid);
        known.add(a.pid);
        if (!ppid.has(a.pid)) ppid.set(a.pid, a.ppid);
        child = a.pid;
      }
      if (!ppid.has(child)) ppid.set(child, 0);
    }
  }
  const mainAncestor = (pid: number): [number, string] | null => {
    const seen = new Set<number>();
    while (pid !== 0 && !seen.has(pid) && seen.size < ANCESTORS_MAX) {
      seen.add(pid);
      if (!known.has(pid)) return null;
      const d = mainOf.get(pid);
      if (d !== undefined) return [pid, d];
      pid = ppid.get(pid) ?? 0;
    }
    return null;
  };
  return asked.map((a) => {
    const o = a.owner as { data_dir?: unknown } | null;
    if (typeof o?.data_dir !== "string") return null;
    const dataDir = pytext.normpath(o.data_dir);
    let pid: number | null = null;
    if (typeof a.pid === "number") {
      const m = mainAncestor(a.pid);
      if (m !== null && m[1] === dataDir) pid = m[0];
    }
    if (pid === null) pid = instances.get(dataDir) ?? null;
    return { data_dir: dataDir, pid };
  });
}
