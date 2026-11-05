// Dev-only transport for a plain browser (`npm run dev`): a made-up machine with live sessions in
// every status, dormant desktop sessions, pins and an archived session, so the panel and the
// dashboard's live views, project pages and session drawer (with a made-up conversation) have
// something to draw. All names and text are invented. `?mock=empty`
// gives the empty snapshot instead, so every page shows its empty state.
// Writes (settings, pins, archive, the summary switch) are kept in memory for the tab's lifetime and announced with a
// `changed` event; nothing is sent anywhere. In the console, `__mock.set(id, status)` changes a
// session's status, `__mock.sessions()` lists the ids, and `__mock.changePlugin(id)` gives a
// plugin a new hash, as a changed folder does.
import type {
  Facets, LiveResponse, LiveRow, LiveStatus, Meta, MetaRequest, MetaResponse, OkResponse, Pinned, PluginInfo, PluginsResponse, Project, ProjectDetail, ProseTurn,
  ProjectsResponse, SearchResponse, SessionDetail, SessionLink, SessionRow, SessionsResponse, Settings, SummaryStatus, Topic, TopicItem,
} from '../api';
import { DEFAULT_SETTINGS } from '../settings/defaults';
import { MOCK_PROVIDERS, MOCK_WORKTREE_DIRS } from './providers';
import { TransportError, type Method, type Transport } from './types';

/** The core's `constants::HOLD_NOTE_MAX` (api.ts has it too; importing it here would be a cycle). */
const HOLD_NOTE_MAX = 200;

type Row = SessionRow;
const MIN = 60_000;

/** What the core's providers set on a row (open_via, archivable, dormant_eligible, its tags), as
 *  the made-up Claude, opencode and agy rows would have it. */
type Routing = 'open_via' | 'archivable' | 'dormant_eligible' | 'instance_tag' | 'account_tag';
export function routed(r: Omit<Row, Routing> & Partial<Pick<Row, Routing>>): Row {
  const claude = r.provider === 'claude_code';
  const instanceTag = (name: string) => name.replace(/^Claude/, '').replace(/^[-_ ]+/, '')[0]?.toUpperCase() ?? 'D';
  return {
    ...r,
    open_via: r.open_via ?? (!claude || r.kind === 'cli' ? 'terminal' : r.kind === 'code' ? 'native' : 'none'),
    archivable: r.archivable ?? (claude && r.kind !== 'cli'),
    dormant_eligible: r.dormant_eligible ?? (claude && r.kind === 'code'),
    instance_tag: r.instance_tag !== undefined ? r.instance_tag : claude && r.instance ? instanceTag(r.instance) : null,
    account_tag: r.account_tag !== undefined ? r.account_tag : claude && r.account_id ? r.account_id.slice(0, 2).toUpperCase() : null,
  };
}

function base(id: string, over: Partial<Row>): Row {
  return routed({
    status: null, project_key: over.project ?? null, meta: null, id, provider: 'claude_code', machine: 'devbox',
    account: 'personal', instance: null, account_id: null, kind: 'cli', class: 'personal', project: null,
    project_source: 'cwd', cwd: null, branch: 'main', title: null, summary: null, needs_user: null,
    needs_action_text: null, first_prompt: null, last_prompt: null, last_reply: null, created: null, last: null,
    turns: 4, archived: false, dormant: false, outcome: 'ok', error_kind: null, api_status: null, resets_at: null,
    prs: [], pr_finished: null, host_session_id: null, entrypoint: null, pid: null, started: null, status_since: null,
    waiting_for: null, tooling: false, last_message: over.last ?? null, parent_id: null, ...over,
  });
}

