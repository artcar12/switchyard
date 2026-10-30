import { describe, expect, it } from 'vitest';
import type { LiveResponse, LiveRow, LiveStatus, OpenItem, Project, ProseTurn, SessionDetail, SessionRow, SummaryStatus, Topic } from '../api';
import { dayLabel } from '../format';
import {
  branchCounts, detailKey, drawerLinks, drawerView, idleHidden, isFor, itemSession, lastUsed, needs, projectNeeds, omittedNote, projectList, refusal, toolingKept, showsLiveError, shownLive, summaryView, timeline, turnRuns, withRowOf,
} from './model';
import { routed } from '../transport/mock';

const NOW = Date.UTC(2026, 9, 8, 12, 0, 0);
const MIN = 60_000;
const DAY = 86_400_000;

function session(id: string, over: Partial<SessionRow> = {}): SessionRow {
  return routed({
    status: null, project_key: 'proj', meta: null, id, provider: 'claude_code', machine: 'm', account: 'a', instance: null,
    account_id: null, kind: 'cli', class: 'personal', project: 'proj', project_source: 'cwd', cwd: '/p/proj', branch: null,
    title: `title ${id}`, summary: null, needs_user: null, needs_action_text: null, first_prompt: null, last_prompt: null,
    last_reply: null, created: null, last: null, turns: 1, archived: false, dormant: false, outcome: 'ok', error_kind: null,
    api_status: null, resets_at: null, prs: [], pr_finished: null, host_session_id: null, entrypoint: null, pid: null, started: null,
    status_since: null, waiting_for: null, tooling: false, last_message: null, parent_id: null, ...over,
  });
}
const live = (id: string, status: LiveStatus, sinceMin: number, over: Partial<LiveRow> = {}): LiveRow =>
  ({ ...session(id, { status_since: NOW - sinceMin * MIN }), status, stale: false, parent: null, ...over });
const item = (text: string, kind: OpenItem['kind'], since: string | null, project_key = 'proj', sessions: OpenItem['sessions'] = []): OpenItem =>
  ({ text, kind, since, waiting_on: null, project_key, sessions });
const resp = (sessions: LiveRow[], open_items: OpenItem[] = []): LiveResponse => ({ now: NOW, sessions, open_items, pinned: [], providers: [], worktree_dirs: [] });

function project(key: string, over: Partial<Project> = {}): Project {
  return {
    key, class: 'personal', override: null, tooling: false, project: key, sessions: 1, first: null, last: null, accounts: {}, providers: {},
    prs: [], open_prs: 0, pr_finished: null, live: {}, latest: null, meta: null, topic: null, ...over,
  };
}
const meta = (over: Partial<NonNullable<Project['meta']>>) => ({ pinned: false, done: false, tags: [], note: '', updated: null, ...over });

