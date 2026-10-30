// The dashboard views' pure logic, kept apart from the components so it can be tested without a
// DOM: the Needs-you strip, the live list's idle cutoff, project sorting, the project timeline and
// the drawer's merge of what it has for a session.
import type {
  AnySession, ItemSession, LiveResponse, LiveRow, OpenItem, Project, ProseTurn, RowStatus, SessionDetail, SessionLink, SessionRow, SummaryStatus,
  Topic,
} from '../api';
import { ago, dayLabel, toMs } from '../format';
import { providerName } from '../registry';

// ---- Needs you: live sessions waiting or in error, and each summarised project's open items.

/** One project's open items: decisions first, then as the summary listed them. `since` is the
 *  oldest dated item's; `top` is the item the row shows. */
export interface ProjectNeed { key: string; items: OpenItem[]; decisions: number; top: OpenItem }

export type Need =
  | { kind: 'wait'; since: number | null; s: LiveRow }
  | { kind: 'err'; since: number | null; s: LiveRow }
  | { kind: 'project'; since: number | null; p: ProjectNeed };

/** Open items grouped by project, in the order the projects first appear. */
export function projectNeeds(items: OpenItem[]): ProjectNeed[] {
  const by = new Map<string, OpenItem[]>();
  for (const it of items) {
    const l = by.get(it.project_key);
    if (l) l.push(it);
    else by.set(it.project_key, [it]);
  }
  return [...by].map(([key, list]) => {
    const dec = list.filter((i) => i.kind === 'decision');
    const items = [...dec, ...list.filter((i) => i.kind !== 'decision')];
    return { key, items, decisions: dec.length, top: items[0] };
  });
}

/** The oldest dated item's time, else null. */
function oldest(items: OpenItem[]): number | null {
  const ts = items.map((i) => toMs(i.since)).filter((t): t is number => t != null);
  return ts.length ? Math.min(...ts) : null;
}

/** Waiting and errored live sessions (stale ones left out: their status may be gone), then one
 *  row per project with open items. Longest wait first; rows with no date go last, projects with
 *  a decision ahead of the rest. */
export function needs(d: LiveResponse): Need[] {
  const out: Need[] = [];
  for (const s of d.sessions) {
    if (s.stale) continue;
    const since = s.status_since ?? s.last ?? null;
    if (s.status === 'waiting') out.push({ kind: 'wait', since, s });
    else if (s.status === 'error') out.push({ kind: 'err', since, s });
  }
  for (const p of projectNeeds(d.open_items)) out.push({ kind: 'project', since: oldest(p.items), p });
  const rank = (n: Need) => (n.kind === 'project' ? (n.p.decisions ? 1 : 2) : 0);
  return out.sort((a, b) => {
    if (a.since != null && b.since != null) return a.since - b.since;
    if (a.since != null) return -1;
    if (b.since != null) return 1;
    return rank(a) - rank(b);
  });
}

/** What the drawer opens for an item: its newest session, or null when it names none. */
export function itemSession(it: { sessions?: ItemSession[] | null }): AnySession | null {
  const s = it.sessions?.[0];
  return s ? { id: s.id, provider: s.provider } : null;
}

/** When a session was last used: its last message, else (none yet) its newest entry. Opening a
 *  session moves neither (SY-39). */
export function lastUsed(s: { last?: number | null; last_message?: number | null }): number | null {
  return s.last_message ?? s.last ?? null;
}

// ---- Live sessions: idle ones quiet for longer than the Live status setting drop off.

/** Whether an idle session has been quiet for longer than `hideIdleS` seconds (since its last
 *  message, else since its status began, else its last activity). Pinned and held (SY-42) sessions
 *  and sessions in any other status stay. */
export function idleHidden(s: LiveRow, now: number, hideIdleS: number | null | undefined): boolean {
  if (s.status !== 'idle' || !hideIdleS || s.meta?.pinned || s.meta?.held_at != null) return false;
  const since = s.last_message ?? s.status_since ?? s.last;
  return since != null && now - since > hideIdleS * 1000;
}

