// Session rows (ccsession `attribute_project`, `build_session`, `scan_index`, `join_live`,
// `_lay_over`, `_same_session`): a port of `crates/core/src/providers/claude_code/rows.rs`. The
// mentions half of `attribute_project` is the host's (it can see whether a repo folder exists);
// a row with no project from its cwd carries its mentions.

import { host, HostError, type LiveStatus, type Pr, type Projects, projectOf, pytext } from "switchyard:sdk";
import type { DesktopIndex, Kind, Meta } from "./desktop.ts";
import { absent, concat, glob1, globDirs, type Listings, mtimeSecs, READ_CHUNK, statAll } from "./files.ts";
import type { LiveFile } from "./live.ts";
import { bareFacts, type Facts, feedBytes, TranscriptScan } from "./transcript.ts";

/** The host's clip lengths (`TITLE_CLIP`, `PROMPT_CLIP`). */
export const TITLE_CLIP = 120;
export const PROMPT_CLIP = 280;

/** One session row, as ccsession's reader builds it, with the private fields the live overlay
 * and the actions need. */
export interface IdxRow {
  id: string;
  instance: string | null;
  account: string | null;
  kind: Kind;
  project: string | null;
  /** "cwd" when the cwd gave the project; null when the host attributes it from `mentions`. */
  from_cwd: boolean;
  mentions: [string, number][];
  cwd: string | null;
  branch: string | null;
  title: string | null;
  summary: string | null;
  needs_user: boolean | null;
  needs_action_text: string | null;
  first_prompt: string;
  last_prompt: string;
  last_reply: string;
  created: number | null;
  last: number | null;
  last_message: number | null;
  last_prompt_at: number | null;
  turns: number;
  archived: boolean;
  prs: Pr[];
  host_session_id: string | null;
  owner_dir: string | null;
  dormant: boolean;
  outcome: "ok" | "error" | "interrupted";
  error_kind: string | null;
  api_status: number | null;
  resets_at: number | null;
  error_newest: boolean;
  error_at: number | null;
  agents: (number | null)[];
  agents_done_at: number | null;
  transcript: string | null;
  record: string | null;
}

/** `a or b` for optional strings: `a` when non-empty, else `b` as it is. */
export function orText(a: string | null | undefined, b: string | null | undefined): string | null {
  return a ? a : b ?? null;
}

/** `a or b` for optional numbers (0 is false). */
function orNum(a: number | null, b: number | null): number | null {
  if (a !== null && a !== 0) return a;
  return b !== null && b !== 0 ? b : null;
}

const U32_MAX = 4294967295;
const turnsOf = (t: number) => Math.min(Math.max(t, 0), U32_MAX);

/** ccsession `build_session`: one index row from a transcript scan and its desktop record. */
export function buildSession(scan: Facts, m: Meta | undefined, projects: Projects): IdxRow {
  const cwd = orText(m?.cwd, scan.cwd);
  const project = projectOf(cwd, projects);
  const title = orText(m?.title, scan.title);
  const err = scan.error;
  const turns = scan.turns !== 0 ? scan.turns : m?.turns != null ? turnsOf(m.turns) : 0;
  const lasts = [m?.last ?? null, scan.last].filter((v): v is number => v !== null && v !== 0);
  return {
    id: scan.id,
    instance: m?.instance ?? null,
    account: m?.account ?? null,
    kind: m?.kind ?? "cli",
    project,
    from_cwd: project !== null,
    mentions: project === null ? scan.mentions : [],
    cwd,
    branch: orText(scan.branch, m?.last_branch),
    title: title ? pytext.clip(title, TITLE_CLIP) : null,
    summary: m?.summary ?? null,
    needs_user: m?.needs_user ?? null,
    needs_action_text: m?.needs_action_text ?? null,
    first_prompt: pytext.clip(orText(scan.first_prompt, m?.initial), PROMPT_CLIP),
    last_prompt: pytext.clip(scan.last_prompt, PROMPT_CLIP),
    last_reply: pytext.clip(scan.last_reply, PROMPT_CLIP),
    created: orNum(m?.created ?? null, scan.created),
    last: lasts.length ? Math.max(...lasts) : null,
    last_message: scan.last_message !== 0 ? scan.last_message : null,
    last_prompt_at: scan.last_prompt_at !== 0 ? scan.last_prompt_at : null,
    turns,
    archived: m?.archived ?? false,
    prs: m?.prs ?? [],
    host_session_id: m?.desktop_id ?? null,
    owner_dir: m?.data_dir ? m.data_dir : null,
    dormant: m !== undefined,
    outcome: scan.outcome,
    error_kind: err?.kind ?? null,
    api_status: err?.api_status ?? null,
    resets_at: err?.resets_at ?? null,
    error_newest: scan.error_newest,
    error_at: err?.at ?? null,
    agents: scan.agents,
    agents_done_at: scan.agents_done_at,
    transcript: scan.path,
    record: m?.path ?? null,
  };
}