describe('needs', () => {
  it('lists waiting and errored live sessions and one row per project, longest wait first', () => {
    const ago = (m: number) => new Date(NOW - m * MIN).toISOString();
    const d = resp(
      [
        live('busy', 'busy', 50), live('w-new', 'waiting', 2), live('err', 'error', 30), live('w-old', 'waiting', 40),
        live('w-stale', 'waiting', 90, { stale: true }), live('idle', 'idle', 100),
      ],
      [
        item('pick a format', 'task', null, 'undated'), item('choose a host', 'decision', null, 'undated-dec'),
        item('old task', 'task', ago(60), 'proj'), item('newer task', 'task', ago(10), 'proj'), item('undated', 'decision', null, 'proj'),
      ],
    );
    const got = needs(d).map((n) => (n.kind === 'project' ? `${n.p.key}:${n.p.items.length}` : `${n.kind}:${n.s.id}`));
    expect(got).toEqual(['proj:3', 'wait:w-old', 'err:err', 'wait:w-new', 'undated-dec:1', 'undated:1']);
    // A project's row waits as long as its oldest dated item.
    expect(needs(d)[0].since).toBe(NOW - 60 * MIN);
  });

  it('groups items per project, decisions first, otherwise in the summary\'s order', () => {
    const ps = projectNeeds([
      item('a1', 'task', null, 'a'), item('b1', 'task', null, 'b'), item('a2', 'decision', null, 'a'), item('a3', 'task', null, 'a'),
    ]);
    expect(ps.map((p) => [p.key, p.items.map((i) => i.text), p.decisions, p.top.text])).toEqual([
      ['a', ['a2', 'a1', 'a3'], 1, 'a2'],
      ['b', ['b1'], 0, 'b1'],
    ]);
  });

  it('opens an item\'s newest session, or nothing for items that name none', () => {
    const s = [{ id: 'new', provider: 'agy' as const }, { id: 'old', provider: 'claude_code' as const }];
    expect(itemSession(item('x', 'task', null, 'p', s))).toEqual({ id: 'new', provider: 'agy' });
    expect(itemSession(item('x', 'task', null))).toBeNull();
    // A summary stored before items named sessions.
    expect(itemSession({ sessions: undefined })).toBeNull();
  });

  it('falls back to last activity when the status has no start', () => {
    const d = resp([live('a', 'waiting', 0, { status_since: null, last: NOW - 5 * MIN })]);
    expect(needs(d)[0].since).toBe(NOW - 5 * MIN);
  });

  it('is empty when nothing waits', () => {
    expect(needs(resp([live('b', 'busy', 1), live('i', 'idle', 1)]))).toEqual([]);
    // A held idle session (SY-42) never needs you; a held one that is waiting or failed does: the
    // real status wins.
    const heldMeta = meta({ held_at: NOW - 60 * MIN, hold_note: 'CI' });
    expect(needs(resp([live('h', 'idle', 90, { meta: heldMeta })]))).toEqual([]);
    const got = needs(resp([live('hw', 'waiting', 5, { meta: heldMeta }), live('he', 'error', 3, { meta: heldMeta })]));
    expect(got.map((n) => (n.kind === 'project' ? n.p.key : `${n.kind}:${n.s.id}`))).toEqual(['wait:hw', 'err:he']);
  });
});

describe('the live list', () => {
  it('hides idle sessions quiet for longer than the setting, not pinned, held or other ones', () => {
    const rows = [
      live('quiet', 'idle', 31), live('fresh', 'idle', 29), live('busy-long', 'busy', 120),
      live('pinned', 'idle', 120, { meta: meta({ pinned: true }) }),
      live('held', 'idle', 120, { meta: meta({ held_at: NOW - 100 * MIN }) }),
      live('by-last', 'idle', 0, { status_since: null, last: NOW - 60 * MIN }),
      live('no-time', 'idle', 0, { status_since: null, last: null }),
    ];
    const { shown, hidden } = shownLive(rows, NOW, 1800);
    expect(shown.map((s) => s.id)).toEqual(['fresh', 'busy-long', 'pinned', 'held', 'no-time']);
    expect(hidden).toBe(2);
  });

  it('an idle session is quiet since its last message, not since it was opened (SY-39)', () => {
    const opened = live('opened', 'idle', 0, { last_message: NOW - 60 * MIN });
    const talked = live('talked', 'idle', 90, { last_message: NOW - 5 * MIN });
    const { shown, hidden } = shownLive([opened, talked], NOW, 1800);
    expect(shown.map((s) => s.id)).toEqual(['talked']);
    expect(hidden).toBe(1);
  });

  it('hides nothing before the settings load', () => {
    expect(idleHidden(live('quiet', 'idle', 600), NOW, undefined)).toBe(false);
    expect(shownLive([live('q', 'idle', 600)], NOW, null).hidden).toBe(0);
  });
});