/** A made-up machine: two desktop instances (two accounts), the Claude CLI, opencode and agy. */
function fakeSessions(t0: number): Row[] {
  const ago = (m: number) => t0 - m * MIN;
  const desk = (inst: 'Claude' | 'Claude-personal') => ({
    kind: 'code' as const, instance: inst, account_id: inst === 'Claude' ? 'a1f3c9' : 'b7e2d4',
    account: inst === 'Claude' ? 'main' : 'personal', entrypoint: 'claude-desktop',
  });
  const live = (status: LiveStatus, sinceMin: number, over: Partial<Row>): Partial<Row> => ({
    status, status_since: ago(sinceMin), last: ago(Math.min(sinceMin, 2)), started: ago(sinceMin + 30),
    created: ago(sinceMin + 40), pid: 40000 + Math.round(sinceMin), ...over,
  });
  return [
    base('s-wait-perm', { ...desk('Claude'), ...live('waiting', 3, {}), host_session_id: 'local_s-wait-perm', project: 'garden-planner',
      cwd: '/home/dev/Projects/garden-planner', title: 'Add frost dates to the planting calendar', waiting_for: 'permission' }),
    base('s-wait-q', { ...desk('Claude-personal'), ...live('waiting', 12, {}), host_session_id: 'local_s-wait-q', project: 'recipe-box',
      cwd: '/home/dev/Projects/recipe-box', title: 'Pick a storage format for scaled recipes', waiting_for: 'question' }),
    base('s-busy-cli', { ...live('busy', 7, {}), project: 'trail-maps', cwd: '/home/dev/Projects/trail-maps/.claude/worktrees/tiles',
      title: 'Render elevation tiles off the main thread', entrypoint: 'cli' }),
    base('s-busy-oc', { ...live('busy', 64, {}), provider: 'opencode', project: 'notes-sync', cwd: '/home/dev/Projects/notes-sync',
      title: 'Write conflict tests for the merge step' }),
    base('s-idle-pin', { ...desk('Claude'), ...live('idle', 25, {}), host_session_id: 'local_s-idle-pin', project: 'garden-planner',
      cwd: '/home/dev/Projects/garden-planner', title: 'Tidy the README and the screenshots' }),
    base('s-idle-new', { ...desk('Claude-personal'), ...live('idle', 9, {}), host_session_id: 'local_s-idle-new', project: 'bike-log',
      cwd: '/home/dev/Projects/bike-log', title: 'Chart weekly distance' }),
    base('s-idle-old', { ...live('idle', 185, {}), project: 'recipe-box', cwd: '/home/dev/Projects/recipe-box',
      title: 'Bump dependencies', entrypoint: 'cli' }),
    base('s-error', { ...desk('Claude'), ...live('error', 18, {}), host_session_id: 'local_s-error', project: 'trail-maps',
      cwd: '/home/dev/Projects/trail-maps', title: 'Import the county trail dataset', outcome: 'error',
      error_kind: 'rate_limit', api_status: 429, resets_at: t0 + 42 * MIN }),
    base('s-unknown', { ...live('unknown', 4, {}), provider: 'agy', project: 'notes-sync', cwd: '/home/dev/Projects/notes-sync',
      title: 'Profile the sync loop' }),
    // Opened a moment ago after days untouched: a new process, so its idle status is new; its last
    // message isn't.
    base('s-idle-opened', { ...desk('Claude'), ...live('idle', 1, {}), host_session_id: 'local_s-idle-opened',
      last: ago(3 * 1440), last_message: ago(3 * 1440), project: 'recipe-box', cwd: '/home/dev/Projects/recipe-box',
      title: 'Revisit the shopping list export' }),
    base('s-archived-live', { ...desk('Claude'), ...live('idle', 15, {}), host_session_id: 'local_s-archived-live', archived: true,
      project: 'bike-log', cwd: '/home/dev/Projects/bike-log', title: 'Old experiment with map styles' }),
    // No live process: desktop records (dormant), a pinned one (offline tile), CLI history.
    base('s-dorm-1', { ...desk('Claude'), dormant: true, host_session_id: 'local_s-dorm-1', project: 'garden-planner',
      cwd: '/home/dev/Projects/garden-planner', title: 'Seed list import', last: ago(20), created: ago(300) }),
    base('s-dorm-2', { ...desk('Claude-personal'), dormant: true, host_session_id: 'local_s-dorm-2', project: 'recipe-box',
      cwd: '/home/dev/Projects/recipe-box', title: 'Unit conversions', last: ago(48), created: ago(400) }),
    base('s-dorm-3', { ...desk('Claude'), dormant: true, host_session_id: 'local_s-dorm-3', project: 'trail-maps',
      cwd: '/home/dev/Projects/trail-maps', title: 'Offline map cache', last: ago(300), created: ago(900) }),
    base('s-dorm-4', { ...desk('Claude-personal'), dormant: true, host_session_id: 'local_s-dorm-4', project: 'bike-log',
      cwd: '/home/dev/Projects/bike-log', title: 'GPX parser fixes', last: ago(2 * 1440), created: ago(3 * 1440) }),
    base('s-dorm-archived', { ...desk('Claude'), dormant: true, archived: true, host_session_id: 'local_s-dorm-archived',
      project: 'notes-sync', cwd: '/home/dev/Projects/notes-sync', title: 'Archived spike', last: ago(30), created: ago(600) }),
    base('s-pin-offline', { ...desk('Claude'), dormant: true, host_session_id: 'local_s-pin-offline', project: 'notes-sync',
      cwd: '/home/dev/Projects/notes-sync', title: 'Design the sync protocol', last: ago(130), created: ago(2000) }),
    // Linked sessions (SY-45): two started from the pinned idle session (one busy, one waiting),
    // one from a dormant session, and one whose parent is gone.
    base('s-side-busy', { ...desk('Claude'), ...live('busy', 5, {}), host_session_id: 'local_s-side-busy', parent_id: 's-idle-pin',
      project: 'garden-planner', cwd: '/home/dev/Projects/garden-planner/.claude/worktrees/shots', title: 'Retake the calendar screenshots' }),
    base('s-side-wait', { ...desk('Claude'), ...live('waiting', 2, {}), host_session_id: 'local_s-side-wait', parent_id: 's-idle-pin',
      project: 'garden-planner', cwd: '/home/dev/Projects/garden-planner', title: 'Check the README links', waiting_for: 'permission' }),
    base('s-side-idle', { ...desk('Claude'), ...live('idle', 6, {}), host_session_id: 'local_s-side-idle', parent_id: 's-dorm-1',
      project: 'garden-planner', cwd: '/home/dev/Projects/garden-planner', title: 'Dedupe the seed list' }),
    base('s-side-orphan', { ...desk('Claude-personal'), ...live('idle', 30, {}), host_session_id: 'local_s-side-orphan',
      parent_id: 's-long-gone', project: 'bike-log', cwd: '/home/dev/Projects/bike-log', title: 'Rename the ride fields' }),
    base('s-cli-old', { project: 'trail-maps', cwd: '/home/dev/Projects/trail-maps', title: 'Fix the CI cache key',
      last: ago(95), created: ago(140), entrypoint: 'cli' }),
  ].map((r): Row => {
    // Two work projects, one of them tooling; a couple of PRs on the garden planner, an open one
    // on each work project.
    const tooling = r.project === 'notes-sync';
    const work = r.project === 'trail-maps' || tooling;
    const pr = (number: number, repo: string, state: string, branch: string) => ({ number, url: null, repo, state, branch });
    const prs = r.id === 's-wait-perm' || r.id === 's-dorm-1'
      ? [pr(14, 'dev/garden-planner', r.id === 's-dorm-1' ? 'merged' : 'open', 'frost-dates')]
      : r.id === 's-busy-cli' ? [pr(31, 'dev/trail-maps', 'open', 'tiles')]
      : r.id === 's-busy-oc' ? [pr(7, 'dev/notes-sync', 'open', 'merge-tests')]
      : [];
    const cls = work ? 'work' : r.class;
    return { ...r, class: cls, tooling, account: work && r.kind === 'cli' ? 'work' : r.account, prs, pr_finished: prFinished(cls, tooling, prs) };
  });
}

