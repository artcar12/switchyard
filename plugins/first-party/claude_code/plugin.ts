// Claude Code as a plugin (SY-44.6): a port of the Rust reader
// (`crates/core/src/providers/claude_code`) that reads only through the host services. The Rust
// reader stays the one the app shows and stores; this one runs beside it as a shadow (plugin
// design §14 P5). With `capabilities_from_plugin` on (SY-44.7.1), the host asks this one for
// resume, prose, the native link, the record to archive (the host writes it) and the tags.
//
// - Index (`rows.ts`): every desktop record (`desktop.ts`, re-read only when its signature
//   changed), then the transcripts and records whose signature changed, each transcript read from
//   where its last read stopped (`transcript.ts`). The rows, scans and caches live in the Index
//   Worker's memory; the cursor only says which Worker state it belongs to, so a new Worker reads
//   everything and says `full`.
// - Shared: what `live`, `prose` and `owner` (another Worker) need from the index: the desktop
//   records (for the live join and parent links) and per row the overlay facts and transcript.
// - Live (`live.ts`): the live files whose process runs, joined with their desktop record and
//   laid over the index rows (`overlay` for the same session; a desktop transcript resumed
//   outside the app replaces the row's record fields).
// - Owner (`owner.ts`): the record's data dir, and that instance's main process.
// - Summary runs (sessions under the summary-run dir) are left out, as the Rust reader does.

import {
  definePlugin,
  type IndexContext,
  type IndexResult,
  type LiveContext,
  type LiveRow,
  type OpenVia,
  type ProseEntry,
  pyjson,
  pytext,
  type Row,
} from "switchyard:sdk";
import { host } from "switchyard:sdk";
import {
  type Cache,
  dataDirs,
  DesktopIndex,
  type DesktopFailures,
  type Kind,
  type Meta,
  readDesktopIndex,
} from "./desktop.ts";
import { cmpBytes, Listings, readAll, statAll, under } from "./files.ts";
import { type LiveCache, type LiveFailures, readLive } from "./live.ts";
import { owners } from "./owner.ts";
import {
  fileId,
  type Files,
  type IdxRow,
  joinLive,
  layOver,
  type Overlaid,
  sameSession,
  scanIndex,
} from "./rows.ts";
import { ENTRY, INTERRUPTED, textOf, type TranscriptScan, unwrapContext } from "./transcript.ts";

interface Settings {
  claudeDir: string;
  dataRoot: string;
  raw: Record<string, unknown>;
}

/** The settings, asked once per Worker (SY-44.12): the host loads a plugin's Workers again when
 * its settings change, so they can't change under a Worker. A failed ask is asked again. */
let asked: Promise<Settings> | null = null;

function settings(): Promise<Settings> {
  asked ??= host.settings().then((s) => {
    const str = (v: unknown) => (typeof v === "string" ? v.replace(/(.)\/+$/, "$1") : "");
    return { claudeDir: str(s.claude_dir), dataRoot: str(s.data_root), raw: s };
  }, (e) => {
    asked = null;
    throw e;
  });
  return asked;
}

const cmp = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** Instance tag: the data folder's name with a leading "Claude" and any "-", "_" or spaces after
 * it taken off, then its first character, upper-cased; "D" for the plain "Claude" folder. */
export function instanceTag(name: string): string {
  const rest = (name.startsWith("Claude") ? name.slice(6) : name).replace(/^[-_ ]+/, "");
  const c = [...rest][0];
  return c === undefined ? "D" : c.toUpperCase();
}

/** Account tag: the account id's first two characters, upper-cased. */
export function accountTag(id: string): string {
  return [...id].slice(0, 2).join("").toUpperCase();
}

const openVia = (k: Kind): OpenVia => (k === "code" ? "native" : k === "cowork" ? "none" : "terminal");

/** Whether a cwd is a summary run's: the summary-run dir or inside it. */
const summaryRun = (cwd: string | null, roots: string[]) =>
  !!cwd && roots.some((r) => r !== "" && under(cwd, r));

// ---------------------------------------------------------------------------------------------
// The desktop records as the index last read them, in the form both Workers use.

/** The parts of a record the live join, parent links and owner use. */
type Lite = Pick<
  Meta,
  "instance" | "account" | "kind" | "desktop_id" | "parent" | "cwd" | "title" | "archived" | "data_dir"
>;

function lite(m: Meta): Lite {
  const { instance, account, kind, desktop_id, parent, cwd, title, archived, data_dir } = m;
  return { instance, account, kind, desktop_id, parent, cwd, title, archived, data_dir };
}

