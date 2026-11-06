// agy, the Antigravity CLI, as a plugin (SY-44.4): a port of the Rust reader
// (`crates/core/src/providers/agy`) that reads only through the host services. The Rust reader
// stays the one the app shows and stores; this one runs beside it as a shadow (plugin design
// §14 P3).
//
// Store (`data_dir`, `~/.gemini/antigravity-cli/`):
// - `conversation_summaries.db`: one row per conversation. The index and the live status read it.
// - `conversations/<uuid>.db`: each step's status. Live status only.
// - `presence/<uuid>.lock`: open in the agy process that opened the conversation first.
// - `brain/<uuid>/.system_generated/logs/transcript.jsonl`: one line per settled step. Prompts,
//   replies and turn counts for the index, and `prose`.
//
// Both SQLite stores are read through the host's consistent copy (`copy: true`), and only when
// the pair (`X.db`, `X.db-wal`) changed since the last read. Summary runs (cwd under the
// summary-run dir) are dropped by the host, rows and processes alike.
//
// The index keeps its state in its Worker's memory; the cursor only says which Worker state it
// belongs to. A new Worker (after a restart) reads everything and says `full`.

import {
  definePlugin,
  host,
  HostError,
  type IndexResult,
  type LiveRow,
  type LiveStatus,
  type Proc,
  type ProcStart,
  type ProseEntry,
  type Row,
  type Stat,
} from "switchyard:sdk";
import {
  type Facts,
  foldLine,
  lineProse,
  maxOpt,
  noFacts,
  parseLine,
  preclip,
  PROMPT_CLIP,
  type Step,
  steps,
  STEPS_SQL,
  SUMMARIES_SQL,
  type SummaryRow,
  summaryRows,
  TITLE_CLIP,
  validId,
} from "./records.ts";
import { status } from "./status.ts";

/** `agy` subcommands that are not sessions; process matching skips them (R1 agy.md §4 item 1a). */
const NON_SESSION_SUBCOMMANDS = [
  "agent",
  "agents",
  "agentapi",
  "changelog",
  "help",
  "install",
  "mcp",
  "mic-serve",
  "models",
  "plugin",
  "plugins",
  "remote-control",
  "update",
];

/** The most bytes one `fs.read` returns. */
const READ_MAX = 32 * 1024 * 1024;
/** The most paths one `fs.statMany` takes, and the most path bytes sent in one (a host call is
 * at most 1 MiB, with room for the framing). */
const STAT_MANY = 4096;
const STAT_BYTES = 768 * 1024;
/** The most pids one `proc.lookup` takes. */
const LOOKUP_MAX = 256;

async function dataDir(): Promise<string> {
  const s = await host.settings();
  return String(s.data_dir ?? "").replace(/\/+$/, "");
}

const summariesDb = (root: string) => `${root}/conversation_summaries.db`;
const convDb = (root: string, id: string) => `${root}/conversations/${id}.db`;
const transcript = (root: string, id: string) =>
  `${root}/brain/${id}/.system_generated/logs/transcript.jsonl`;

/** Missing: not there, or (under a narrow grant) not there to be checked. */
const missing = (e: unknown) =>
  e instanceof HostError && (e.code === "not_found" || e.code === "outside");

/** The DB, or its table, isn't there yet: agy hasn't written anything. */
const nothingYet = (e: unknown) =>
  missing(e) || (e instanceof HostError && e.code === "invalid" && e.message.includes("no such table"));

type Sig = { size: number; ino: number; mtime_ns: string } | null;
type PairSig = [Sig, Sig];

/** A regular file's signature; null when absent. A non-regular file is an error. */
async function fileSig(path: string): Promise<Sig> {
  let st: Stat;
  try {
    st = await host.fs.stat(path);
  } catch (e) {
    if (missing(e)) return null;
    throw e;
  }
  if (st.kind !== "file") throw new HostError("not_regular", `${path}: not a regular file`);
  return { size: st.size, ino: st.ino, mtime_ns: st.mtime_ns };
}

const pairSig = async (db: string): Promise<PairSig> => [
  await fileSig(db),
  await fileSig(`${db}-wal`),
];

const sameSig = (a: Sig, b: Sig) =>
  a === null || b === null
    ? a === b
    : a.size === b.size && a.ino === b.ino && a.mtime_ns === b.mtime_ns;
