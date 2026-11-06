// opencode as a plugin (SY-44.5): a port of the Rust reader (`crates/core/src/providers/opencode`)
// that reads only through the host services. The Rust reader stays the one the app shows and
// stores; this one runs beside it as a shadow (plugin design §14 P4).
//
// - Store: one SQLite DB, `<data_dir>/opencode.db`, read in place through the host's read-only
//   SQLite service (`store.ts`). Nothing is ever written to it or next to it.
// - Index: `event_sequence(aggregate_id, seq)` is the change cursor: a session whose `seq` moved
//   is read again; a session row that is gone is removed (R1 §5). Top-level sessions only:
//   sub-agent sessions count for their parent's status, they are not rows. The host watches the
//   data folder (the store and the log), so any change there asks for an index.
// - Live: there is no live file. `live` takes the opencode processes the host matched, pairs
//   each with the session it shows (`procs.ts`), and derives the status from the session's last
//   message and its running tool parts (`status.ts`). Waiting for bash and question is exact from
//   storage; for other tools it is read from the shared log's `asking` line (`log.ts`).
// - Summary runs (sessions and processes under the summary-run dir) are left out.
// - Resume: `opencode -s <id>` in the session's directory.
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
  type Proc as HostProc,
  type ProcStart,
  type ProseEntry,
  type Row,
  trimWhitespace,
} from "switchyard:sdk";
import { LogTail } from "./log.ts";
import { assign, dirKey, join, parse, type Proc, underAny } from "./procs.ts";
import {
  eventSeqs,
  type Head,
  heads,
  type IndexMsg,
  indexMessages,
  proseParts,
  seqsOf,
  type TextPart,
  textParts,
  toolParts,
} from "./store.ts";
import { status, type Verdict } from "./status.ts";

/** The DB file and the shared log inside `data_dir`. */
const DB_FILE = "opencode.db";
const LOG_FILE = "log/opencode.log";
/** The title a session has until the title model renames it. */
const UNTITLED = "New session - ";
/** The host's clip lengths (`TITLE_CLIP`, `PROMPT_CLIP`). */
const TITLE_CLIP = 120;
const PROMPT_CLIP = 280;
/** How many characters of a `text` part the index reads at first (`messageText`). */
const TEXT_CLIP = 2048;
/** How often a live session's fallback row (`if_unindexed`) is read again while it changes. */
const UNINDEXED_REREAD_MS = 10_000;
/** The most pids one `proc.lookup` takes. */
const LOOKUP_MAX = 256;