/** A file the index stands on: a transcript by path (`t:`), a record alone by session id
 * (`d:`), with its signature as text. */
export type Files = Map<string, string>;

export const fileId = (key: string) => key.startsWith("t:") ? pytext.stem(key.slice(2)) : key.slice(2);

/** What one index scan found. */
export interface ScanResult {
  rows: Map<string, IdxRow>;
  files: Files;
  dropped: string[];
  transcripts: number;
  scanned: number;
  unreadable: string[];
}

/** `<claude_dir>/projects/*\/*.jsonl`, then each Cowork record's own
 * `<record dir>/.claude/projects/*\/*.jsonl`. */
async function transcriptPaths(
  claudeDir: string,
  desktop: DesktopIndex,
  failed: string[],
  ls: Listings | undefined,
): Promise<string[]> {
  const jsonl = async (root: string) => {
    const out: string[] = [];
    for (const d of await globDirs(root, "", "", failed, ls)) {
      out.push(...await glob1(d.path, "", ".jsonl", false, failed, ls, d.st));
    }
    return out;
  };
  const out = await jsonl(`${claudeDir}/projects`);
  for (const m of desktop.map.values()) {
    if (m.cowork_dir !== null) out.push(...await jsonl(`${m.cowork_dir}/.claude/projects`));
  }
  return out;
}

/** Read a transcript from where its scan stopped to its end; a partial last line waits. */
async function readTranscript(ts: TranscriptScan): Promise<void> {
  let carry: Uint8Array = new Uint8Array(0);
  for (;;) {
    const r = await host.fs.read(ts.path, { offset: ts.offset + carry.length, max: READ_CHUNK });
    const bytes = carry.length ? concat([carry, r.bytes]) : r.bytes;
    const used = feedBytes(ts, bytes);
    carry = bytes.subarray(used);
    if (!r.truncated || r.bytes.length === 0) return;
  }
}

/** Transcripts whose read threw something other than a host error (a reader bug, Rust's
 * panic): the signature they had then and the message. */
export type Faults = Map<string, [string, string]>;

/** ccsession `scan_index` with `files` and `scans` kept between calls: rows for every transcript
 * or record whose signature changed since `files`. `only` (session ids) skips every other
 * transcript. A transcript under a dir that can't be listed, or one that can't be stat'ed or
 * read, keeps its previous signature (and so its row and scan state). */
export async function scanIndex(
  claudeDir: string,
  projects: Projects,
  desktop: DesktopIndex,
  files: Files,
  scans: Map<string, TranscriptScan>,
  faults: Faults,
  only: Set<string> | null,
  ls?: Listings,
): Promise<ScanResult> {
  const out: ScanResult = {
    rows: new Map(),
    files: new Map(),
    dropped: [],
    transcripts: 0,
    scanned: 0,
    unreadable: [],
  };
  const have = new Set<string>();
  const failed: string[] = [];
  // Faulted transcripts this scan skipped or saw throw.
  const faulted = new Set<string>();
  const skipped = (p: string) => only !== null && !only.has(pytext.stem(p));
  const paths = (await transcriptPaths(claudeDir, desktop, failed, ls)).filter((p) => !skipped(p));
  const stats = await statAll(paths);
  for (const [i, p] of paths.entries()) {
    out.transcripts += 1;
    const sid = pytext.stem(p);
    const key = "t:" + p;
    const keep = () => {
      const old = files.get(key);
      if (old !== undefined) {
        out.files.set(key, old);
        have.add(sid);
      }
    };
    const st = stats[i];
    if ("error" in st) {
      if (st.error !== "not_found" && st.error !== "outside") {
        out.unreadable.push(p);
        keep();
      }
      continue;
    }
    if (st.kind !== "file") continue;
    have.add(sid);
    const meta = desktop.get(sid);
    const sig = `${mtimeSecs(st.mtime_ns)}:${st.size}:${meta?.mtime ?? "0"}`;
    if (files.get(key) === sig) {
      out.files.set(key, sig);
      continue;
    }
    if (faults.get(p)?.[0] === sig) {
      // Its read threw at this signature: as it was, until it changes.
      faulted.add(p);
      have.delete(sid);
      keep();
      continue;
    }
    const prev = scans.get(p);
    const resume = prev !== undefined && !prev.stale(st.ino, st.size);
    const ts = resume ? prev : new TranscriptScan(p, projects.root);
    let row: IdxRow | null;
    try {
      ts.ino = st.ino;
      await readTranscript(ts);
      const facts = ts.facts();
      row = facts.turns !== 0 || meta !== undefined ? buildSession(facts, meta, projects) : null;
    } catch (e) {
      if (!(e instanceof HostError)) {
        // A bug in the reader (Rust's panic): the scan state is dropped, so the next read starts
        // over, and the file is skipped until its signature changes.
        scans.delete(p);
        faults.set(p, [sig, e instanceof Error ? e.message : String(e)]);
        faulted.add(p);
        have.delete(sid);
        keep();
        continue;
      }
      // Lines read before the error stay read (a resumed scan keeps its place); a replaced scan
      // stays until the new one has read the file.
      if (absent(e)) {
        have.delete(sid);
      } else {
        out.unreadable.push(p);
        keep();
      }
      continue;
    }
    scans.set(p, ts);
    out.files.set(key, sig);
    out.scanned += 1;
    if (row !== null) out.rows.set(sid, row);
    else out.dropped.push(sid);
  }
  // Transcripts under a dir that couldn't be listed: as they were.
  const inFailed = (p: string) => failed.some((d) => p.startsWith(d.endsWith("/") ? d : d + "/"));
  for (const p of [...faults.keys()]) {
    if (!faulted.has(p) && !skipped(p) && !inFailed(p)) faults.delete(p);
  }
  for (const [key, sig] of files) {
    if (!key.startsWith("t:")) continue;
    const p = key.slice(2);
    if (!out.files.has(key) && !skipped(p) && inFailed(p)) {
      out.files.set(key, sig);
      have.add(pytext.stem(p));
    }
  }
  out.unreadable.push(...failed);
  // Desktop records whose transcript is gone still get a row (title, dates, summary).
  for (const [cli, meta] of desktop.map) {
    if (have.has(cli)) continue;
    const key = "d:" + cli;
    const sig = meta.mtime;
    out.files.set(key, sig);
    if (files.get(key) === sig) continue;
    const turns = meta.turns !== null && meta.turns !== 0 ? turnsOf(meta.turns) : 0;
    out.rows.set(cli, buildSession(bareFacts(cli, turns), meta, projects));
  }
  return out;
}