const samePair = (a: PairSig, b: PairSig) => sameSig(a[0], b[0]) && sameSig(a[1], b[1]);

async function query(db: string, sql: string): Promise<unknown[][]> {
  return (await host.sqlite(db, sql, [], { copy: true })).rows;
}

/** What the index takes from one transcript, read from where the last read stopped. */
interface TranscriptScan {
  ino: number;
  /** The file's size when last looked at: unchanged means nothing to read. */
  seen_len: number;
  /** Bytes read, up to the last complete line. */
  offset: number;
  facts: Facts;
}

const noScan = (): TranscriptScan => ({ ino: 0, seen_len: 0, offset: 0, facts: noFacts() });

const isNoScan = (t: TranscriptScan) =>
  t.ino === 0 && t.seen_len === 0 && t.offset === 0 &&
  JSON.stringify(t.facts) === JSON.stringify(noFacts());

const NL = 0x0a;

function concat(a: Uint8Array, b: Uint8Array): Uint8Array {
  if (a.length === 0) return b;
  const out = new Uint8Array(a.length + b.length);
  out.set(a);
  out.set(b, a.length);
  return out;
}

type StatOr = Stat | { error: string };

/** Each path's stat, many per host call. */
async function statAll(paths: string[]): Promise<StatOr[]> {
  const out: StatOr[] = [];
  const enc = new TextEncoder();
  let chunk: string[] = [];
  let bytes = 0;
  for (const p of paths) {
    const n = enc.encode(JSON.stringify(p)).length + 1;
    if (chunk.length > 0 && (chunk.length === STAT_MANY || bytes + n > STAT_BYTES)) {
      out.push(...await host.fs.statMany(chunk));
      chunk = [];
      bytes = 0;
    }
    chunk.push(p);
    bytes += n;
  }
  if (chunk.length > 0) out.push(...await host.fs.statMany(chunk));
  return out;
}

/** Read what was appended since the last read (from the start if the file was replaced or
 * shrank). A missing file reads as no facts. True when the facts may have changed; a file whose
 * inode and size are unchanged is only stat'ed (`got`, the stat taken for the whole pass). Works
 * on `t` in place. */
async function updateScan(t: TranscriptScan, path: string, got: StatOr): Promise<boolean> {
  if ("error" in got) {
    if (got.error !== "not_found" && got.error !== "outside") {
      throw new HostError(got.error, `${path}: ${got.error}`);
    }
    const had = !isNoScan(t);
    Object.assign(t, noScan());
    return had;
  }
  const st = got;
  if (st.kind !== "file") throw new HostError("not_regular", "not a file");
  if (st.ino === t.ino && st.size === t.seen_len) return false;
  if (st.ino !== t.ino || st.size < t.offset) Object.assign(t, noScan(), { ino: st.ino });
  t.seen_len = st.size;
  let carry = new Uint8Array(0);
  let at = t.offset;
  while (at < st.size) {
    const r = await host.fs.read(path, { offset: at, max: Math.min(st.size - at, READ_MAX) });
    if (r.bytes.length === 0) break;
    at += r.bytes.length;
    const buf = concat(carry, r.bytes);
    let start = 0;
    for (let i = buf.indexOf(NL); i >= 0; i = buf.indexOf(NL, start)) {
      const line = buf.subarray(start, i + 1);
      t.offset += line.length;
      start = i + 1;
      const v = parseLine(line);
      if (v !== undefined) foldLine(t.facts, v);
    }
    // A line still being written: read it next time.
    carry = buf.slice(start);
  }
  return true;
}

/** The index's state, kept in the Index Worker between calls. */
interface IndexState {
  /** Which state a cursor belongs to: a new Worker has another. */
  token: string;
  /** The summaries pair as last read; null before the first good read. */
  db: PairSig | null;
  /** The session rows (top-level), by id. */
  rows: Map<string, SummaryRow>;
  transcripts: Map<string, TranscriptScan>;
  /** Each row as last sent, as JSON, for the diff. */
  sent: Map<string, string>;
}

const TOKEN = crypto.randomUUID();
let indexState: IndexState | null = null;

function freshState(): IndexState {
  return { token: TOKEN, db: null, rows: new Map(), transcripts: new Map(), sent: new Map() };
}