/** `record_of`: the record behind a session: by its id when that record's `sessionId` is `host`,
 * else by `host`. */
function recordOf(desk: DesktopIndex, byHost: Map<string, Meta>, id: string, host: string | null) {
  const m = desk.get(id);
  if (m !== undefined && m.desktop_id === host) return m;
  return host === null ? undefined : byHost.get(host);
}

/** The id of the session that started this one: its record's `spawnedFrom.sessionId` as the id
 * of the record that has it; null when no record has it, or it names the session itself. */
function parentOf(
  desk: DesktopIndex,
  byHost: Map<string, Meta>,
  id: string,
  host: string | null,
): string | null {
  const parent = recordOf(desk, byHost, id, host)?.parent;
  if (!parent) return null;
  const cli = desk.cliOfHost(parent);
  return cli !== undefined && cli !== id ? cli : null;
}

/** The owner value of a session (its record's data dir), for any but a CLI one. */
function ownerOf(
  desk: DesktopIndex,
  byHost: Map<string, Meta>,
  kind: Kind,
  id: string,
  host: string | null,
) {
  if (kind === "cli") return undefined;
  const m = recordOf(desk, byHost, id, host);
  return m === undefined ? undefined : { data_dir: pytext.normpath(m.data_dir) };
}

/** The fields every row of a given record and kind has. */
function recordFields(
  kind: Kind,
  instance: string | null,
  account: string | null,
): Partial<Row> {
  return {
    kind,
    instance,
    account_id: account,
    instance_tag: instance === null ? null : instanceTag(instance),
    account_tag: account === null ? null : accountTag(account),
    open_via: openVia(kind),
    dormant_eligible: kind === "code",
  };
}

/** An index row as the SDK's `Row`: the host takes its title, prompts and reply as they are. */
function toRow(r: IdxRow, desk: DesktopIndex, byHost: Map<string, Meta>): Row {
  const owner = ownerOf(desk, byHost, r.kind, r.id, r.host_session_id);
  return {
    id: r.id,
    ...recordFields(r.kind, r.instance, r.account),
    project: r.project,
    // "none" without one from the cwd: the host's mentions rule may still find one.
    project_source: r.from_cwd ? "cwd" : "none",
    ...(r.mentions.length > 0 ? { mentions: r.mentions } : {}),
    cwd: r.cwd,
    branch: r.branch,
    title: r.title,
    summary: r.summary,
    needs_user: r.needs_user,
    needs_action_text: r.needs_action_text,
    first_prompt: r.first_prompt,
    last_prompt: r.last_prompt,
    last_reply: r.last_reply,
    created: r.created,
    last: r.last,
    last_message: r.last_message,
    last_prompt_at: r.last_prompt_at,
    turns: r.turns,
    archived: r.archived,
    archivable: r.record !== null,
    dormant: r.dormant,
    outcome: r.outcome,
    error_kind: r.error_kind,
    api_status: r.api_status,
    resets_at: r.resets_at,
    prs: r.prs,
    parent_id: parentOf(desk, byHost, r.id, r.host_session_id),
    host_session_id: r.host_session_id,
    ...(owner ? { owner } : {}),
    raw: true,
  };
}

// ---------------------------------------------------------------------------------------------
// Index (the Index Worker).

interface IndexState {
  files: Files;
  scans: Map<string, TranscriptScan>;
  cache: Cache;
  rows: Map<string, IdxRow>;
  desktop: DesktopIndex;
  /** The `parent_id` each row was last handed out with (a row whose parent resolves differently
   * after a scan is handed out again). */
  parents: Map<string, string | null>;
  /** The last `shared` value sent, as JSON text. */
  shared: string | null;
  faults: string[];
  /** The folders the last scan listed (`Listings`): a full scan lists every one again. */
  listings: Listings;
}

const TOKEN = crypto.randomUUID();
let indexState: IndexState | null = null;
/** Files whose read threw a reader bug (Rust's panics), skipped until they change. Kept by a
 * full scan too, as in Rust: a file that threw would throw again. */
const faults = { transcripts: new Map<string, [string, string]>(), records: new Map<string, [string, string]>() };

const fresh = (): IndexState => ({
  files: new Map(),
  scans: new Map(),
  cache: new Map(),
  rows: new Map(),
  desktop: new DesktopIndex(),
  parents: new Map(),
  shared: null,
  faults: [],
  listings: new Listings(),
});