/** ccsession `join_live`: a live row per live file, with the desktop record its
 * `hostSessionId` names and the project. */
export interface Joined {
  lv: LiveFile;
  meta: Meta | undefined;
  instance: string | null;
  account: string | null;
  kind: Kind;
  project: string | null;
  title: string | null;
  archived: boolean;
  owner_dir: string | null;
}

export function joinLive(live: LiveFile[], byHost: Map<string, Meta>, projects: Projects): Joined[] {
  return live.map((lv) => {
    const m = lv.host_session_id !== null ? byHost.get(lv.host_session_id) : undefined;
    return {
      lv,
      meta: m,
      instance: m?.instance ?? null,
      account: m?.account ?? null,
      kind: m?.kind ?? "cli",
      project: projectOf(orText(m?.cwd, lv.cwd), projects),
      title: orText(m?.title, lv.title),
      archived: m?.archived ?? false,
      owner_dir: m?.data_dir ? m.data_dir : null,
    };
  });
}

/** What the overlay reads from an index row (`shared` carries it to the live context). */
export interface Overlaid {
  kind: Kind;
  host: string | null;
  error_newest: boolean;
  error_at: number | null;
  agents: (number | null)[];
  agents_done_at: number | null;
}

/** The live fields `_lay_over` puts on a row. */
export interface Laid {
  status: LiveStatus;
  status_since: number | null;
  waiting_for: string | null;
  pid: number;
  started: number | null;
  entrypoint: string | null;
  title?: string;
  dormant: false;
}

/** ccsession `_lay_over`: the live status on a row. A newest-entry API error is status error from
 * that entry; idle with a subagent or background shell this process launched still running is
 * busy from the earliest such launch; after the last one finishes, idle from then. */
export function layOver(row: Overlaid | null, lv: LiveFile, title: string | null): Laid {
  const out: Laid = {
    status: lv.status,
    status_since: lv.status_since,
    waiting_for: lv.waiting_for,
    pid: lv.pid,
    started: lv.started,
    entrypoint: lv.entrypoint,
    dormant: false,
  };
  if (title) out.title = title;
  if (row === null) return out;
  if (row.error_newest) {
    out.status = "error";
    out.status_since = row.error_at !== null && row.error_at !== 0 ? row.error_at : lv.status_since;
    out.waiting_for = null;
  } else if (lv.status === "idle" && lv.started !== null && lv.started !== 0) {
    const floor = lv.started - 1000;
    const running = row.agents.filter((ms): ms is number => ms !== null && ms !== 0 && ms >= floor);
    if (running.length > 0) {
      out.status = "busy";
      out.status_since = Math.min(...running);
    } else if (
      row.agents_done_at !== null && row.agents_done_at !== 0 &&
      row.agents_done_at > (lv.status_since ?? 0)
    ) {
      out.status_since = row.agents_done_at;
    }
  }
  return out;
}

/** ccsession `_same_session`: a live process is the index row's session unless the row is a
 * desktop record the process isn't running under. */
export function sameSession(kind: Kind, rowHost: string | null, liveHost: string | null): boolean {
  return kind === "cli" || rowHost === liveHost;
}