function cloneScan(t: TranscriptScan): TranscriptScan {
  return { ...t, facts: { ...t.facts } };
}

function sessionRow(row: SummaryRow, facts: Facts | null): Row {
  const f = facts ?? noFacts();
  return {
    id: row.id,
    title: preclip(row.title, TITLE_CLIP),
    cwd: row.workspace,
    kind: "cli",
    open_via: "terminal",
    archivable: false,
    dormant_eligible: false,
    first_prompt: preclip(f.first_prompt, PROMPT_CLIP),
    last_prompt: preclip(f.last_prompt, PROMPT_CLIP),
    last_reply: preclip(f.last_reply, PROMPT_CLIP),
    created: f.created,
    last: row.last_modified ?? row.last_user_input,
    last_message: f.last_message,
    last_prompt_at: maxOpt(f.last_prompt_at, row.last_user_input),
    turns: f.turns,
  };
}

/** One index scan: the summaries (when the pair changed, or on a full scan), then each
 * session's transcript from where its last read stopped. The state is only kept on success. */
/** `path` is `root` or below it (whole components). */
const under = (path: string, root: string) =>
  path === root || path.startsWith(root.endsWith("/") ? root : `${root}/`);

async function index(scan: string, cursor: unknown, summaryRoots: string[]): Promise<IndexResult> {
  const known = indexState !== null &&
    typeof cursor === "object" && cursor !== null &&
    (cursor as { token?: unknown }).token === indexState.token;
  const full = scan === "full" || !known;
  const prev = full ? freshState() : indexState!;
  const next: IndexState = {
    token: TOKEN,
    db: prev.db,
    rows: prev.rows,
    transcripts: new Map(),
    sent: prev.sent,
  };
  const root = await dataDir();
  let changed = full;
  const db = summariesDb(root);
  const sig = await pairSig(db);
  if (next.db === null || !samePair(next.db, sig)) {
    try {
      const rows = summaryRows(await query(db, SUMMARIES_SQL));
      // Summary runs' rows are no sessions (the host drops them too): their files aren't read.
      const summaryRun = (r: SummaryRow) =>
        r.workspace !== null && summaryRoots.some((root) => under(r.workspace!, root));
      next.rows = new Map(
        rows.filter((r) => r.top_level && !summaryRun(r)).map((r) => [r.id, r]),
      );
      next.db = sig;
    } catch (e) {
      // agy not installed, the store was removed, or agy hasn't created the table yet.
      if (!nothingYet(e)) throw e;
      next.rows = new Map();
      next.db = [null, null];
    }
    changed = true;
  }
  const ids = [...next.rows.keys()];
  const stats = await statAll(ids.map((id) => transcript(root, id)));
  for (const [i, id] of ids.entries()) {
    const t = cloneScan(prev.transcripts.get(id) ?? noScan());
    try {
      if (await updateScan(t, transcript(root, id), stats[i])) changed = true;
    } catch {
      // An unreadable transcript keeps what was read from it.
      Object.assign(t, prev.transcripts.get(id) ?? noScan());
    }
    next.transcripts.set(id, t);
  }
  const out: IndexResult = { full, upserts: [], removals: [], cursor: { token: TOKEN } };
  if (changed) {
    const sent = new Map<string, string>();
    for (const r of next.rows.values()) {
      const row = sessionRow(r, next.transcripts.get(r.id)?.facts ?? null);
      const json = JSON.stringify(row);
      sent.set(r.id, json);
      if (full || prev.sent.get(r.id) !== json) out.upserts.push(row);
    }
    if (!full) out.removals = [...prev.sent.keys()].filter((id) => !sent.has(id));
    next.sent = sent;
  }
  indexState = next;
  return out;
}

/** Whether a process is an agy session process: argv[0] is `agy` and its first argument isn't a
 * non-session subcommand. */
export function isSessionProc(args: string[]): boolean {
  if (args.length === 0) return false;
  const parts = args[0].split("/").filter((c) => c !== "" && c !== ".");
  const name = parts[parts.length - 1];
  if (name === undefined || name === ".." || name !== "agy") return false;
  return !(args.length > 1 && NON_SESSION_SUBCOMMANDS.includes(args[1]));
}