/** The live sessions the dashboard shows, and how many idle ones it left out. */
export function shownLive(sessions: LiveRow[], now: number, hideIdleS: number | null | undefined): { shown: LiveRow[]; hidden: number } {
  const shown = sessions.filter((s) => !idleHidden(s, now, hideIdleS));
  return { shown, hidden: sessions.length - shown.length };
}

// ---- Projects list.

export type ProjectSort = 'recent' | 'name' | 'sessions';

/** Which projects a tooling filter keeps: all, only tooling, or none of it. */
export type ToolingFilter = 'all' | 'only' | 'none';

/** Whether a row passes a tooling filter. */
export function toolingKept(tooling: boolean | null | undefined, f: ToolingFilter | undefined): boolean {
  return !f || f === 'all' || (f === 'only') === !!tooling;
}

/** One class's projects, done ones only when asked, only `tag` when given, tooling as `tooling`
 *  says; pinned first, then by `sort` (most recent, name, or most sessions), ties by name. */
export function projectList(
  all: Project[], cls: string, opts: { sort: ProjectSort; tag?: string; showDone?: boolean; tooling?: ToolingFilter },
): Project[] {
  const name = (p: Project) => (p.project || p.key).toLowerCase();
  return all
    .filter((p) => p.class === cls && (opts.showDone || !p.meta?.done) && (!opts.tag || !!p.meta?.tags.includes(opts.tag))
      && toolingKept(p.tooling, opts.tooling))
    .sort((a, b) => {
      const pa = a.meta?.pinned ? 0 : 1, pb = b.meta?.pinned ? 0 : 1;
      if (pa !== pb) return pa - pb;
      let d = 0;
      if (opts.sort === 'sessions') d = b.sessions - a.sessions;
      else if (opts.sort === 'recent') d = (b.last ?? 0) - (a.last ?? 0);
      return d || name(a).localeCompare(name(b));
    });
}

// ---- Project page: sessions over time.

/** The sessions grouped by day of last use (`lastUsed`), in the order given (newest first from the
 *  api); sessions with no date go under "No date". */
export function timeline(sessions: SessionRow[], now = Date.now()): [string, SessionRow[]][] {
  const days: [string, SessionRow[]][] = [];
  for (const s of sessions) {
    const at = lastUsed(s);
    const label = at ? dayLabel(at, now) : 'No date';
    const found = days.find(([l]) => l === label);
    if (found) found[1].push(s);
    else days.push([label, [s]]);
  }
  return days;
}

/** Branches by how many sessions used them, most first (ties by name), at most `max`. */
export function branchCounts(sessions: SessionRow[], max = 12): [string, number][] {
  const n = new Map<string, number>();
  for (const s of sessions) if (s.branch) n.set(s.branch, (n.get(s.branch) || 0) + 1);
  return [...n.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, max);
}

// ---- Session drawer.

/** What the drawer shows for a session: the row it was opened with, the detail fetched for it
 *  (when it is this session's), and the live row on top; and its status pill. */
export function drawerView(base: AnySession, detail: SessionDetail | null, live: LiveRow | undefined): { s: AnySession; status: RowStatus } {
  const full = isFor(detail, base) ? detail.session : null;
  const s: AnySession = { ...base, ...(full || {}), ...(live || {}) };
  // The fetched meta is newer than the row's, the live row's included.
  if (full) s.meta = full.meta;
  const status: RowStatus = live ? (live.stale ? 'stale' : live.status) : (full?.status ?? 'ended');
  return { s, status };
}

/** When the drawer fetches the session again: when it opens, and when its own row moves (new
 *  activity, another status, more turns, or it ends). Not on every data bump: each fetch reads the
 *  session's turns from its provider. A live session's row is its live row; another's is the row
 *  last fetched for it (`row`), which a data bump refreshes without its turns. */
export function detailKey(
  id: string, provider: string | null | undefined, live: LiveRow | undefined,
  row?: { last?: number | null; turns?: number | null } | null,
): string {
  const at = live
    ? ['live', live.last, live.status, live.status_since, live.turns]
    : ['ended', row?.last, row?.turns];
  return [provider ?? '', id, at.map((x) => x ?? '').join('|')].join('\n');
}

