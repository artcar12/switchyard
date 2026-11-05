// opencode processes and the sessions they own (R1 opencode.md §4 steps 1 and 2, §8), ported from
// the Rust reader (`crates/core/src/providers/opencode/procs.rs`). No authoritative link exists:
// a process names its session with `-s <id>`, or owns the latest session of its directory
// updated since it started.
//
// Paths are compared as `dirKey` gives them. The Rust reader compares them after `realpath`; a
// plugin can't resolve paths outside its read roots, so the key is lexical (`.` and `..`
// resolved, repeated and trailing slashes dropped) and folds macOS's `/private/{tmp,var,etc}`
// into their `/tmp`, `/var`, `/etc` links. A project reached through any other symlink compares
// unequal here where the Rust reader would pair it (spec §12, SY-44.5).

import type { Head } from "./store.ts";
import { byteOrder, SAME_START_TOLERANCE_MS } from "./status.ts";

/** `opencode` subcommands that are not sessions (R1 §4 item 1, plus the account, install and
 * shell-completion commands, which never start a session). */
export const NON_SESSION_SUBCOMMANDS = [
  "serve",
  "web",
  "attach",
  "acp",
  "mcp",
  "models",
  "session",
  "export",
  "stats",
  "db",
  "debug",
  "auth",
  "upgrade",
  "uninstall",
  "import",
  "completion",
  "agent",
];

/** Options that take a value (`--opt value` and `--opt=value` alike), across the TUI and `run`. */
const VALUE_OPTIONS = [
  "-s",
  "--session",
  "-m",
  "--model",
  "--agent",
  "--port",
  "--hostname",
  "--prompt",
  "--log-level",
  "--dir",
  "-f",
  "--file",
  "--format",
  "--title",
  "--attach",
  "--variant",
  "--mdns-domain",
  "--cors",
];

/** What an opencode session process's argv says. */
export interface Argv {
  /** `-s/--session <id>`. */
  session: string | null;
  /** `-c/--continue`. */
  cont: boolean;
  /** `opencode run …`. */
  run: boolean;
  /** The TUI's positional `[project]`, or `run --dir <dir>`, as typed. */
  dir: string | null;
}

/** The file name of a path as Rust's `Path::file_name` gives it (trailing slashes and `.`
 * components ignored; none for `..` or an empty path). */
function fileName(p: string): string | null {
  const parts = p.split("/").filter((c) => c !== "" && c !== ".");
  const last = parts[parts.length - 1];
  return last === undefined || last === ".." ? null : last;
}

/** The argv of an opencode session process (the TUI, `opencode [project]`, `-s`, `-c`, or
 * `opencode run …`), else null: another program, a non-session subcommand, or the delegation
 * wrapper's `opencode-mcp-server`. */
export function parse(args: string[]): Argv | null {
  if (args.length === 0) return null;
  const argv0 = fileName(args[0]);
  if (argv0 !== "opencode" && argv0 !== "opencode.exe") return null;
  if (args.some((a) => a.includes("opencode-mcp-server"))) return null;
  const out: Argv = { session: null, cont: false, run: false, dir: null };
  let positional = false;
  let first = true;
  let i = 1;
  while (i < args.length) {
    const a = args[i];
    i += 1;
    const opt = !positional && a.startsWith("-") && a.length > 1;
    if (opt) {
      if (a === "--") {
        positional = true;
        continue;
      }
      const eq = a.indexOf("=");
      let name = a;
      let inline: string | null = null;
      if (eq >= 0 && a.slice(0, eq).startsWith("--")) {
        name = a.slice(0, eq);
        inline = a.slice(eq + 1);
      }
      let value: string | null = null;
      if (VALUE_OPTIONS.includes(name)) {
        if (inline !== null) {
          value = inline;
        } else {
          i += 1;
          value = args[i - 1] ?? null;
        }
      }
      if (name === "-s" || name === "--session") {
        out.session = value !== null && value !== "" ? value : null;
      } else if (name === "-c" || name === "--continue") {
        out.cont = true;
      } else if (name === "--dir" && out.run) {
        out.dir = value;
      }
      continue;
    }
    if (first) {
      first = false;
      if (NON_SESSION_SUBCOMMANDS.includes(a)) return null;
      if (a === "run") out.run = true;
      else out.dir = a;
    }
    // Later positionals: `run`'s message words.
  }
  return out;
}

/** `path` made absolute against `base` (an absolute `path` stands alone), as `Path::join`. */
export function join(base: string, path: string): string {
  if (path.startsWith("/")) return path;
  if (base === "") return path;
  return base.endsWith("/") ? base + path : `${base}/${path}`;
}

/** The key a directory is compared by (module docs). */
export function dirKey(p: string): string {
  if (p === "") return "";
  const abs = p.startsWith("/");
  const out: string[] = [];
  for (const c of p.split("/")) {
    if (c === "" || c === ".") continue;
    if (c === "..") {
      if (out.length > 0 && out[out.length - 1] !== "..") out.pop();
      else if (!abs) out.push("..");
      continue;
    }
    out.push(c);
  }
  if (abs && out[0] === "private" && ["tmp", "var", "etc"].includes(out[1])) out.shift();
  const s = out.join("/");
  return abs ? `/${s}` : s;
}

