// The Switchyard plugin SDK (plugin design §5 API). Plugins import it as `switchyard:sdk`, which
// the host maps to this file in the app; they import nothing else from outside their folder.
//
//   import { definePlugin, host } from "switchyard:sdk";
//   export default definePlugin({
//     async index(scan, cursor) { return { upserts: [], removals: [], cursor }; },
//     async live(procs) { return []; },
//     async prose(id) { return []; },
//     resume(session) { return { args: ["--resume", session.id] }; },
//   });
//
// A plugin has no file, network or process access of its own: it reads agent data through
// `host` (below), which checks every path against the plugin's effective read roots.

export * as pyjson from "./pyjson.ts";
export * as pytext from "./pytext.ts";

export const PROTOCOL = 1;
export const SDK_VERSION = "0.1.0";

/** A process start as the host reads it: epoch ms (macOS exact; Linux an estimate) and Linux
 * start ticks. */
export interface ProcStart {
  epoch_ms: number | null;
  ticks: number | null;
}

/** A process `live` is given: one the plugin's `processes` match (`matched`), with argv,
 * executable, cwd and (with `open_files`) open files; or an ancestor of one, with only pid,
 * ppid, start and executable. */
export interface Proc {
  pid: number;
  ppid: number;
  start: ProcStart | null;
  exe: string | null;
  matched: boolean;
  argv?: string[];
  cwd?: string | null;
  open_files?: string[];
}

export type LiveStatus = "waiting" | "busy" | "idle" | "error" | "unknown";

/** A pull request a session mentions. */
export interface Pr {
  number: number | null;
  url: string | null;
  repo: string | null;
  state: string | null;
  branch: string | null;
}
export type OpenVia = "native" | "terminal" | "none";

/** A session row. Only `id` is required; the host fills the rest (project from cwd, class,
 * account) the same way for every plugin. */
export interface Row {
  id: string;
  title?: string | null;
  cwd?: string | null;
  /** Left out: the host attributes it from `cwd` (and `mentions`). Sent, null included: kept as
   * sent, so send it only when the plugin decides the project itself. */
  project?: string | null;
  branch?: string | null;
  kind?: "code" | "cowork" | "cli";
  open_via?: OpenVia;
  archivable?: boolean;
  dormant_eligible?: boolean;
  /** The app instance (a desktop data dir's name). When set, it decides the row's `account`
   * label (the user's `instance_accounts` entry for it, else this name), whatever `account`
   * says. */
  instance?: string | null;
  account_id?: string | null;
  instance_tag?: string | null;
  account_tag?: string | null;
  summary?: string | null;
  needs_user?: boolean | null;
  needs_action_text?: string | null;
  first_prompt?: string | null;
  last_prompt?: string | null;
  last_reply?: string | null;
  created?: number | null;
  last?: number | null;
  last_message?: number | null;
  last_prompt_at?: number | null;
  turns?: number;
  archived?: boolean;
  dormant?: boolean;
  outcome?: "ok" | "error" | "interrupted";
  error_kind?: string | null;
  api_status?: number | null;
  resets_at?: number | null;
  parent_id?: string | null;
  host_session_id?: string | null;
  entrypoint?: string | null;
  pid?: number | null;
  started?: number | null;
  status_since?: number | null;
  waiting_for?: string | null;
  prs?: Pr[];
  /** How `project` was found; the host works it out from the project when left out. */
  project_source?: "cwd" | "mentions" | "none";
  /** Anything JSON naming who owns the session (Claude: its desktop instance's data dir). The
   * host hands it back to `owner` (design §6); a row without one has no owner. */
  owner?: unknown;
  /** The title, prompts and reply are as the plugin wants them shown: the host neither clips
   * them nor turns an empty one into none. */
  raw?: boolean;
  /** For a row whose cwd gives no project (`project` null): repo names under the projects root
   * that the session's tool calls touched, with counts, in first-mention order. The host takes
   * the one mentioned most (the first on a tie) whose folder exists, if it has at least 3. */
  mentions?: [string, number][];
}

/** A session with a running process. With `overlay` true (the default) it is laid over the
 * indexed row with the same id; with `overlay` false the indexed row is a different record this
 * process isn't running, so the live fields replace the row's and its record-only fields
 * (archive state, desktop summary, owner) are cleared. */
export interface LiveRow extends Row {
  status: LiveStatus;
  overlay?: boolean;
  /** Fields for a session the index doesn't have (yet): used only when no indexed row has this
   * id, under the row's own fields. `live` runs in its own context and can't see the index, so a
   * plugin says here what it would otherwise take from the indexed row. */
  if_unindexed?: Partial<Row>;
}

export type Scan = "changed" | "full" | "live";

export interface IndexResult {
  /** `upserts` holds every session the plugin knows (anything else is gone). */
  full?: boolean;
  upserts: Row[];
  removals?: string[];
  /** Anything JSON; handed back to the next `index`. */
  cursor?: unknown;
  /** Files skipped, as "<path>: <why>" (never session text). */
  faults?: string[];
  /** Anything JSON for `live` (and `prose`, `owner`) to see as `LiveContext.shared`: they run in
   * another context and can't see the index. Left out, the last one stays. */
  shared?: unknown;
}