/** As the core's `classify::pr_finished`: work is finished once a PR is open or merged, tooling
 *  and personal only once merged with none still open; null when none is open or merged. */
function prFinished(cls: string, tooling: boolean, prs: { state: string | null }[]): boolean | null {
  const st = prs.map((p) => (p.state || '').toLowerCase());
  const open = st.some((s) => s === 'open' || s === 'opened'), merged = st.includes('merged');
  if (!open && !merged) return null;
  return !(open && (tooling || cls === 'personal'));
}

export function mockTransport(): Transport {
  let settings: Settings = { ...DEFAULT_SETTINGS };
  const empty = typeof location !== 'undefined' && new URLSearchParams(location.search).get('mock') === 'empty';
  const rows: Row[] = empty ? [] : fakeSessions(Date.now());
  const meta = new Map<string, Meta>();
  if (!empty) {
    for (const id of ['s-idle-pin', 's-pin-offline']) meta.set(`claude_code:${id}`, { pinned: true, done: false, tags: [], note: '', updated: Date.now() });
  }
  const listeners = new Set<(p: unknown) => void>();
  // The source names the write, as the app's `api` command does (settings, meta, archive); "engine" otherwise.
  const changed = (source = 'engine') => listeners.forEach((l) => l({ source }));
  const summaryOn = new Map<string, boolean>();
  // Two made-up third-party plugins: one approved, one waiting on approval.
  const plugin = (id: string, name: string, approved: boolean): PluginInfo => ({
    id, name, version: '0.1.0', tag: null, color: null, first_party: false, dir: `/plugins/${id}`,
    state: approved ? 'ready' : 'needs_approval', message: null, hash: `hash-${id}`,
    grants: ['reads your session transcripts and every other file under: /agent-data', 'can tell whether any process id is running'],
    schemes: [], restarts: 0, approved, serves: [],
  });
  const plugins: PluginInfo[] = empty ? [] : [plugin('kettle', 'Kettle', true), plugin('teapot', 'Teapot', false)];
  const pluginList = (): PluginsResponse => ({ plugins: plugins.map((x) => ({ ...x })), folder: '/plugins', runtime_error: null });
  // A made-up summary with open items, some naming the sessions they came from.
  const topics = new Map<string, Topic>();
  if (!empty) {
    summaryOn.set('garden-planner', true);
    const day = (d: number) => new Date(Date.now() - d * 86_400_000).toISOString().slice(0, 10);
    const cc = (id: string) => ({ id, provider: 'claude_code' as const });
    const items: TopicItem[] = [
      { text: 'Add frost dates for the northern zones', kind: 'task', waiting_on: null, since: day(3), sessions: [cc('s-wait-perm')] },
      { text: 'Decide whether the calendar starts on Monday', kind: 'decision', waiting_on: 'you', since: day(2), sessions: [cc('s-idle-pin'), cc('s-wait-perm')] },
      { text: 'Refresh the README screenshots', kind: 'task', waiting_on: null, since: null, sessions: [] },
    ];
    topics.set('garden-planner', {
      project: 'garden-planner', class: 'personal', summary: 'A planting calendar for a home garden. Frost dates are going in.',
      highlights: ['The calendar renders per zone'], open_items: items, decisions: ['Dates are stored per zone'],
      open_count: items.length, decision_count: 1, sessions: 3, updated: Date.now() - 86_400_000, provider: 'agy', model: null,
    });
  }
  const summaryOf = (key: string): SummaryStatus => ({ enabled: summaryOn.get(key) ?? false, running: false, started: null, failure: null });

  const refOf = (r: Row) => `${r.provider}:${r.id}`;
  const withMeta = (r: Row): Row => ({ ...r, meta: meta.get(refOf(r)) ?? null });
  /** The row a path segment names: `provider:id`, or a bare id one provider has. */
  /** As the core's `api::parent_of` and `children_of` (SY-45). */
  const link = (r: Row): SessionLink => ({ id: r.id, provider: r.provider, title: r.title, cwd: r.cwd, status: r.status, archived: r.archived });
  const parentOf = (r: Row): SessionLink | null => {
    const p = r.parent_id ? rows.find((x) => x.provider === r.provider && x.id === r.parent_id) : undefined;
    return p ? link(p) : null;
  };
  const childrenOf = (r: Row): SessionLink[] => rows.filter((x) => x.provider === r.provider && x.parent_id === r.id)
    .sort((a, b) => (b.last_message ?? b.last ?? 0) - (a.last_message ?? a.last ?? 0)).map(link);
  const byRef = (seg: string) => rows.find((x) => refOf(x) === seg) ?? rows.find((x) => x.id === seg);
  const liveRows = (): LiveRow[] => {
    const rank: Record<LiveStatus, number> = { waiting: 0, busy: 1, idle: 2, unknown: 3, error: 9 };
    // As the core: an idle row ranks by its last message, others by their status change.
    const since = (r: Row) => (r.status === 'idle' ? r.last_message : null) ?? r.status_since ?? 0;
    return rows.filter((r) => r.status)
      .map((r) => ({ ...withMeta(r), status: r.status!, stale: false, parent: parentOf(r) }))
      .sort((a, b) => rank[a.status] - rank[b.status]
        || (a.status === 'waiting' ? 1 : -1) * (since(a) - since(b)));
  };
  const pinned = (): Pinned[] => [...meta].filter(([, m]) => m.pinned).map(([ref, m]) => ({ kind: 'session', ref, ...m }));

  const used = (r: Row) => r.last_message ?? r.last;
  const sessions = (query: string): SessionsResponse => {
    const q = new URLSearchParams(query);
    const p = (k: string) => q.get(k) || null;
    let out = rows.filter((r) => {
      const st = p('status');
      if (st && (r.status ?? 'ended') !== st) return false;
      for (const k of ['kind', 'project', 'account', 'class'] as const) if (p(k) && r[k] !== p(k)) return false;
      if (p('dormant_eligible') === '1' && !r.dormant_eligible) return false;
      if (p('tooling') && r.tooling !== (p('tooling') === '1')) return false;
      if (p('archived') && r.archived !== (p('archived') === '1')) return false;
      if (p('from') && (used(r) ?? 0) < Number(p('from'))) return false;
      if (p('to') && (used(r) ?? 0) > Number(p('to'))) return false;
      if (p('q')) {
        const hay = [r.title, r.first_prompt, r.last_prompt, r.summary].join('\n').toLowerCase();
        if (!p('q')!.toLowerCase().split(/\s+/).every((w) => hay.includes(w))) return false;
      }
      if (p('held') === '1' && meta.get(refOf(r))?.held_at == null) return false;
      return !p('tag') && (p('pinned') !== '1' || !!meta.get(refOf(r))?.pinned);
    });
    out = out.sort((a, b) => (used(b) ?? 0) - (used(a) ?? 0));
    const total = out.length;
    const offset = Number(p('offset') || 0), limit = Number(p('limit') || 100);
    return { total, sessions: out.slice(offset, offset + limit).map(withMeta) };
  };

  // Projects folded from the rows, as the core does (crates/core api/projects.rs), simplified.
  const projectMeta = new Map<string, Meta>();
  if (!empty) projectMeta.set('garden-planner', { pinned: true, done: false, tags: ['home'], note: '', updated: Date.now() });
  const byLast = (a: Row, b: Row) => (used(b) ?? -1) - (used(a) ?? -1);
  const project = (key: string): Project | null => {
    const mine = rows.filter((r) => r.project === key).sort(byLast);
    if (!mine.length) return null;
    const tally = <K extends string>(f: (r: Row) => K | null) => {
      const out: Partial<Record<K, number>> = {};
      for (const r of mine) { const k = f(r); if (k != null) out[k] = (out[k] ?? 0) + 1; }
      return out;
    };
    const prs = mine.flatMap((r) => r.prs);
    const n = mine[0];
    return {
      key, class: n.class, override: null, tooling: n.tooling, project: key, sessions: mine.length,
      first: Math.min(...mine.map((r) => r.created ?? used(r) ?? Infinity)),
      last: Math.max(...mine.map((r) => used(r) ?? 0)) || null,
      accounts: tally((r) => r.account), providers: tally((r) => r.provider), prs,
      open_prs: prs.filter((p) => p.state === 'open').length, pr_finished: prFinished(n.class, n.tooling, prs), live: tally((r) => r.status),
      latest: { id: n.id, title: n.title, summary: n.summary, last_prompt: n.last_prompt },
      meta: projectMeta.get(key) ?? null, topic: topics.get(key) ?? null,
    } as Project;
  };
  const projects = (query: string): ProjectsResponse => {
    const q = new URLSearchParams(query);
    const cls = q.get('class'), tooling = q.get('tooling');
    const keys = [...new Set(rows.map((r) => r.project).filter((p): p is string => !!p))];
    const all = keys.map(project).filter((p): p is Project => !!p && (!cls || p.class === cls) && (!tooling || p.tooling === (tooling === '1')));
    return { projects: all.sort((a, b) => (b.last ?? 0) - (a.last ?? 0)) };
  };
  const detail = (id: string, query: string): SessionDetail => {
    const q = new URLSearchParams(query);
    const provider = q.get('provider');
    const withProse = q.get('prose') !== '0';
    const r = rows.find((x) => (refOf(x) === id || x.id === id) && (!provider || x.provider === provider));
    if (!r) throw new TransportError(404, `no such session: ${id}`, { error: `no such session: ${id}`, code: 'not_found' });
    const at = (m: number) => (r.last ?? Date.now()) - m * MIN;
    const prose: ProseTurn[] = [
      { role: 'user', text: r.title ? `${r.title}.` : 'Have a look at this.', clipped: false, at: at(30) },
      { role: 'assistant', text: 'I read the relevant files first, then I will propose a change.', clipped: false, at: at(29) },
      { role: 'assistant', text: 'Here is the plan:\n1. Add the data.\n2. Wire it into the view.\n3. Add tests.', clipped: false, at: at(28) },
      { role: 'user', text: 'Go ahead.', clipped: false, at: at(10) },
      { role: 'assistant', text: 'Done. '.repeat(40) + '…', clipped: true, at: at(2) },
    ];
    return {
      session: withMeta(r), override: null, prose: !withProse || r.provider === 'agy' ? [] : prose,
      prose_omitted: withProse && r.provider === 'claude_code' ? 12 : 0,
      prose_error: withProse && r.provider === 'agy' ? "could not read the session's turns: i/o error: made up for the preview" : null,
      parent: parentOf(r), children: childrenOf(r),
    };
  };

  const route = (method: Method, path: string, body: unknown): unknown => {
    const [p0, query = ''] = path.split('?');
    const p = p0.replace(/^\/api(?=\/)/, '');
    if (method === 'GET') {
      if (p === '/live') {
        const open_items = [...topics].flatMap(([k, t]) => t.open_items.map((it) => ({ ...it, project_key: k })));
        return {
          now: Date.now(), sessions: liveRows(), open_items, pinned: pinned(), providers: MOCK_PROVIDERS, worktree_dirs: MOCK_WORKTREE_DIRS,
        } satisfies LiveResponse;
      }
      if (p === '/projects') return projects(query);
      if (p.startsWith('/projects/')) {
        const key = decodeURIComponent(p.slice('/projects/'.length));
        const pr = project(key);
        if (!pr) throw new TransportError(404, `no such project: ${key}`);
        return {
          project: pr, sessions: rows.filter((r) => r.project === key).sort(byLast).map(withMeta), summary: summaryOf(key),
        } satisfies ProjectDetail;
      }
      if (p === '/sessions') return sessions(query);
      if (p.startsWith('/sessions/')) return detail(decodeURIComponent(p.slice('/sessions/'.length)), query);
      if (p === '/search') return { projects: [], sessions: [] } satisfies SearchResponse;
      if (p === '/facets') return { accounts: [], providers: [], projects: [], tags: [] } satisfies Facets;
      if (p === '/settings') return settings;
      if (p === '/plugins') return pluginList();
    }
    const sum = p.match(/^\/projects\/([^/]+)\/summary$/);
    if (sum && method === 'PUT') {
      const key = decodeURIComponent(sum[1]);
      if (!project(key)) throw new TransportError(404, `no such project: ${key}`);
      summaryOn.set(key, !!(body as { enabled?: boolean })?.enabled);
      changed('summary');
      return summaryOf(key);
    }
    if (method === 'PUT' && p === '/settings') {
      settings = { ...settings, ...(body as Partial<Settings>) };
      changed('settings');
      return settings;
    }
    if (method === 'POST') {
      if (p === '/meta') {
        const b = body as MetaRequest;
        const prev = (b.kind === 'session' ? meta : projectMeta).get(b.ref) ?? { pinned: false, done: false, tags: [], note: '', updated: null };
        const m: Meta = {
          pinned: b.pinned ?? prev.pinned, done: b.done ?? prev.done, tags: b.tags ?? prev.tags, note: b.note ?? prev.note, updated: Date.now(),
        };
        // A hold (SY-42) as the core keeps it: holding is a fresh hold, a note alone edits a held
        // session's and keeps its time, a blank note clears the note, unholding clears both.
        const held = b.held ?? prev.held_at != null;
        if (b.kind === 'session' && held) {
          m.held_at = b.held ? Date.now() : prev.held_at;
          const note = b.hold_note === undefined ? prev.hold_note : b.hold_note.trim().slice(0, HOLD_NOTE_MAX).trim() || undefined;
          if (note) m.hold_note = note;
        }
        (b.kind === 'session' ? meta : projectMeta).set(b.ref, m);
        changed('meta');
        return { ok: true, meta: m } satisfies MetaResponse;
      }
      if (p === '/override') return { ok: true } satisfies OkResponse;
      const pl = p.match(/^\/plugins\/([^/]+)\/(approve|revoke)$/);
      if (pl) {
        const x = plugins.find((y) => y.id === decodeURIComponent(pl[1]));
        if (!x) throw new TransportError(404, 'no such plugin');
        if (pl[2] === 'approve' && (body as { hash?: string })?.hash !== x.hash) {
          throw new TransportError(409, `${x.id} changed since it was shown; look at it again`, { code: 'changed' });
        }
        x.state = pl[2] === 'approve' ? 'ready' : 'needs_approval';
        x.approved = pl[2] === 'approve';
        return pluginList();
      }
      if (/^\/sessions\/[^/]+\/open$/.test(p)) {
        const message = 'Open works in the app, not in the browser preview.';
        throw new TransportError(501, message, { error: message, code: 'open_unavailable' });
      }
      const arch = p.match(/^\/sessions\/([^/]+)\/archive$/);
      if (arch) {
        const r = byRef(decodeURIComponent(arch[1]));
        if (!r) throw new TransportError(404, 'No such session');
        if (!r.archivable) throw new TransportError(409, 'only desktop sessions can be archived');
        r.archived = !!(body as { archived?: boolean })?.archived;
        changed('archive');
        return { ok: true } satisfies OkResponse;
      }
      if (sum) {
        const [status, code, message] = summaryOn.get(decodeURIComponent(sum[1]))
          ? [501, 'summaries_unavailable', 'Summaries run in the app, not in the browser preview.']
          : [409, 'not_enabled', 'summaries are off for this project; turn them on first'];
        throw new TransportError(status, message, { error: message, code });
      }
      if (p === '/config/open') throw new TransportError(501, 'The config file opens from the app, not from the browser preview.');
    }
    throw new TransportError(404, `${method} ${path}: not in the dev mock`);
  };

  if (typeof window !== 'undefined') {
    (window as unknown as { __mock: unknown }).__mock = {
      sessions: () => rows.map((r) => `${r.id}\t${r.status ?? 'ended'}\t${r.title}`).join('\n'),
      changePlugin(id: string) {
        const x = plugins.find((y) => y.id === id);
        if (!x) return `no plugin ${id}`;
        x.hash = `${x.hash}+`;
        if (x.approved) x.state = 'changed';
        return 'changed';
      },
      set(id: string, status: LiveStatus | null) {
        const r = rows.find((x) => x.id === id);
        if (!r) return `no session ${id}`;
        r.status = status;
        r.status_since = status ? Date.now() : null;
        r.dormant = !status && r.dormant_eligible;
        r.last = Date.now();
        // A session turning busy or waiting was sent a prompt; idle or ended moves no message.
        if (status === 'busy' || status === 'waiting') r.last_message = r.last;
        changed();
        return `${id} → ${status ?? 'ended'}`;
      },
    };
  }

  return {
    async request<T>(method: Method, path: string, body?: unknown): Promise<T> {
      return structuredClone(route(method, path, body)) as T;
    },
    onChanged(cb) {
      listeners.add(cb);
      return () => { listeners.delete(cb); };
    },
  };
}