/** Whether directory key `dir` is one of `roots` (keys) or inside one. */
export function underAny(dir: string, roots: string[]): boolean {
  return roots.some((r) => r !== "" && (dir === r || dir.startsWith(r.endsWith("/") ? r : `${r}/`)));
}

/** A live opencode session process. */
export interface Proc {
  pid: number;
  start_ms: number;
  /** The project dir's key: `[project]` or `--dir` against the cwd, else the cwd. */
  dir: string;
  argv: Argv;
}

/** Which session a process shows. */
export interface Owned {
  /** Index into the processes. */
  proc: number;
  session: string;
  /** Two or more processes share the dir and this pairing is a guess: the status is unknown. */
  ambiguous: boolean;
}

/** Pair processes with top-level sessions (`heads`, with their directory keys).
 *
 * 1. `-s <id>`: that session, unless the same dir has a session created after the process
 *    started and updated after it (`/new` or an in-TUI switch keeps the old argv; R1 §8).
 * 2. Otherwise the dir's sessions updated since the process started (`-c`: or else the dir's
 *    latest), most recently updated first. With several processes in one dir, a session goes to
 *    the latest process started before it was created; a process left without one takes the
 *    most recent session still free, marked ambiguous.
 *
 * A process with no session yet (no prompt sent) shows nothing. */
export function assign(procs: Proc[], heads: [Head, string][]): Owned[] {
  const taken = new Set<string>();
  const out: Owned[] = [];
  const byId = new Map<string, [Head, string]>();
  // Rust's map keeps the last of a repeated id.
  for (const hd of heads) byId.set(hd[0].id, hd);
  const inDir = (dir: string): Head[] =>
    heads
      .filter(([, d]) => d === dir)
      .map(([h]) => h)
      // Most recently updated first; ids break ties (newer ids sort first in opencode).
      .sort((a, b) => b.time_updated - a.time_updated || byteOrder(a.id, b.id));

  // Pinned processes first.
  const unpinned: number[] = [];
  for (const [i, p] of procs.entries()) {
    const pin = p.argv.session === null ? undefined : byId.get(p.argv.session);
    if (pin === undefined) {
      unpinned.push(i);
      continue;
    }
    const [pinned, pdir] = pin;
    const newer = inDir(pdir).find((h) =>
      h.id !== pinned.id &&
      !taken.has(h.id) &&
      h.time_created >= p.start_ms - SAME_START_TOLERANCE_MS &&
      h.time_updated > pinned.time_updated
    );
    const id = newer?.id ?? pinned.id;
    if (!taken.has(id)) {
      taken.add(id);
      out.push({ proc: i, session: id, ambiguous: false });
    }
  }

  // The rest, by dir.
  const groups: [string, number[]][] = [];
  for (const i of unpinned) {
    const dir = procs[i].dir;
    const g = groups.find(([d]) => d === dir);
    if (g) g[1].push(i);
    else groups.push([dir, [i]]);
  }
  for (const [dir, group] of groups) {
    const sessions = inDir(dir).filter((h) => !taken.has(h.id));
    const recent = (p: Proc) =>
      sessions.filter((h) => h.time_updated >= p.start_ms - SAME_START_TOLERANCE_MS);
    if (group.length === 1) {
      const i = group[0];
      const p = procs[i];
      const pick = recent(p)[0] ?? (p.argv.cont ? sessions[0] : undefined);
      if (pick !== undefined) {
        taken.add(pick.id);
        out.push({ proc: i, session: pick.id, ambiguous: false });
      }
      continue;
    }
    // Several processes: each session goes to the latest process started before it was
    // created; each process shows its most recently updated one.
    const ownerOf = new Map<number, Head>();
    for (const h of sessions) {
      let owner: number | null = null;
      for (const i of group) {
        if (procs[i].start_ms - SAME_START_TOLERANCE_MS > h.time_created) continue;
        if (
          owner === null || procs[i].start_ms > procs[owner].start_ms ||
          (procs[i].start_ms === procs[owner].start_ms && procs[i].pid >= procs[owner].pid)
        ) owner = i;
      }
      if (owner !== null && h.time_updated >= procs[owner].start_ms - SAME_START_TOLERANCE_MS) {
        // `sessions` is newest-updated first: the first one a process gets is its own.
        if (!ownerOf.has(owner)) ownerOf.set(owner, h);
      }
    }
    const left: number[] = [];
    for (const i of group) {
      const h = ownerOf.get(i);
      if (h !== undefined && !taken.has(h.id)) {
        taken.add(h.id);
        out.push({ proc: i, session: h.id, ambiguous: false });
      } else {
        left.push(i);
      }
    }
    for (const i of left) {
      const free = recent(procs[i]).find((h) => !taken.has(h.id));
      if (free !== undefined) {
        taken.add(free.id);
        out.push({ proc: i, session: free.id, ambiguous: true });
      }
    }
  }
  return out.sort((a, b) => procs[a.proc].pid - procs[b.proc].pid);
}