/** `--conversation=<uuid>` or `--conversation <uuid>` (Go's flag package also takes one dash). */
export function conversationArg(args: string[]): string | null {
  for (let i = 1; i < args.length; i++) {
    const a = args[i];
    const flag = a.startsWith("--") ? a.slice(2) : a.startsWith("-") ? a.slice(1) : null;
    if (flag === null) continue;
    const eq = flag.indexOf("=");
    let id: string;
    if (eq >= 0) {
      if (flag.slice(0, eq) !== "conversation") continue;
      id = flag.slice(eq + 1);
    } else if (flag === "conversation") {
      if (i + 1 >= args.length) return null;
      id = args[++i];
    } else {
      continue;
    }
    return validId(id) ? id : null;
  }
  return null;
}

/** The live side's state, kept in the Main Worker between calls. */
const live = {
  /** Whether the store existed at the first `live` call (`liveUsesProcs`); null before it. */
  installed: null as boolean | null,
  /** The summaries as `live` last read them, with the pair they came from. */
  rows: null as { sig: PairSig; rows: Map<string, SummaryRow> } | null,
  /** Steps of the live conversations. */
  convs: new Map<string, { sig: PairSig; steps: Step[] }>(),
  /** Each live conversation's status and when this plugin first saw it. */
  since: new Map<string, [LiveStatus, number]>(),
};

function clearLive() {
  live.convs.clear();
  live.since.clear();
}

/** The summaries for `live`, re-read when the pair changed. A failed read keeps the last. */
async function refreshLiveRows(root: string) {
  const db = summariesDb(root);
  let sig: PairSig;
  try {
    sig = await pairSig(db);
  } catch {
    return;
  }
  if (live.rows !== null && samePair(live.rows.sig, sig)) return;
  try {
    const rows = summaryRows(await query(db, SUMMARIES_SQL));
    live.rows = { sig, rows: new Map(rows.map((r) => [r.id, r])) };
  } catch (e) {
    if (nothingYet(e)) live.rows = { sig: [null, null], rows: new Map() };
  }
}

/** A live conversation's steps, re-read when its pair changed. Null when they can't be read and
 * never were; a failed re-read keeps the last. */
async function refreshConv(root: string, id: string): Promise<Step[] | null> {
  const db = convDb(root, id);
  try {
    const sig = await pairSig(db);
    const had = live.convs.get(id);
    if (had === undefined || !samePair(had.sig, sig)) {
      try {
        live.convs.set(id, { sig, steps: steps(await query(db, STEPS_SQL)) });
      } catch (e) {
        // No steps yet.
        if (nothingYet(e)) live.convs.set(id, { sig: [null, null], steps: [] });
      }
    }
  } catch {
    // The pair can't be stat'ed: keep what was read.
  }
  return live.convs.get(id)?.steps ?? null;
}

/** The process that has a conversation open. */
type Holder = { pid: number; start: ProcStart; proc: Proc };

/** The conversations open in an agy process, with their status. Without an agy process this
 * reads nothing but the process view it is given. */