describe('projectList', () => {
  const all = [
    project('beta', { last: NOW - DAY, sessions: 9 }),
    project('alpha', { last: NOW - 2 * DAY, sessions: 9 }),
    project('gamma', { last: NOW, sessions: 1, meta: meta({ tags: ['x'] }) }),
    project('pinned-old', { last: 1, sessions: 2, meta: meta({ pinned: true }) }),
    project('done', { last: NOW, meta: meta({ done: true, tags: ['x'] }) }),
    project('work', { class: 'work', last: NOW }),
    project('toolbox', { class: 'work', tooling: true, last: NOW - DAY }),
  ];
  const keys = (ps: Project[]) => ps.map((p) => p.key);

  it('puts pins first, then sorts by recency, sessions or name', () => {
    expect(keys(projectList(all, 'personal', { sort: 'recent' }))).toEqual(['pinned-old', 'gamma', 'beta', 'alpha']);
    expect(keys(projectList(all, 'personal', { sort: 'sessions' }))).toEqual(['pinned-old', 'alpha', 'beta', 'gamma']);
    expect(keys(projectList(all, 'personal', { sort: 'name' }))).toEqual(['pinned-old', 'alpha', 'beta', 'gamma']);
  });

  it('filters by class, done and tag', () => {
    expect(keys(projectList(all, 'work', { sort: 'recent' }))).toEqual(['work', 'toolbox']);
    expect(keys(projectList(all, 'personal', { sort: 'recent', tag: 'x' }))).toEqual(['gamma']);
    expect(keys(projectList(all, 'personal', { sort: 'recent', tag: 'x', showDone: true }))).toEqual(['done', 'gamma']); // same last: by name
  });

  it('keeps tooling projects (which are work) only, all, or none', () => {
    expect(keys(projectList(all, 'work', { sort: 'recent', tooling: 'all' }))).toEqual(['work', 'toolbox']);
    expect(keys(projectList(all, 'work', { sort: 'recent', tooling: 'only' }))).toEqual(['toolbox']);
    expect(keys(projectList(all, 'work', { sort: 'recent', tooling: 'none' }))).toEqual(['work']);
    expect(toolingKept(undefined, 'none')).toBe(true);
    expect(toolingKept(true, undefined)).toBe(true);
  });
});

describe('the project timeline', () => {
  it('groups sessions by day of last activity, newest first, undated last', () => {
    const rows = [
      session('a', { last: NOW - 10 * MIN }), session('b', { last: NOW - 20 * MIN }),
      session('c', { last: NOW - 3 * DAY }), session('d', { last: null }),
    ];
    const days = timeline(rows, NOW);
    expect(days.map(([l, rs]) => [l, rs.map((r) => r.id)])).toEqual([
      [dayLabel(NOW - 10 * MIN, NOW), ['a', 'b']],
      [dayLabel(NOW - 3 * DAY, NOW), ['c']],
      ['No date', ['d']],
    ]);
    expect(days[0][0].startsWith('Today')).toBe(true);
  });

  it('dates a session by its last message when it has one', () => {
    const rows = [session('opened', { last: NOW - 10 * MIN, last_message: NOW - 3 * DAY }), session('new', { last: NOW - 10 * MIN })];
    expect(timeline(rows, NOW).map(([l, rs]) => [l, rs.map((r) => r.id)])).toEqual([
      [dayLabel(NOW - 3 * DAY, NOW), ['opened']],
      [dayLabel(NOW - 10 * MIN, NOW), ['new']],
    ]);
    expect(lastUsed(rows[0])).toBe(NOW - 3 * DAY);
    expect(lastUsed(rows[1])).toBe(NOW - 10 * MIN);
    expect(lastUsed({ last: null, last_message: null })).toBe(null);
    expect(lastUsed({})).toBe(null);
  });

  it('counts branches, most used first', () => {
    const rows = ['main', 'feat', 'main', null, 'b-two', 'feat', 'main'].map((b, i) => session(`s${i}`, { branch: b }));
    expect(branchCounts(rows)).toEqual([['main', 3], ['feat', 2], ['b-two', 1]]);
    expect(branchCounts(rows, 1)).toEqual([['main', 3]]);
  });
});

describe('linked sessions in the drawer (SY-45)', () => {
  const l = (id: string) => ({ id, provider: 'claude_code', title: id, cwd: null, status: null, archived: false });
  const detail = (over: Partial<SessionDetail>): SessionDetail => ({
    session: session('c'), override: null, prose: [], prose_omitted: 0, prose_error: null, parent: null, children: [], ...over,
  });
  it('takes the live row\'s parent, else the detail\'s, and the detail\'s children', () => {
    expect(drawerLinks({ id: 'c', parent: l('live') }, detail({ parent: l('det'), children: [l('k')] })))
      .toEqual({ parent: l('live'), missing: false, children: [l('k')] });
    expect(drawerLinks({ id: 'c', parent_id: 'det' }, detail({ parent: l('det') })).parent).toEqual(l('det'));
  });
  it('says a parent is missing only once the detail is in and has none', () => {
    expect(drawerLinks({ id: 'c', parent_id: 'gone' }, null)).toEqual({ parent: null, missing: false, children: [] });
    expect(drawerLinks({ id: 'c', parent_id: 'gone' }, detail({})).missing).toBe(true);
    expect(drawerLinks({ id: 'c' }, detail({})).missing).toBe(false);
  });
});