export interface ProseEntry {
  role: "user" | "assistant";
  text: string;
  at?: number | null;
}

/** `resume`: arguments only; the host runs them with the manifest's `cli.program`. */
export interface Resume {
  args: string[];
  cwd?: string;
}

/** What `index` is told about the host. */
/** Where projects are: the projects root and the worktree folders folded into their repo (the
 * host's project rule, `projectOf`). */
export interface Projects {
  root: string;
  worktree_dirs: string[];
}

export interface IndexContext {
  /** Where summary runs work (the summary-run dir, as given and resolved). The host drops rows
   * whose cwd is under one; a plugin can skip them early, before reading their files. */
  summaryRoots: string[];
  /** The watched folders the host saw a change under since the last index, or null when it
   * doesn't know (the first index, the fallback timer, a watcher that failed): then read them all.
   * A folder is a read root, or the folder of a file root (agy's summaries DB, say), canonical as
   * `host.roots()` gives them; a change under a root inside another lists both (an inner root not
   * there yet is listed once the host watches it, within about 2 s). */
  changed: string[] | null;
  projects: Projects;
}

/** What `live` is told about the host. */
export interface LiveContext {
  /** The host's clock for this call, epoch ms: what a status that ages with time (a tool
   * running for more than a second, say) is judged against, so a fixture can fix it. */
  now: number;
  /** Where summary runs work (as in `IndexContext`): a process whose project is under one is a
   * summary run's. */
  summaryRoots: string[];
  projects: Projects;
  /** What the last index result shared (`IndexResult.shared`), or null before any. */
  shared: unknown;
}

/** What `owner` is asked: each session's owner value and pid (live sessions have one). */
export interface OwnerAsk {
  owner: unknown;
  pid: number | null;
}

/** An owner: the instance's data dir and, when it runs, its main process. */
export interface Owner {
  data_dir: string;
  pid: number | null;
}

/** Where a session's archive flag is: `file` (absolute) and `key`. */
export interface ArchiveTarget {
  file: string;
  key: string;
}

/** The instance names and account ids the host wants tags for. */
export interface TagAsk {
  instances: string[];
  accounts: string[];
}

/** Each asked value's tag (`null`: none). A value left out keeps the host's tag. */
export interface TagAnswer {
  instances?: Record<string, string | null>;
  accounts?: Record<string, string | null>;
}

/** What `owner` is told about the host. */
export interface OwnerContext {
  /** `$HOME`, to expand a `~` an agent's argv may carry. */
  home: string | null;
  shared: unknown;
}

export interface Plugin {
  index?(
    scan: Scan,
    cursor: unknown,
    liveIds: string[],
    ctx: IndexContext,
  ): IndexResult | Promise<IndexResult>;
  live?(procs: Proc[], ctx: LiveContext): LiveRow[] | Promise<LiveRow[]>;
  prose?(id: string, ctx: { shared: unknown }): ProseEntry[] | Promise<ProseEntry[]>;
  resume?(session: Row): Resume | null | undefined;
  openNative?(session: Row): { link: string } | null | Promise<{ link: string } | null>;
  /** The record `session` is archived through: a file inside the plugin's write roots and the
   * JSON key of its one `true`/`false` flag, which the host swaps in place. `null`: none. */
  archive?(session: Row): ArchiveTarget | null | Promise<ArchiveTarget | null>;
  /** The tags for instance names and account ids (design §7 `instances`, `accounts`): a tag
   * for each value, `null` for none. */
  tags?(ask: TagAsk): TagAnswer | Promise<TagAnswer>;
  /** Who owns each session (design §6), against the process view `live` gets. */
  owner?(
    sessions: OwnerAsk[],
    procs: Proc[],
    ctx: OwnerContext,
  ): (Owner | null)[] | Promise<(Owner | null)[]>;
  /** Whether `live` finds its sessions in the process table (so the host reads it every 2 s). */
  liveUsesProcs?: boolean | (() => boolean);
}

/** The plugin's definition, as its entry module's default export. */
export function definePlugin(p: Plugin): Plugin {
  return p;
}

export interface Stat {
  kind: "file" | "dir" | "other";
  size: number;
  mtime_ms: number | null;
  /** The inode, and the mtime to the nanosecond as decimal text, for "did it change" checks. */
  ino: number;
  mtime_ns: string;
}

export interface Entry extends Stat {
  name: string;
}

export interface WalkEntry extends Stat {
  /** Relative to the walked path. */
  path: string;
}

export interface Bytes {
  bytes: Uint8Array;
  size: number;
  mtime_ms: number | null;
  truncated: boolean;
}

/** A host-service failure: `code` is "outside" (not under the plugin's read roots, symlinks
 * followed), "not_found", "not_regular" (a FIFO or device), "too_large", "invalid" or "io". */