/** Whether a fetched detail is the session the drawer shows (same id, and provider when known). */
export function isFor(detail: SessionDetail | null, base: AnySession): detail is SessionDetail {
  return !!detail && detail.session.id === base.id && (!base.provider || detail.session.provider === base.provider);
}

/** A detail fetched without its turns (meta, the project's flip) laid over the one held, keeping
 *  the held turns; nothing held for that session yet: nothing to lay it over. */
export function withRowOf(held: SessionDetail | null, fresh: SessionDetail): SessionDetail | null {
  if (!held || held.session.id !== fresh.session.id || held.session.provider !== fresh.session.provider) return held;
  return { ...fresh, prose: held.prose, prose_omitted: held.prose_omitted, prose_error: held.prose_error };
}

/** Whether the drawer shows a live error line: the session is in error now and its outcome
 *  (which says error and the same details) doesn't already. */
export function showsLiveError(status: RowStatus, s: AnySession): boolean {
  return status === 'error' && s.outcome !== 'error';
}

/** "3 earlier turns not shown" and the like; null when every turn is shown. */
export function omittedNote(n: number): string | null {
  if (n <= 0) return null;
  return `${n.toLocaleString()} earlier turn${n === 1 ? '' : 's'} not shown`;
}

/** Turns grouped into runs by the same role, so consecutive replies read as one block. */
export function turnRuns(turns: ProseTurn[]): ProseTurn[][] {
  const runs: ProseTurn[][] = [];
  for (const t of turns) {
    const last = runs[runs.length - 1];
    if (last && last[0].role === t.role) last.push(t);
    else runs.push([t]);
  }
  return runs;
}

// ---- Project summary: the switch, a run in progress, the last failure (spec §5 phase 7).

/** How often the project page asks again while a summary run is in progress. The run's end also
 *  sends `changed`, so this is the fallback. */
export const SUMMARY_POLL_MS = 2500;

export interface SummaryView {
  /** The line beside the Summary heading. */
  line: string;
  /** Re-run can be clicked: summaries on and no run in progress. */
  canRun: boolean;
  /** The last run's failure for people, with its code; null when the last run worked. */
  failure: string | null;
}

export function summaryView(s: SummaryStatus, topic: Topic | null, now = Date.now()): SummaryView {
  let line: string;
  if (s.running) {
    const secs = s.started ? Math.max(0, Math.round((now - s.started) / 1000)) : 0;
    line = `running for ${secs} s`;
  } else if (topic) {
    const by = [topic.provider ? providerName(topic.provider) : null, topic.model].filter(Boolean);
    line = `summarised ${ago(topic.updated, now)}${by.length ? ' · ' + by.join(' · ') : ''}`;
  } else {
    line = s.enabled ? 'no summary yet' : 'summaries off';
  }
  return {
    line,
    canRun: s.enabled && !s.running,
    failure: s.failure ? `${s.failure.error} (${s.failure.code}, ${ago(s.failure.at, now)})` : null,
  };
}

/** A refused summary request (Re-run or the switch), for people: the message with its code, as
 *  run failures show it. `code` is null when the body has none (a transport error). */
export function refusal(e: unknown): { code: string | null; text: string } {
  const body = e && typeof e === 'object' && 'body' in e ? (e as { body?: unknown }).body : undefined;
  const raw = body && typeof body === 'object' ? (body as { code?: unknown }).code : undefined;
  const code = typeof raw === 'string' && raw ? raw : null;
  const msg = e instanceof Error ? e.message : String(e);
  return { code, text: code ? `${msg} (${code})` : msg };
}

// ---- Linked sessions (SY-45)

/** The drawer's links: the session that started this one (the live row's, else the fetched
 *  detail's), whether it has one the snapshot lacks (`missing`, known once the detail is in), and
 *  the sessions it started. */
export function drawerLinks(s: AnySession, detail: SessionDetail | null): { parent: SessionLink | null; missing: boolean; children: SessionLink[] } {
  const parent = s.parent ?? detail?.parent ?? null;
  return { parent, missing: !parent && !!s.parent_id && !!detail, children: detail?.children ?? [] };
}