describe('the session drawer', () => {
  const turn = (role: ProseTurn['role'], text: string): ProseTurn => ({ role, text, clipped: false, at: null });
  const detail = (id: string, over: Partial<SessionRow> = {}): SessionDetail => ({
    session: session(id, over), override: 'work', prose: [], prose_omitted: 0, prose_error: null, parent: null, children: [],
  });

  it('lays the fetched row over the one it was opened with, and the live row over both', () => {
    const base = { id: 's1', title: 'from the list', turns: 1 };
    const got = drawerView(base, detail('s1', { title: 'fetched', turns: 7, status: 'idle' }), undefined);
    expect([got.s.title, got.s.turns, got.status]).toEqual(['fetched', 7, 'idle']);
    const lv = live('s1', 'waiting', 1, { title: 'live title' });
    expect(drawerView(base, detail('s1'), lv).status).toBe('waiting');
    expect(drawerView(base, detail('s1'), lv).s.title).toBe('live title');
    expect(drawerView(base, detail('s1'), { ...lv, stale: true }).status).toBe('stale');
  });

  it('ignores a detail fetched for another session, and keeps the fetched meta', () => {
    const got = drawerView({ id: 's2', title: 'mine' }, detail('s1', { title: 'other' }), undefined);
    expect([got.s.title, got.status]).toEqual(['mine', 'ended']);
    const m = meta({ pinned: true });
    const withMeta = drawerView({ id: 's1' }, detail('s1', { meta: m }), live('s1', 'busy', 1, { meta: null }));
    expect(withMeta.s.meta).toEqual(m);
  });

  it('keeps two agents’ sessions with the same id apart in the drawer', () => {
    const cc = detail('x', { provider: 'claude_code', title: 'cc' });
    const oc = detail('x', { provider: 'opencode', title: 'oc' });
    expect(isFor(cc, { id: 'x', provider: 'opencode' })).toBe(false);
    expect(drawerView({ id: 'x', provider: 'opencode', title: 'mine' }, cc, undefined).s.title).toBe('mine');
    expect(withRowOf(oc, cc)).toBe(oc);
    expect(detailKey('x', 'opencode', undefined)).not.toBe(detailKey('x', 'claude_code', undefined));
  });

  it('fetches again only when the session’s own row moves', () => {
    const lv = live('s1', 'busy', 3, { last: NOW - MIN, turns: 4 });
    const k = detailKey('s1', 'claude_code', lv);
    expect(detailKey('s1', 'claude_code', { ...lv, title: 'renamed', meta: meta({ pinned: true }) })).toBe(k);
    expect(detailKey('s1', 'claude_code', { ...lv, last: NOW })).not.toBe(k);
    expect(detailKey('s1', 'claude_code', { ...lv, status: 'waiting' })).not.toBe(k);
    expect(detailKey('s1', 'claude_code', { ...lv, turns: 5 })).not.toBe(k);
    expect(detailKey('s1', 'claude_code', undefined)).not.toBe(k); // it ended
    expect(detailKey('s1', 'agy', lv)).not.toBe(k);
    expect(detailKey('s2', 'claude_code', undefined)).toBe(detailKey('s2', 'claude_code', undefined));
    // Not live: the row last fetched for it, so a transcript that grows is read again.
    const ended = { last: NOW - DAY, turns: 9 };
    const ek = detailKey('s2', 'claude_code', undefined, ended);
    expect(detailKey('s2', 'claude_code', undefined, { ...ended })).toBe(ek);
    expect(detailKey('s2', 'claude_code', undefined, { ...ended, turns: 10 })).not.toBe(ek);
    expect(detailKey('s2', 'claude_code', undefined, { ...ended, last: NOW })).not.toBe(ek);
  });

  it('takes a fetched detail as this session’s only when id and provider match', () => {
    const d = detail('s1');
    expect(isFor(d, { id: 's1', provider: 'claude_code' })).toBe(true);
    expect(isFor(d, { id: 's1' })).toBe(true);
    expect(isFor(d, { id: 's1', provider: 'agy' })).toBe(false);
    expect(isFor(d, { id: 's2' })).toBe(false);
    expect(isFor(null, { id: 's1' })).toBe(false);
    expect(drawerView({ id: 's1', provider: 'agy', title: 'mine' }, detail('s1', { title: 'other' }), undefined).s.title).toBe('mine');
  });

  it('lays a row fetched without turns over the held detail, keeping its turns', () => {
    const held: SessionDetail = { ...detail('s1'), prose: [turn('user', 'hi')], prose_omitted: 3, prose_error: null };
    const fresh: SessionDetail = { ...detail('s1', { meta: meta({ pinned: true }) }), override: null };
    const got = withRowOf(held, fresh)!;
    expect([got.prose, got.prose_omitted, got.override, got.session.meta?.pinned]).toEqual([held.prose, 3, null, true]);
    expect(withRowOf(null, fresh)).toBeNull();
    expect(withRowOf(held, detail('s2'))).toBe(held);
    expect(withRowOf(held, detail('s1', { provider: 'agy' }))).toBe(held);
  });

  it('shows the live error when the outcome doesn’t already', () => {
    expect(showsLiveError('error', session('a', { outcome: 'ok', error_kind: 'rate_limit' }))).toBe(true);
    expect(showsLiveError('error', session('a', { outcome: 'error' }))).toBe(false);
    expect(showsLiveError('busy', session('a', { outcome: 'ok' }))).toBe(false);
  });

  it('says how many turns were left out, and groups turns by speaker', () => {
    expect(omittedNote(0)).toBeNull();
    expect(omittedNote(1)).toBe('1 earlier turn not shown');
    expect(omittedNote(12)).toBe('12 earlier turns not shown');
    const runs = turnRuns([turn('user', 'a'), turn('assistant', 'b'), turn('assistant', 'c'), turn('user', 'd')]);
    expect(runs.map((r) => r.map((t) => t.text).join(''))).toEqual(['a', 'bc', 'd']);
    expect(turnRuns([])).toEqual([]);
  });
});