/** What `live`, `prose` and `owner` need from the index. */
interface Shared {
  /** Each record, in index order: [cliSessionId, its parts]. */
  desk: [string, Lite][];
  /** Each row: [kind, host_session_id, error_newest, error_at, agents, agents_done_at,
   * transcript]. */
  rows: Record<string, [Kind, string | null, boolean, number | null, (number | null)[], number | null, string | null]>;
}

function shareOf(st: IndexState): Shared {
  const rows: Shared["rows"] = {};
  for (const [id, r] of st.rows) {
    rows[id] = [r.kind, r.host_session_id, r.error_newest, r.error_at, r.agents, r.agents_done_at, r.transcript];
  }
  return { desk: [...st.desktop.map].map(([cli, m]) => [cli, lite(m)]), rows };
}

async function index(scan: string, cursor: unknown, liveIds: string[], ctx: IndexContext): Promise<IndexResult> {
  try {
    return await indexOnce(scan, cursor, liveIds, ctx);
  } catch (e) {
    // An incremental scan changes the kept state in place before it builds the rows. When the
    // call fails after that, the next one starts over with a full scan (the host keeps the old
    // cursor), as the Rust reader's index job goes back to its starting files after a panic.
    indexState = null;
    throw e;
  }
}

async function indexOnce(scan: string, cursor: unknown, liveIds: string[], ctx: IndexContext): Promise<IndexResult> {
  const known = indexState !== null && typeof cursor === "object" && cursor !== null &&
    (cursor as { token?: unknown }).token === TOKEN;
  const full = scan === "full" || !known;
  // A full scan reads everything again (signatures, scans and the record cache dropped).
  const st = full || indexState === null ? fresh() : indexState;
  const set = await settings();
  const only = scan === "live" ? new Set(liveIds) : null;
  const failures: DesktopFailures = { parsed: 0, records: [], unreadable: [] };
  st.listings.begin();
  const desk = await readDesktopIndex(await dataDirs(set.raw), st.cache, failures, faults.records, st.listings);
  const found = await scanIndex(
    set.claudeDir,
    ctx.projects,
    desk,
    st.files,
    st.scans,
    faults.transcripts,
    only,
    st.listings,
  );
  st.listings.end();
  if (full) st.rows.clear();
  const changed = found.rows;
  // Summary runs: never sessions; one that had a row loses it.
  const priv = new Set([...changed].filter(([, r]) => summaryRun(r.cwd, ctx.summaryRoots)).map(([id]) => id));
  for (const id of priv) changed.delete(id);
  for (const p of [...st.scans.keys()]) if (!found.files.has("t:" + p)) st.scans.delete(p);
  // Rows whose files are gone are removed, and rows whose transcript, read again, no longer
  // makes one.
  const present = new Set([...found.files.keys()].map(fileId));
  const dropped = new Set(found.dropped);
  const removed = [...st.rows.keys()]
    .filter((id) => (!present.has(id) || dropped.has(id) || priv.has(id)) && !changed.has(id))
    .sort(cmp);
  for (const id of removed) st.rows.delete(id);
  const changedIds = [...changed.keys()].sort(cmp);
  for (const [id, r] of changed) st.rows.set(id, r);
  st.files = found.files;
  st.desktop = desk;
  // As the Rust reader's `index_faults`: only files whose read threw a reader bug. Passing read
  // failures (a record half written, a dir that can't be listed) keep what the index had and
  // aren't faults.
  st.faults = [...faults.transcripts, ...faults.records]
    .sort(([a], [b]) => cmpBytes(a, b))
    .map(([p, [, m]]) => `${p}: panicked: ${m}`);
  const byHost = desk.byHost();
  let ids: string[];
  const removals: string[] = [];
  if (full) {
    ids = [...st.rows.keys()].sort(cmp);
  } else {
    for (const id of removed) st.parents.delete(id);
    const relinked = [...st.rows]
      .filter(([id, r]) =>
        !changed.has(id) &&
        (st.parents.get(id) ?? null) !== parentOf(desk, byHost, id, r.host_session_id)
      )
      .map(([id]) => id)
      .sort(cmp);
    ids = [...changedIds, ...relinked];
    removals.push(...removed);
  }
  const upserts = ids.map((id) => toRow(st.rows.get(id)!, desk, byHost));
  for (const r of upserts) st.parents.set(r.id, r.parent_id ?? null);
  indexState = st;
  const out: IndexResult = { full, upserts, removals, cursor: { token: TOKEN }, faults: st.faults };
  const shared = JSON.stringify(shareOf(st));
  if (shared !== st.shared) {
    st.shared = shared;
    out.shared = JSON.parse(shared);
  }
  return out;
}