async function liveSessions(procs: Proc[]): Promise<LiveRow[]> {
  if (live.installed === null) {
    // The data dir itself isn't granted, only its parts: any of them there means installed.
    live.installed = (await host.roots()).length > 0;
  }
  const cands = procs.filter((p) => p.matched && isSessionProc(p.argv ?? []));
  if (cands.length === 0) {
    clearLive();
    return [];
  }
  // The view may be a few seconds old: the process must still be the same one.
  const looked = [];
  for (let i = 0; i < cands.length; i += LOOKUP_MAX) {
    looked.push(...await host.proc.lookup(cands.slice(i, i + LOOKUP_MAX).map((p) => p.pid), {
      ancestors: false,
    }));
  }
  const alive: { proc: Proc; start: ProcStart }[] = [];
  for (const [i, p] of cands.entries()) {
    const l = looked[i];
    if (!l?.running || l.start === null) continue;
    const same = p.start === null ||
      ((p.start.epoch_ms !== null || p.start.ticks !== null) &&
        p.start.epoch_ms === l.start.epoch_ms && p.start.ticks === l.start.ticks) ||
      await host.proc.sameStart(p.start, l.start);
    if (!same) continue;
    alive.push({ proc: p, start: l.start });
  }
  const root = await dataDir();
  const presence = (await host.roots()).find((r) => r.split("/").pop() === "presence");
  const owners = new Map<string, Holder>();
  const locking = new Set<number>();
  if (presence !== undefined) {
    for (const { proc, start } of alive) {
      for (const f of proc.open_files ?? []) {
        const slash = f.lastIndexOf("/");
        const name = f.slice(slash + 1);
        if (f.slice(0, slash) !== presence || !name.endsWith(".lock")) continue;
        const id = name.slice(0, -".lock".length);
        if (!validId(id)) continue;
        if (!owners.has(id)) owners.set(id, { pid: proc.pid, start, proc });
        locking.add(proc.pid);
      }
    }
  }
  // Only a process holding no lock: one that holds a lock is on that conversation, whatever its
  // argv says (it forked or switched away from it).
  for (const { proc, start } of alive.filter((a) => !locking.has(a.proc.pid))) {
    const id = conversationArg(proc.argv ?? []);
    if (id !== null && !owners.has(id)) owners.set(id, { pid: proc.pid, start, proc });
  }
  if (owners.size === 0) {
    clearLive();
    return [];
  }
  await refreshLiveRows(root);
  const now = Date.now();
  const out: LiveRow[] = [];
  for (const id of [...owners.keys()].sort()) {
    const h = owners.get(id)!;
    const row = live.rows?.rows.get(id) ?? null;
    if (row !== null && !row.top_level) continue;
    const got = await refreshConv(root, id);
    const [st, waitingFor] = got === null ? ["unknown" as LiveStatus, null] : status(row, got, h.start.epoch_ms);
    const prior = live.since.get(id);
    const since = prior !== undefined && prior[0] === st ? prior[1] : now;
    live.since.set(id, [st, since]);
    const unindexed: SummaryRow = row ?? {
      id,
      title: "",
      workspace: h.proc.cwd ?? null,
      last_modified: null,
      last_user_input: null,
      status: "",
      not_fully_idle: false,
      top_level: true,
    };
    out.push({
      id,
      status: st,
      pid: h.pid,
      started: h.start.epoch_ms,
      status_since: since,
      waiting_for: waitingFor,
      if_unindexed: sessionRow(unindexed, null),
    });
  }
  const ids = new Set(out.map((r) => r.id));
  for (const id of [...live.convs.keys()]) if (!ids.has(id)) live.convs.delete(id);
  for (const id of [...live.since.keys()]) if (!ids.has(id)) live.since.delete(id);
  return out;
}

/** The user prompts and model replies of `transcript.jsonl`, in order. */
async function prose(id: string): Promise<ProseEntry[]> {
  if (!validId(id)) return [];
  const path = transcript(await dataDir(), id);
  const out: ProseEntry[] = [];
  const take = (line: Uint8Array) => {
    const p = lineProse(parseLine(line));
    if (p !== null) out.push({ role: p.user ? "user" : "assistant", text: p.text, at: p.at });
  };
  let st: Stat;
  try {
    st = await host.fs.stat(path);
  } catch (e) {
    if (missing(e)) return [];
    throw e;
  }
  let carry = new Uint8Array(0);
  let at = 0;
  while (at < st.size) {
    const r = await host.fs.read(path, { offset: at, max: Math.min(st.size - at, READ_MAX) });
    if (r.bytes.length === 0) break;
    at += r.bytes.length;
    const buf = concat(carry, r.bytes);
    let start = 0;
    for (let i = buf.indexOf(NL); i >= 0; i = buf.indexOf(NL, start)) {
      take(buf.subarray(start, i));
      start = i + 1;
    }
    carry = buf.slice(start);
  }
  if (carry.length > 0) take(carry);
  return out;
}

export default definePlugin({
  index: (scan, cursor, _liveIds, ctx) => index(scan, cursor, ctx?.summaryRoots ?? []),
  live: (procs) => liveSessions(procs),
  prose,
  /** `agy --conversation=<uuid>`, run in the session's workspace (R1 §5). */
  resume(session) {
    if (!validId(session.id) || !session.cwd) return null;
    return { args: [`--conversation=${session.id}`], cwd: session.cwd };
  },
  /** Only once agy's store exists (checked at the first `live` call): without agy this costs
   * the engine nothing. */
  liveUsesProcs: () => live.installed ?? true,
});