export class HostError extends Error {
  constructor(readonly code: string, message: string) {
    super(message);
    this.name = "HostError";
  }
}

type Call = (method: string, params: unknown) => Promise<unknown>;
let call: Call = () => Promise.reject(new HostError("invalid", "not running under the host"));

/** @internal The runtime wires the host channel here. */
export function _setHostCall(c: Call) {
  call = c;
}

/** The host services (plugin design §5 Host services). Paths are absolute. */
export const host = {
  fs: {
    stat: (path: string) => call("fs.stat", { path }) as Promise<Stat>,
    /** `stat` for many paths in one call (at most 4096): each a `Stat`, or `{ error: code }`
     * with the code `stat` would throw. */
    statMany: (paths: string[]) =>
      call("fs.stat_many", { paths }) as Promise<(Stat | { error: string })[]>,
    list: (path: string) => call("fs.list", { path }) as Promise<Entry[]>,
    /** A walk of `path` (files and folders below it, `depth` levels, default 8). */
    walk: (path: string, depth = 8) =>
      call("fs.walk", { path, depth }) as Promise<WalkEntry[]>,
    /** Bytes of a regular file (FIFOs and devices are refused), from `offset`, at most `max`. */
    read: (path: string, opts: { offset?: number; max?: number } = {}) =>
      call("fs.read", { path, ...opts }) as Promise<Bytes>,
    readText: async (path: string, opts: { offset?: number; max?: number } = {}) =>
      new TextDecoder().decode((await host.fs.read(path, opts)).bytes),
  },
  /** The last complete lines of a JSONL file, at most `maxBytes` from its end. */
  jsonlTail: (path: string, maxBytes = 256 * 1024) =>
    call("jsonl.tail", { path, max_bytes: maxBytes }) as Promise<Bytes>,
  /** A read-only query on an SQLite file. `copy` reads a consistent copy (stat, copy, stat
   * again), for a store its agent may be writing. */
  sqlite: (path: string, sql: string, params: unknown[] = [], opts: { copy?: boolean } = {}) =>
    call("sqlite.query", { path, sql, params, ...opts }) as Promise<{
      columns: string[];
      rows: unknown[][];
    }>,
  proc: {
    /** Whether each pid runs, its start, and its ancestor chain (pid, ppid, start, executable);
     * `ancestors: false` leaves the chain out (empty), which saves the host a walk per pid. */
    lookup: (pids: number[], opts: { ancestors?: boolean } = {}) =>
      call("proc.lookup", { pids, ...opts }) as Promise<
        { pid: number; running: boolean; start: ProcStart | null; ancestors: Proc[] }[]
      >,
    /** Two host reads of a start are the same process start (exact). */
    sameStart: (a: ProcStart, b: ProcStart) =>
      call("proc.same_start", { a, b }) as Promise<boolean>,
    /** `pid` runs and its start is the one the agent recorded (Claude's `procStart` rule). */
    matchesRecorded: (pid: number, recorded: string | number) =>
      call("proc.matches_recorded", { pid, recorded }) as Promise<boolean>,
  },
  /** The plugin's settings (path values expanded). */
  settings: () => call("settings.get", {}) as Promise<Record<string, unknown>>,
  /** The plugin's effective read roots now (canonical, glob matches included). */
  roots: () => call("roots.list", {}) as Promise<string[]>,
};

/** Unicode White_Space, the set Rust's `str::trim` strips (JavaScript's `trim` also strips
 * U+FEFF and keeps U+0085). */
const WS = "\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000";
const TRIM = new RegExp(`^[${WS}]+|[${WS}]+$`, "g");

/** `s` with leading and trailing whitespace removed as Rust's `str::trim` does, so a port of a
 * Rust reader keeps its text byte for byte. */
export function trimWhitespace(s: string): string {
  return s.replace(TRIM, "");
}

type Listener = (roots: string[]) => void;
const rootListeners: Listener[] = [];

/** Called when the effective read roots change (a glob match appears or goes, or a root
 * folder's own listing changes). */
export function onRootsChanged(f: Listener) {
  rootListeners.push(f);
}

/** @internal */
export function _rootsChanged(roots: string[]) {
  for (const f of rootListeners) f(roots);
}

/** The host's project rule (ccsession `project_of`): the first path segment under the projects
 * root, with `<repo>/<worktree dir>/<x>` folded back into its repo; null for the root itself or
 * outside it. */
export function projectOf(cwd: string | null | undefined, projects: Projects): string | null {
  if (!cwd) return null;
  for (const d of projects.worktree_dirs) {
    const sep = `/${d.replace(/^\/+|\/+$/g, "")}/`;
    const at = cwd.indexOf(sep);
    if (at >= 0) cwd = cwd.slice(0, at);
  }
  cwd = cwd.replace(/\/+$/, "");
  const root = projects.root.replace(/\/+$/, "") + "/";
  if (!cwd.startsWith(root)) return null;
  const first = cwd.slice(root.length).split("/")[0];
  return first === "" ? null : first;
}