// ---------------------------------------------------------------------------------------------
// Live, prose and owner (the Main Worker).

const live = {
  cache: new Map() as LiveCache,
  /** `shared` as last parsed, and what it was parsed from. */
  from: undefined as unknown,
  desk: new DesktopIndex(),
  byHost: new Map<string, Meta>(),
  rows: new Map<string, Overlaid & { transcript: string | null }>(),
};

/** The index's shared state, parsed once per value. */
function sync(shared: unknown) {
  if (shared === live.from) return;
  live.from = shared;
  live.desk = new DesktopIndex();
  live.rows = new Map();
  const s = shared as Partial<Shared> | null;
  for (const [cli, m] of s?.desk ?? []) live.desk.insert(cli, m as Meta);
  for (const [id, r] of Object.entries(s?.rows ?? {})) {
    const [kind, host, error_newest, error_at, agents, agents_done_at, transcript] = r;
    live.rows.set(id, { kind, host, error_newest, error_at, agents, agents_done_at, transcript });
  }
  live.byHost = live.desk.byHost();
}

async function liveSessions(ctx: LiveContext): Promise<LiveRow[]> {
  sync(ctx.shared);
  const set = await settings();
  const failures: LiveFailures = { files: [], skipped: [], unreadable: [] };
  const lives = await readLive(`${set.claudeDir}/sessions`, live.cache, failures);
  const joined = joinLive(lives, live.byHost, ctx.projects)
    .filter((j) => !summaryRun(j.lv.cwd, ctx.summaryRoots));
  const { desk, byHost } = live;
  return joined.map((j): LiveRow => {
    const lv = j.lv;
    const idx = live.rows.get(lv.id);
    if (idx !== undefined && sameSession(idx.kind, idx.host, lv.host_session_id)) {
      return { id: lv.id, ...layOver(idx, lv, j.title), raw: true };
    }
    const owner = ownerOf(desk, byHost, j.kind, lv.id, lv.host_session_id);
    const own: LiveRow = {
      id: lv.id,
      status: lv.status,
      ...recordFields(j.kind, j.instance, j.account),
      host_session_id: lv.host_session_id,
      project: j.project,
      archived: j.archived,
      archivable: false,
      prs: [],
      parent_id: parentOf(desk, byHost, lv.id, lv.host_session_id),
      ...(owner ? { owner } : {}),
      raw: true,
    };
    if (idx !== undefined) {
      // A desktop transcript resumed outside the app: the transcript's facts, this process's
      // record fields.
      return { ...own, ...layOver(idx, lv, j.title), overlay: false };
    }
    // No index row: the live row itself.
    return {
      ...own,
      ...layOver(null, lv, null),
      cwd: lv.cwd,
      title: j.title,
      turns: 0,
      outcome: "ok",
    };
  });
}

/** `find_transcript`: the first `<id>.jsonl` file in a folder under `<projects>`, the folders in byte
 * order, hidden ones too (Rust lists them with `read_dir`, not a glob); null when there's none or
 * the folder can't be listed. */
async function findTranscript(claudeDir: string, id: string): Promise<string | null> {
  if (id === "" || id.includes("/") || id === "." || id === "..") return null;
  const projects = `${claudeDir}/projects`;
  let entries;
  try {
    entries = await host.fs.list(projects);
  } catch {
    return null;
  }
  // A name with U+FFFD isn't the folder's real name: it can't be read by it.
  const dirs = entries.map((e) => e.name).filter((n) => !n.includes("\uFFFD")).sort(cmpBytes)
    .map((n) => `${projects}/${n}`);
  const all = await statAll(dirs.map((d) => `${d}/${id}.jsonl`));
  const i = all.findIndex((s) => !("error" in s) && s.kind === "file");
  return i < 0 ? null : `${dirs[i]}/${id}.jsonl`;
}

const lossy = new TextDecoder("utf-8", { ignoreBOM: true });

/** ccsessiond `prose` over the session's transcript: user prompts and assistant prose, without
 * tool calls, results, thinking, command or system entries, or API error notices. */