/** Python's `str.split()` whitespace: Unicode White_Space and U+001C to U+001F. */
const PY_SPACE =
  /[\t\n\v\f\r \x1c-\x1f\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/g;

const collapse = (t: string) => t.split(PY_SPACE).filter((w) => w !== "").join(" ");

/** Text cut short for a row the host clips to `n` code points (whitespace collapsed, then
 * `n - 1` and an ellipsis): whitespace collapsed and at most `n + 2` code points kept, which
 * clips to the same text, so a long prompt never crosses the wire whole. */
function preclip(t: string | null, n: number): string | null {
  if (t === null) return null;
  const c = collapse(t);
  const cps = [...c];
  return cps.length <= n + 2 ? c : cps.slice(0, n + 2).join("");
}

async function dataDir(): Promise<string> {
  const s = await host.settings();
  return String(s.data_dir ?? "").replace(/\/+$/, "");
}

/** Missing: not there, or (under a narrow grant) not there to be checked. */
const missing = (e: unknown) =>
  e instanceof HostError && (e.code === "not_found" || e.code === "outside");

/** Whether the store is there: a regular file. Not there (or not a file) is false; another
 * failure is thrown, as the Rust reader's metadata error is. */
async function storeThere(db: string): Promise<boolean> {
  try {
    return (await host.fs.stat(db)).kind === "file";
  } catch (e) {
    if (missing(e)) return false;
    throw e;
  }
}


/** The joined text of a message's `text` parts as the Rust reader takes it (non-synthetic,
 * non-blank parts joined by a newline), pre-clipped; null when it has none. With parts cut to
 * `TEXT_CLIP`, `exact` says whether the cut can't change the result. */
function joinedText(parts: TextPart[]): { text: string | null; exact: boolean } {
  const kept: string[] = [];
  for (const p of parts) {
    if (p.synthetic) continue;
    const cut = p.cut;
    if (trimWhitespace(p.text) === "") {
      if (cut) return { text: null, exact: false };
      continue;
    }
    kept.push(p.text);
    if (cut) {
      // The rest can only matter while the collapsed text is short of the clip.
      const joined = kept.join("\n");
      return [...collapse(joined)].length >= PROMPT_CLIP + 2
        ? { text: preclip(joined, PROMPT_CLIP), exact: true }
        : { text: null, exact: false };
    }
  }
  return { text: kept.length === 0 ? null : preclip(kept.join("\n"), PROMPT_CLIP), exact: true };
}

/** Message texts (`joinedText`), read on demand and kept for one session read. */
class Texts {
  private got = new Map<string, string | null>();
  constructor(private db: string) {}

  /** Read these messages' parts (cut), and any whose cut matters again in full. */
  async load(mids: string[]) {
    const want = mids.filter((m) => !this.got.has(m));
    if (want.length === 0) return;
    const by = new Map<string, TextPart[]>(want.map((m) => [m, []]));
    for (const p of await textParts(this.db, want, TEXT_CLIP)) by.get(p.message)?.push(p);
    const again: string[] = [];
    for (const [m, parts] of by) {
      const j = joinedText(parts);
      if (j.exact) this.got.set(m, j.text);
      else again.push(m);
    }
    if (again.length === 0) return;
    const full = new Map<string, TextPart[]>(again.map((m) => [m, []]));
    for (const p of await textParts(this.db, again)) full.get(p.message)?.push(p);
    for (const [m, parts] of full) this.got.set(m, joinedText(parts).text);
  }

  async of(mid: string): Promise<string | null> {
    await this.load([mid]);
    return this.got.get(mid) ?? null;
  }
}

/** The first message of `msgs` (in order) that `want` takes and that has text. */
async function firstWithText(
  texts: Texts,
  msgs: IndexMsg[],
  want: (m: IndexMsg) => boolean,
): Promise<[IndexMsg, string] | null> {
  for (const m of msgs) {
    if (!want(m) || !m.may_have_text) continue;
    const t = await texts.of(m.id);
    if (t !== null) return [m, t];
  }
  return null;
}

/** A status code that fits a `u16`, else null. */
const u16 = (n: number | null) => (n !== null && n >= 0 && n <= 65535 ? n : null);

/** One index row, as the Rust reader's `read_session` builds it. */
async function readSession(db: string, h: Head): Promise<Row> {
  const msgs = await indexMessages(db, h.id);
  const last = msgs.length === 0 ? null : msgs[msgs.length - 1];
  const complete = last !== null && !last.user && last.completed !== null;
  const v = await status(
    { db, heads: new Map([[h.id, h]]), log: new LogTail(null) },
    h.id,
    null,
    0,
    last,
    complete ? undefined : [],
  );
  let outcome: "ok" | "error" | "interrupted" = "ok";
  let errorKind: string | null = null;
  let apiStatus: number | null = null;
  if (v?.outcome === "error") {
    outcome = "error";
    if (v.detail?.kind === "error") {
      errorKind = v.detail.name;
      apiStatus = u16(v.detail.status_code);
    }
  } else if (v?.outcome === "interrupted") {
    outcome = "interrupted";
  }
  const texts = new Texts(db);
  const rev = [...msgs].reverse();
  const firstUser = msgs.find((m) => m.user && m.may_have_text);
  const lastUser = rev.find((m) => m.user && m.may_have_text);
  const lastReply = rev.find((m) => !m.user && m.may_have_text);
  await texts.load(
    [firstUser, lastUser, lastReply].filter((m) => m !== undefined).map((m) => m!.id),
  );
  const firstPrompt = await firstWithText(texts, msgs, (m) => m.user);
  const lastPrompt = await firstWithText(texts, rev, (m) => m.user);
  const reply = await firstWithText(texts, rev, (m) => !m.user);
  const promptAt = await firstWithText(texts, rev, (m) => m.user && m.created !== 0);
  const title = trimWhitespace(h.title) !== "" && !h.title.startsWith(UNTITLED)
    ? preclip(h.title, TITLE_CLIP)
    : null;
  let lastMessage: number | null = null;
  for (const m of msgs) {
    const t = m.completed ?? m.created;
    if (t !== 0 && (lastMessage === null || t > lastMessage)) lastMessage = t;
  }
  return {
    id: h.id,
    title,
    cwd: h.directory === "" ? null : h.directory,
    kind: "cli",
    open_via: "terminal",
    archivable: false,
    dormant_eligible: false,
    first_prompt: firstPrompt?.[1] ?? null,
    last_prompt: lastPrompt?.[1] ?? null,
    last_reply: reply?.[1] ?? null,
    created: h.time_created === 0 ? null : h.time_created,
    last: h.time_updated === 0 ? null : h.time_updated,
    // The latest message end (a reply's completion, else a message's creation): the session
    // row's `time_updated` also moves on title and metadata updates.
    last_message: lastMessage,
    last_prompt_at: promptAt?.[0].created ?? null,
    turns: msgs.filter((m) => m.user).length,
    archived: h.time_archived !== null,
    dormant: false,
    outcome,
    error_kind: errorKind,
    api_status: apiStatus,
  };
}

/** The index's state, kept in the Index Worker between calls. */
interface IndexState {
  /** Which state a cursor belongs to: a new Worker has another. */
  token: string;
  /** `event_sequence.seq` per session id, as of the last scan. */
  seqs: Map<string, number>;
  /** The ids of the index rows. */
  known: Set<string>;
  /** Sessions whose read failed, skipped until their `seq` moves: id → error. */
  faults: Map<string, string>;
}

const TOKEN = crypto.randomUUID();
let indexState: IndexState | null = null;

const faultList = (st: IndexState | null) =>
  st === null ? [] : [...st.faults].map(([id, e]) => `session ${id}: ${e}`);

const sortById = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

async function index(
  scan: string,
  cursor: unknown,
  summaryRoots: string[],
): Promise<IndexResult> {
  const known = indexState !== null &&
    typeof cursor === "object" && cursor !== null &&
    (cursor as { token?: unknown }).token === indexState.token;
  const full = scan === "full" || !known;
  const prev: IndexState = full || indexState === null
    ? { token: TOKEN, seqs: new Map(), known: new Set(), faults: new Map() }
    : indexState;
  const out: IndexResult = { full, upserts: [], removals: [], cursor: { token: TOKEN } };
  const root = await dataDir();
  const db = `${root}/${DB_FILE}`;
  if (!await storeThere(db)) {
    // No store: everything the index had is gone.
    out.full = full || prev.known.size > 0;
    indexState = { token: TOKEN, seqs: new Map(), known: new Set(), faults: new Map() };
    return out;
  }
  const seqs = await eventSeqs(db);
  const all = await heads(db);
  const summary = summaryRoots.map(dirKey);
  const top = all.filter((h) => h.parent_id === null);
  const topIds = new Set(top.map((h) => h.id));
  const next: IndexState = {
    token: TOKEN,
    seqs,
    known: new Set(full ? [] : [...prev.known].filter((id) => topIds.has(id))),
    faults: new Map(full ? [] : [...prev.faults].filter(([id]) => topIds.has(id))),
  };
  for (const h of top) {
    const moved = full || !prev.known.has(h.id) || seqs.get(h.id) !== prev.seqs.get(h.id);
    if (!moved) continue;
    if (underAny(dirKey(h.directory), summary)) continue;
    next.known.add(h.id);
    try {
      out.upserts.push(await readSession(db, h));
      next.faults.delete(h.id);
    } catch (e) {
      next.faults.set(h.id, e instanceof Error ? e.message : String(e));
    }
  }
  if (!full) out.removals = [...prev.known].filter((id) => !next.known.has(id)).sort(sortById);
  out.upserts.sort((a, b) => sortById(a.id, b.id));
  out.faults = faultList(next);
  indexState = next;
  return out;
}

/** The live side's state, kept in the Main Worker between calls. */
const live = {
  /** Whether the store existed at the first `live` call (`liveUsesProcs`); null before it. */
  installed: null as boolean | null,
  log: null as LogTail | null,
  /** Per live session: its status, what it waits for, and since when. */
  since: new Map<string, [LiveStatus, string | null, number]>(),
  /** Each live session's row as read for a session the index may not have yet, with the `seq`
   * it was read at and when. */
  rows: new Map<string, { seq: number | undefined; at: number; row: Row }>(),
};

function clearLive() {
  live.since.clear();
  live.rows.clear();
}

/** Two host reads of a process start are the same start. */
async function sameStart(a: ProcStart | null, b: ProcStart): Promise<boolean> {
  if (a === null) return true;
  if (
    (a.epoch_ms !== null || a.ticks !== null) && a.epoch_ms === b.epoch_ms && a.ticks === b.ticks
  ) return true;
  return await host.proc.sameStart(a, b);
}

/** The live opencode session processes: running now (and the same process the view saw), not
 * in the summary dir, one per wrapper chain. */
async function candidates(procs: HostProc[], summary: string[]): Promise<Proc[]> {
  const parsed = procs
    .filter((p) => p.matched)
    .map((p) => ({ p, argv: parse(p.argv ?? []) }))
    .filter((x) => x.argv !== null);
  if (parsed.length === 0) return [];
  const looked = [];
  for (let i = 0; i < parsed.length; i += LOOKUP_MAX) {
    looked.push(...await host.proc.lookup(parsed.slice(i, i + LOOKUP_MAX).map((x) => x.p.pid), {
      ancestors: false,
    }));
  }
  const found: { proc: Proc; raw: HostProc }[] = [];
  for (const [i, { p, argv }] of parsed.entries()) {
    const l = looked[i];
    if (!l?.running || l.start === null) continue;
    if (!await sameStart(p.start, l.start)) continue;
    const startMs = l.start.epoch_ms;
    if (startMs === null) continue;
    const cwd = p.cwd ? dirKey(p.cwd) : null;
    if (cwd !== null && underAny(cwd, summary)) continue;
    const d = argv!.dir;
    const dir = cwd !== null && d !== null
      ? dirKey(join(p.cwd!, d))
      : d !== null
      ? dirKey(d)
      : cwd ?? "";
    if (underAny(dir, summary)) continue;
    found.push({ proc: { pid: p.pid, start_ms: startMs, dir, argv: argv! }, raw: p });
  }
  // A launcher that runs opencode as a child with the same arguments is one session process:
  // keep the child.
  const tail = (p: HostProc) => JSON.stringify((p.argv ?? []).slice(1));
  const wrappers = new Set<number>();
  for (const { raw } of found) {
    if (found.some(({ raw: parent }) => parent.pid === raw.ppid && tail(parent) === tail(raw))) {
      wrappers.add(raw.ppid);
    }
  }
  return found.filter(({ proc }) => !wrappers.has(proc.pid)).map(({ proc }) => proc);
}

const liveStatus = (v: Verdict): LiveStatus =>
  v.state === "archived" ? "idle" : v.state;

/** The sessions shown by running opencode processes, with their status (module docs). */
async function liveSessions(procs: HostProc[], now: number, summaryRoots: string[]): Promise<LiveRow[]> {
  if (live.installed === null) {
    live.installed = (await host.roots()).some((r) => r.endsWith(`/${DB_FILE}`));
  }
  const summary = summaryRoots.map(dirKey);
  const found = await candidates(procs, summary);
  if (found.length === 0) {
    clearLive();
    return [];
  }
  const root = await dataDir();
  const db = `${root}/${DB_FILE}`;
  if (!await storeThere(db)) {
    clearLive();
    return [];
  }
  const all = await heads(db);
  const byId = new Map(all.map((h) => [h.id, h]));
  const dirs: [Head, string][] = all
    .filter((h) => h.parent_id === null)
    .map((h) => [h, dirKey(h.directory)] as [Head, string])
    .filter(([, d]) => !underAny(d, summary));
  if (live.log === null) live.log = new LogTail(`${root}/${LOG_FILE}`);
  live.log.newPoll();
  const src = { db, heads: byId, log: live.log };
  const owned = assign(found, dirs);
  const seqs = await seqsOf(db, owned.map((o) => o.session));
  const out: LiveRow[] = [];
  const since = new Map<string, [LiveStatus, string | null, number]>();
  for (const o of owned) {
    const p = found[o.proc];
    const v = await status(src, o.session, p.start_ms, now);
    if (v === null) continue;
    const st: LiveStatus = o.ambiguous ? "unknown" : liveStatus(v);
    const waitingFor = st === "waiting" ? v.waiting_for : null;
    const prior = live.since.get(o.session);
    const began = prior === undefined
      ? Math.min(v.since ?? now, now)
      : prior[0] === st && prior[1] === waitingFor
      ? prior[2]
      : now;
    since.set(o.session, [st, waitingFor, began]);
    const seq = seqs.get(o.session);
    // The host uses this row only while the index has none, which the index fixes within
    // seconds; so a session whose `seq` moves (every streamed part) is read again at most every
    // `UNINDEXED_REREAD_MS`, not on every poll.
    let had = live.rows.get(o.session);
    if (had === undefined || (had.seq !== seq && now - had.at >= UNINDEXED_REREAD_MS)) {
      // A failed read costs only this fallback (the row as last read, or none), never the
      // live row itself.
      try {
        had = { seq, at: now, row: await readSession(db, byId.get(o.session)!) };
        live.rows.set(o.session, had);
      } catch {
        // Kept as read.
      }
    }
    const row: LiveRow = {
      id: o.session,
      status: st,
      pid: p.pid,
      started: p.start_ms,
      status_since: began,
      waiting_for: waitingFor,
      ...(had === undefined ? {} : { if_unindexed: had.row }),
    };
    if (st === "error" && v.detail?.kind === "error") {
      row.error_kind = v.detail.name;
      row.api_status = u16(v.detail.status_code);
    }
    out.push(row);
  }
  live.since = since;
  for (const id of [...live.rows.keys()]) if (!since.has(id)) live.rows.delete(id);
  return out;
}

/** A session's user prompts and assistant prose (`text` parts, synthetic and blank ones
 * skipped, trimmed), oldest first. Empty without a store. */
async function prose(id: string): Promise<ProseEntry[]> {
  const db = `${await dataDir()}/${DB_FILE}`;
  if (!await storeThere(db)) return [];
  const out: ProseEntry[] = [];
  for (const { msg, parts } of await proseParts(db, id)) {
    for (const p of parts) {
      if (p.synthetic || trimWhitespace(p.text) === "") continue;
      out.push({ role: msg.user ? "user" : "assistant", text: trimWhitespace(p.text), at: msg.created });
    }
  }
  return out;
}

export default definePlugin({
  index: (scan, cursor, _liveIds, ctx) =>
    index(scan, cursor, ctx?.summaryRoots ?? []),
  live: (procs, ctx) => liveSessions(procs, ctx?.now ?? Date.now(), ctx?.summaryRoots ?? []),
  prose,
  /** `opencode -s <id>`, run in the session's directory (R1 §5: the TUI prints exactly this on
   * exit). None for an id that could pass for an option. */
  resume(session) {
    if (session.id === "" || session.id.startsWith("-") || !session.cwd) return null;
    return { args: ["-s", session.id], cwd: session.cwd };
  },
  /** Only once opencode's store exists (checked at the first `live` call): without opencode
   * this costs the engine nothing. */
  liveUsesProcs: () => live.installed ?? true,
});