describe('summaryView', () => {
  const off: SummaryStatus = { enabled: false, running: false, started: null, failure: null };
  const on: SummaryStatus = { ...off, enabled: true };
  const topic: Topic = {
    project: 'proj', class: 'personal', summary: 'A summary.', highlights: [], open_items: [], decisions: [],
    open_count: 0, decision_count: 0, sessions: 3, updated: NOW - 2 * 3_600_000, provider: 'claude_code', model: 'model-alpha',
  };

  it('can run only when on and idle', () => {
    expect(summaryView(off, null, NOW)).toMatchObject({ line: 'summaries off', canRun: false });
    expect(summaryView(on, null, NOW)).toMatchObject({ line: 'no summary yet', canRun: true });
    const running = { ...on, running: true, started: NOW - 12_000 };
    expect(summaryView(running, topic, NOW)).toMatchObject({ line: 'running for 12 s', canRun: false });
  });

  it('shows a refusal with its code, or the message alone without one', () => {
    const err = (message: string, body?: unknown) => Object.assign(new Error(message), { status: 503, body });
    expect(refusal(err('summaries aren\'t available', { error: 'x', code: 'summaries_unavailable' })))
      .toEqual({ code: 'summaries_unavailable', text: 'summaries aren\'t available (summaries_unavailable)' });
    expect(refusal(err('no such project', { error: 'x', code: 'not_found' })).code).toBe('not_found');
    expect(refusal(err('network down'))).toEqual({ code: null, text: 'network down' });
    expect(refusal(err('odd', { code: 7 }))).toEqual({ code: null, text: 'odd' });
  });

  it('names the provider and model of the stored summary, and shows a failure with its code', () => {
    expect(summaryView(on, topic, NOW).line).toBe('summarised 2h ago · Claude Code · model-alpha');
    expect(summaryView(on, { ...topic, provider: null, model: null }, NOW).line).toBe('summarised 2h ago');
    const failed = { ...on, failure: { code: 'timeout', error: 'no answer within 300 s', at: NOW - 5 * MIN } };
    expect(summaryView(failed, topic, NOW).failure).toBe('no answer within 300 s (timeout, 5m ago)');
    expect(summaryView(on, topic, NOW).failure).toBeNull();
  });
});