async function prose(id: string, shared: unknown): Promise<ProseEntry[]> {
  sync(shared);
  const set = await settings();
  // The indexed transcript is read as the Rust reader's `prose` reads it (`prose_at`): a read
  // error, a missing file included, is the call's error. A served call then falls back to
  // `ProseSource::read_tail`, which reads a missing file as no turns, so the user sees Rust's
  // answer either way. One the index doesn't know yet is looked for under `projects`, as
  // `read_tail` does, and none found has no turns. Without the index's state (a context it
  // hasn't reached yet; the host hands `serve` what the index shared, and serves prose only once
  // the index has answered), a transcript the search doesn't find (a Cowork one) is an error
  // too: the fallback knows where it is.
  const path = live.rows.get(id)?.transcript ?? await findTranscript(set.claudeDir, id);
  if (!path) {
    if (shared == null) throw new Error("no transcript found without the index's state");
    return [];
  }
  const bytes = await readAll(path);
  const out: ProseEntry[] = [];
  let start = 0;
  while (start < bytes.length) {
    let nl = bytes.indexOf(0x0a, start);
    if (nl < 0) nl = bytes.length;
    let chunk = lossy.decode(bytes.subarray(start, nl));
    start = nl + 1;
    // Python's text mode: universal newlines, so a lone `\r` also ends a line.
    if (chunk.endsWith("\r")) chunk = chunk.slice(0, -1);
    for (const line of chunk.split("\r")) {
      const e = proseEntry(line);
      if (e !== null) out.push(e);
    }
  }
  return out;
}

function proseEntry(line: string): ProseEntry | null {
  const e = pyjson.tryLoads(line, ENTRY);
  if (
    e === undefined || !pyjson.isObj(e) || pyjson.getTruthy(e, "isSidechain") ||
    pyjson.getTruthy(e, "isMeta") || pyjson.getTruthy(e, "isApiErrorMessage")
  ) return null;
  const t = pyjson.getStr(e, "type");
  if (t !== "user" && t !== "assistant") return null;
  const m = pyjson.get(e, "message");
  let txt = pytext.strip(textOf(pyjson.get(pyjson.isObj(m) ? m : undefined, "content")));
  if (t === "user") txt = unwrapContext(txt);
  if (txt === "" || (t === "user" && (txt.startsWith("<") || txt.startsWith(INTERRUPTED)))) return null;
  return { role: t, text: txt, at: pytext.isoMsJson(pyjson.get(e, "timestamp")) ?? null };
}

/** The records as the serve Worker last read them, for `archive`: that Worker has no index. */
const archiveCache: Cache = new Map();

/** The desktop record `session` is archived through, as the Rust reader's `record`: the one
 * whose `cliSessionId` is the session's id, and its `isArchived` flag. */
async function archiveTarget(session: Row): Promise<{ file: string; key: string } | null> {
  const set = await settings();
  const failures: DesktopFailures = { parsed: 0, records: [], unreadable: [] };
  const desk = await readDesktopIndex(await dataDirs(set.raw), archiveCache, failures, new Map());
  const m = desk.get(session.id);
  if (m) return { file: m.path, key: "isArchived" };
  // A record that couldn't be read may be this session's: a failure, so the host falls back,
  // not "no record".
  if (failures.records.length > 0 || failures.unreadable.length > 0) {
    throw new Error("the desktop records couldn't all be read");
  }
  return null;
}

export default definePlugin({
  index: (scan, cursor, liveIds, ctx) => index(scan, cursor, liveIds ?? [], ctx),
  live: (_procs, ctx) => liveSessions(ctx),
  prose: (id, ctx) => prose(id, ctx?.shared ?? null),
  /** `claude --resume <id>` for a CLI session (desktop ones open in their instance). None for an
   * id that could pass for an option. */
  resume(session) {
    if (session.kind !== "cli" || session.id === "" || session.id.startsWith("-")) return null;
    return { args: ["--resume", session.id] };
  },
  openNative(session) {
    if (session.kind !== "code" || !session.host_session_id) return null;
    return { link: `claude://claude.ai/epitaxy/${session.host_session_id}` };
  },
  archive: (session) => archiveTarget(session),
  tags({ instances, accounts }) {
    return {
      instances: Object.fromEntries(instances.map((n) => [n, instanceTag(n)])),
      accounts: Object.fromEntries(accounts.map((a) => [a, accountTag(a)])),
    };
  },
  async owner(sessions, procs, ctx) {
    const set = await settings();
    return await owners(sessions, procs, set.dataRoot, ctx.home);
  },
  /** Live sessions come from the live files; the process table is read only for owners. */
  liveUsesProcs: false,
});

