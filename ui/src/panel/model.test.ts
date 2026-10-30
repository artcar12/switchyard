import { describe, expect, it } from 'vitest';
import type { LiveResponse, LiveRow, LiveStatus, SessionRow } from '../api';
import {
  applyOverrides, buildPanel, childText, clickKnob, clock, DEFAULT_FILTER, describeTag, endedFrom, nextChangeAt, parseFilter,
  applyHoldOverrides, serverHolds, settleHolds, serverPins, settleOverrides, sourceTags, standbyCutoffMs, standbyLabel, STANDBY_STOPS, summary, TAG_COUNTED, tagKinds, tagLegend, titleOf,
  turnKnob, updatePinCache, withTagLine, type Filter, type Hold, type PanelInput, type PinInfo, type Tile,
} from './model';
import { tooltip } from './skins';
import { routed } from '../transport/mock';
import { setRegistry } from '../registry';

const NOW = Date.UTC(2026, 9, 8, 12, 0, 0);
const MIN = 60_000;

function session(id: string, over: Partial<SessionRow> = {}): SessionRow {
  return routed({
    status: null, project_key: null, meta: null, id, provider: 'claude_code', machine: 'm', account: 'a', instance: null,
    account_id: null, kind: 'cli', class: 'personal', project: 'proj', project_source: 'cwd', cwd: '/p/proj', branch: null,
    title: `title ${id}`, summary: null, needs_user: null, needs_action_text: null, first_prompt: null, last_prompt: null,
    last_reply: null, created: null, last: null, turns: 1, archived: false, dormant: false, outcome: 'ok', error_kind: null,
    api_status: null, resets_at: null, prs: [], pr_finished: null, host_session_id: null, entrypoint: null, pid: null, started: null,
    status_since: null, waiting_for: null, tooling: false, last_message: null, parent_id: null, ...over,
  });
}
const live = (id: string, status: LiveStatus, sinceMin: number, over: Partial<SessionRow> = {}): LiveRow =>
  ({ ...session(id, { status_since: NOW - sinceMin * MIN, ...over }), status, stale: false, parent: null });
const dormant = (id: string, lastMin: number, over: Partial<SessionRow> = {}): SessionRow =>
  session(id, { kind: 'code', instance: 'Claude', dormant: true, last: NOW - lastMin * MIN, ...over });

// Pins, holds, archive flags and the pin cache are keyed by ref (`provider:id`); the tests name
// Claude Code sessions by their bare id and these helpers make the refs.
const C = (id: string) => (id.includes(':') ? id : `claude_code:${id}`);
const keyed = <V,>(m: Map<string, V> | undefined) => m && new Map([...m].map(([k, v]) => [C(k), v]));
const refInput = <T extends Partial<PanelInput>>(p: T): T => ({
  ...p,
  ...(p.pins && { pins: new Set([...p.pins].map(C)) }),
  ...(p.holds && { holds: keyed(p.holds) }),
  ...(p.archived && { archived: keyed(p.archived) }),
  ...(p.pinCache && { pinCache: Object.fromEntries(Object.entries(p.pinCache).map(([k, v]) => [C(k), v])) }),
});
function panel(p: Omit<Partial<PanelInput>, 'filter'> & { filter?: Partial<Filter> }) {
  return buildPanel(refInput({
    live: [], ended: [], pins: new Set(), holds: new Map(), archived: new Map(), pinCache: {}, now: NOW, ...p,
    filter: { ...DEFAULT_FILTER, ...p.filter },
  }));
}
const nca = (tiles: Tile[], inp: Parameters<typeof nextChangeAt>[1]) => nextChangeAt(tiles, refInput(inp));
const ids = (r: { tiles: { id: string }[] }) => r.tiles.map((t) => t.id);

describe('ordering', () => {
  it('pinned first, then waiting, idle, busy, error, unknown, dormant, offline', () => {
    const r = panel({
      live: [live('u', 'unknown', 1), live('b', 'busy', 1), live('e', 'error', 1), live('i', 'idle', 1), live('w', 'waiting', 1),
        live('p', 'busy', 1)],
      ended: [dormant('d', 5), session('o', { last: NOW - 30 * MIN })],
      pins: new Set(['p', 'o']),
      filter: { showDormant: true },
    });
    expect(ids(r)).toEqual(['p', 'o', 'w', 'i', 'b', 'e', 'u', 'd']);
  });

  it('waiting longest first; dormant most recent first; ties by id', () => {
    const r = panel({
      live: [live('w1', 'waiting', 2), live('w2', 'waiting', 10), live('b2', 'busy', 3), live('b1', 'busy', 3)],
      ended: [dormant('d-old', 50), dormant('d-new', 5)],
      filter: { showDormant: true },
    });
    expect(ids(r)).toEqual(['w2', 'w1', 'b1', 'b2', 'd-new', 'd-old']);
  });
});

describe('status knob and standby', () => {
  const rows = [live('w', 'waiting', 1), live('i', 'idle', 10), live('old', 'idle', 90), live('b', 'busy', 1), live('e', 'error', 1)];

  it('ANY shows everything inside the standby window; idle past it is hidden and counted', () => {
    const r = panel({ live: rows });
    expect(ids(r)).toEqual(['w', 'i', 'b', 'e']);
    expect(r.hidden).toBe(1);
  });

  it('each knob position keeps only its status', () => {
    expect(ids(panel({ live: rows, filter: { status: 'waiting' } }))).toEqual(['w']);
    expect(ids(panel({ live: rows, filter: { status: 'idle' } }))).toEqual(['i']);
    expect(ids(panel({ live: rows, filter: { status: 'busy' } }))).toEqual(['b']);
  });

  it('the standby cutoff only applies to idle sessions; ∞ keeps them all', () => {
    const long = [live('b', 'busy', 600), live('i', 'idle', 600)];
    expect(ids(panel({ live: long }))).toEqual(['b']);
    expect(ids(panel({ live: long, filter: { standbyStop: STANDBY_STOPS.length - 1 } }))).toEqual(['i', 'b']);
  });

  it('SHOW ALL ignores the knob and the slider', () => {
    const r = panel({ live: rows, filter: { showAll: true, status: 'busy', standbyStop: 0 } });
    expect(ids(r).sort()).toEqual(['b', 'e', 'i', 'old', 'w']);
    expect(r.hidden).toBe(0);
  });
});

describe('last used (SY-39)', () => {
  const HOUR = 60 * MIN;
  // Opened after three days untouched: a new process, so its idle status began now.
  const opened = live('opened', 'idle', 0, { last_message: NOW - 72 * HOUR });

  it('an idle tile ages from its last message, not from the open', () => {
    expect(ids(panel({ live: [opened] }))).toEqual([]);
    const r = panel({ live: [opened, live('i', 'idle', 10, { last_message: NOW - 20 * MIN })], filter: { standbyStop: STANDBY_STOPS.length - 1 } });
    expect(r.tiles.map((t) => [t.id, t.since])).toEqual([['opened', NOW - 72 * HOUR], ['i', NOW - 20 * MIN]]);
    expect(clock(r.tiles[0].since!, NOW)).toBe('72:00');
  });

  it('an idle tile with no message yet ages from its status, as before', () => {
    const fresh = live('fresh', 'idle', 5);
    expect(panel({ live: [fresh] }).tiles.map((t) => [t.id, t.since])).toEqual([['fresh', NOW - 5 * MIN]]);
  });

  it('busy, waiting and error tiles keep their time in status', () => {
    const old = { last_message: NOW - 72 * HOUR };
    const r = panel({ live: [live('w', 'waiting', 2, old), live('b', 'busy', 3, old), live('e', 'error', 4, old)] });
    expect(r.tiles.map((t) => [t.id, t.since])).toEqual([['w', NOW - 2 * MIN], ['b', NOW - 3 * MIN], ['e', NOW - 4 * MIN]]);
  });

  it('a dormant tile ages from its last message, else its last entry', () => {
    const ended = [dormant('used-long-ago', 5, { last_message: NOW - 3 * HOUR }), dormant('no-message', 5)];
    const r = panel({ ended, filter: { showDormant: true } });
    expect(r.tiles.map((t) => [t.id, t.since])).toEqual([['no-message', NOW - 5 * MIN]]);
    expect(r.dormant).toBe(1);
    const all = panel({ ended, filter: { showDormant: true, standbyStop: 5 } });
    expect(all.tiles.map((t) => [t.id, t.since])).toEqual([['no-message', NOW - 5 * MIN], ['used-long-ago', NOW - 3 * HOUR]]);
  });

  it('the standby wake-up follows the last message', () => {
    const recent = live('recent', 'idle', 0, { last_message: NOW - 50 * MIN });
    const inp = { live: [recent], ended: [], filter: DEFAULT_FILTER, now: NOW, pins: new Set<string>(), holds: new Map(), archived: new Map() };
    const r = panel({ live: [recent] });
    expect(nca(r.tiles, inp)).toBe(NOW + 60_000);
    // The clock's next minute comes first; without tiles, the 1h window closing 10 minutes from
    // now (an hour after the last message) is the wake-up.
    expect(nca([], inp)).toBe(NOW - 50 * MIN + 60 * MIN + 1);
  });
});

describe('pins', () => {
  it('a pinned tile shows whatever the filters say', () => {
    const r = panel({ live: [live('i', 'idle', 600)], pins: new Set(['i']), filter: { status: 'waiting' } });
    expect(ids(r)).toEqual(['i']);
    expect(r.tiles[0].pinned).toBe(true);
  });

  it('PINNED off hides pinned tiles, offline ones too, unless SHOW ALL', () => {
    const inp = { live: [live('p', 'busy', 1), live('x', 'busy', 1)], ended: [session('gone')], pins: new Set(['p', 'gone']) };
    const off = panel({ ...inp, filter: { showPinned: false } });
    expect(ids(off)).toEqual(['x']);
    expect(off.hidden).toBe(1);
    const all = panel({ ...inp, filter: { showPinned: false, showAll: true } });
    expect(ids(all).sort()).toEqual(['p', 'x']);
  });

  it('with PINNED off a pinned tile still says pinned (the badge and its click follow the stored pin) but sorts unpinned', () => {
    const r = panel({ live: [live('w', 'waiting', 1), live('p', 'busy', 1)], pins: new Set(['p']), filter: { showPinned: false, showAll: true } });
    expect(r.tiles.map((t) => [t.id, t.pinned])).toEqual([['w', false], ['p', true]]);
    expect(ids(panel({ live: [live('w', 'waiting', 1), live('p', 'busy', 1)], pins: new Set(['p']) }))).toEqual(['p', 'w']);
  });

  it('a pinned session with no process becomes an offline tile, titled from its row or the cache', () => {
    const r = panel({
      ended: [session('a', { title: 'from row', last: NOW - 5 * MIN })],
      pins: new Set(['a', 'b']),
      pinCache: { b: { title: 'from cache', project: 'cp', lastSeen: NOW - 7 * MIN } },
    });
    expect(r.tiles.map((t) => [t.id, t.status, t.title])).toEqual([['b', 'offline', 'from cache'], ['a', 'offline', 'from row']]);
    expect(r.tiles[0].since).toBe(NOW - 7 * MIN);
  });

  it('a pinned dormant session is an offline tile, not a dormant one', () => {
    const r = panel({ ended: [dormant('d', 5)], pins: new Set(['d']), filter: { showDormant: true } });
    expect(r.tiles.map((t) => t.status)).toEqual(['offline']);
    expect(r.dormant).toBe(0);
  });

  it('server pins come from the pinned list and live meta; overrides apply on top and settle', () => {
    const res: Pick<LiveResponse, 'sessions' | 'pinned'> = {
      sessions: [{ ...live('m', 'busy', 1), meta: { pinned: true, done: false, tags: [], note: '', updated: 1 } }],
      pinned: [{ kind: 'session', ref: 'l', pinned: true, done: false, tags: [], note: '', updated: 1 },
        { kind: 'project', ref: 'proj', pinned: true, done: false, tags: [], note: '', updated: 1 }],
    };
    // The pinned list's refs as they are (a bare one stays bare); a live row's by its own ref.
    const server = serverPins(res);
    expect([...server].sort()).toEqual(['claude_code:m', 'l']);
    const o = new Map([['claude_code:m', false], ['n', true]]);
    expect([...applyOverrides(server, o)].sort()).toEqual(['l', 'n']);
    const settled = settleOverrides(o, new Set(['l', 'claude_code:m', 'n']));
    expect([...settled]).toEqual([['claude_code:m', false]]);
    expect(settleOverrides(settled, new Set(['claude_code:m']))).toBe(settled);
  });

  it('the pin cache stamps live pinned sessions, drops unpinned ones, and is unchanged otherwise', () => {
    const rows = [live('p', 'busy', 1, { title: 'T', project: 'P' })];
    const pins = new Set([C('p')]);
    const c1 = updatePinCache({ [C('gone')]: { title: 'g', project: '', lastSeen: 0 } }, pins, rows, NOW);
    expect(c1).toEqual({ [C('p')]: { title: 'T', project: 'P', lastSeen: NOW, provider: 'claude_code', openVia: 'terminal' } });
    expect(updatePinCache(c1, pins, rows, NOW + 30_000)).toBe(c1);
    expect(updatePinCache(c1, pins, rows, NOW + 60_000)[C('p')].lastSeen).toBe(NOW + 60_000);
  });

  it('an old pin cache entry (a bare id) moves to each migrated pin with that id, which keeps Open', () => {
    const old: Record<string, PinInfo> = { x: { title: 'Ended CLI', project: 'P', lastSeen: NOW - MIN } };
    const moved = updatePinCache(old, new Set(['claude_code:x']), [], NOW);
    expect(moved).toEqual({ 'claude_code:x': { title: 'Ended CLI', project: 'P', lastSeen: NOW - MIN, provider: 'claude_code', openVia: 'terminal' } });
    const t = buildPanel({ live: [], ended: [], pins: new Set(['claude_code:x']), holds: new Map(), archived: new Map(), pinCache: moved, filter: DEFAULT_FILTER, now: NOW }).tiles[0];
    expect(t).toMatchObject({ ref: 'claude_code:x', id: 'x', title: 'Ended CLI', provider: 'claude_code', openVia: 'terminal' });
    // Still bare on the server (the migration couldn't place it): kept, unresolved.
    expect(updatePinCache(old, new Set(['x']), [], NOW)).toBe(old);
    // Two providers have it (the migration copied the pin): each copy takes the entry.
    expect(updatePinCache(old, new Set(['claude_code:x', 'opencode:x']), [], NOW)).toEqual({
      'claude_code:x': { title: 'Ended CLI', project: 'P', lastSeen: NOW - MIN, provider: 'claude_code', openVia: 'terminal' },
      'opencode:x': { title: 'Ended CLI', project: 'P', lastSeen: NOW - MIN, provider: 'opencode', openVia: 'terminal' },
    });
  });

  it('the pin cache keeps the entries of a provider that is off, whose pins the backend leaves out', () => {
    const cache: Record<string, PinInfo> = { 'gone:x': { title: 'Off', project: 'P', lastSeen: NOW - MIN, provider: 'gone', openVia: 'terminal' } };
    expect(updatePinCache(cache, new Set(), [], NOW)).toBe(cache);
    // Once it is on again and the pin is gone, the entry goes too.
    expect(updatePinCache({ [C('y')]: { ...cache['gone:x'], provider: 'claude_code' } }, new Set(), [], NOW)).toEqual({});
  });

  it('a pin the migration couldn\'t place (a bare ref) has no agent tag and no Open, and is no agent\'s', () => {
    const r = buildPanel({
      live: [live('a', 'busy', 1), live('o', 'busy', 1, { provider: 'opencode' })], ended: [], pins: new Set(['loose']),
      holds: new Map(), archived: new Map(), pinCache: { loose: { title: 'Loose', project: 'P', lastSeen: NOW - MIN } }, filter: DEFAULT_FILTER, now: NOW,
    });
    const t = r.tiles.find((x) => x.ref === 'loose')!;
    expect(t).toMatchObject({ id: 'loose', title: 'Loose', provider: null, openVia: 'none', tags: [], holdable: false, archivable: false });
    expect(tooltip(t).split('\n').pop()).toBe('Can’t be opened: no agent known');
  });
});

describe('two providers with the same session id', () => {
  it('keep their tiles, pins, holds, archive flags, tags and Open apart', () => {
    const a = live('same', 'busy', 1, { title: 'Claude one' });
    const b = live('same', 'idle', 2, { provider: 'opencode', title: 'opencode one' });
    const r = buildPanel({
      live: [a, b], ended: [], pins: new Set(['claude_code:same']), holds: new Map([['opencode:same', { at: NOW - MIN, note: 'n' }]]),
      archived: new Map(), pinCache: {}, filter: DEFAULT_FILTER, now: NOW,
    });
    expect(r.tiles.map((t) => [t.ref, t.title, t.pinned, t.held, t.status, t.openVia, t.tags.map((g) => g.text)])).toEqual([
      ['claude_code:same', 'Claude one', true, false, 'busy', 'terminal', ['CC']],
      ['opencode:same', 'opencode one', false, true, 'held', 'terminal', ['OC']],
    ]);
    const gone = buildPanel({
      live: [a, b], ended: [], pins: new Set(), holds: new Map(), archived: new Map([['opencode:same', true]]), pinCache: {},
      filter: DEFAULT_FILTER, now: NOW,
    });
    expect(gone.tiles.map((t) => t.ref)).toEqual(['claude_code:same']);
    // Live meta is by ref too: a pin on one is not a pin on the other.
    const pinned = serverPins({ sessions: [{ ...a, meta: { pinned: true, done: false, tags: [], note: '', updated: 1 } }, b], pinned: [] });
    expect([...pinned]).toEqual(['claude_code:same']);
  });
});

describe('dormant', () => {
  const ended = [dormant('d1', 10), dormant('d2', 120), dormant('arch', 5, { archived: true }), session('cli', { last: NOW - MIN })];

  it('hidden unless the switch is on, but counted', () => {
    const r = panel({ ended });
    expect(ids(r)).toEqual([]);
    expect(r.dormant).toBe(1);
    expect(ids(panel({ ended, filter: { showDormant: true } }))).toEqual(['d1']);
  });

  it('follows the standby window and the ANY and IDLE knob positions; SHOW ALL shows every one', () => {
    expect(ids(panel({ ended, filter: { showDormant: true, standbyStop: 5 } }))).toEqual(['d1', 'd2']);
    expect(ids(panel({ ended, filter: { showDormant: true, status: 'idle' } }))).toEqual(['d1']);
    expect(ids(panel({ ended, filter: { showDormant: true, status: 'busy' } }))).toEqual([]);
    expect(ids(panel({ ended, filter: { showDormant: true, showAll: true } }))).toEqual(['d1', 'd2']);
  });

  it('a session with a live process is never also dormant', () => {
    const r = panel({ live: [live('d1', 'idle', 1)], ended, filter: { showDormant: true } });
    expect(r.tiles.map((t) => [t.id, t.status])).toEqual([['d1', 'idle']]);
  });
});

describe('linked sessions (SY-45)', () => {
  const kid = (id: string, status: LiveStatus, parent: string, sinceMin = 1) => live(id, status, sinceMin, { parent_id: parent });

  it('a child comes right after its parent, marked with it, wherever the status order would put it', () => {
    const r = panel({ live: [live('w', 'waiting', 9), live('p', 'idle', 1), kid('c1', 'busy', 'p'), kid('c2', 'waiting', 'p', 2), live('b', 'busy', 1)] });
    expect(ids(r)).toEqual(['w', 'p', 'c2', 'c1', 'b']);
    expect(r.tiles.find((t) => t.id === 'c1')!.parent).toEqual({ ref: 'claude_code:p', title: 'title p' });
    expect(r.tiles.find((t) => t.id === 'w')!.parent).toBeNull();
  });

  it('the parent keeps its own status and counts its busy and waiting children, shown or not', () => {
    const r = panel({
      live: [live('p', 'idle', 1), kid('c1', 'busy', 'p'), kid('c2', 'busy', 'p'), kid('c3', 'waiting', 'p'), kid('c4', 'idle', 'p', 500)],
      filter: { status: 'idle', standbyStop: 0 },
    });
    const p = r.tiles.find((t) => t.id === 'p')!;
    expect(p.status).toBe('idle');
    expect(p.children).toEqual({ busy: 2, waiting: 1 });
    expect(childText(p.children)).toBe('2 running · 1 waiting');
    expect(childText({ busy: 1, waiting: 0 })).toBe('1 running');
    expect(childText({ busy: 0, waiting: 0 })).toBeNull();
    expect(ids(r)).toEqual(['p']);
  });

  it('a stale child is not counted, as on the dashboard', () => {
    const r = panel({ live: [live('p', 'idle', 1), kid('c1', 'busy', 'p'), { ...kid('c2', 'busy', 'p'), stale: true }] });
    expect(r.tiles.find((t) => t.id === 'p')!.children).toEqual({ busy: 1, waiting: 0 });
  });

  it('a child whose parent is missing, archived, ended or hidden shows as any other tile', () => {
    const r = panel({
      live: [kid('gone', 'busy', 'nobody'), kid('arch', 'idle', 'pa'), kid('end', 'idle', 'pe'), kid('hid', 'busy', 'ph'),
        live('pa', 'idle', 1, { archived: true }), live('ph', 'idle', 999)],
      ended: [session('pe', { last: NOW - 30 * MIN })],
    });
    expect(ids(r)).toEqual(['arch', 'end', 'gone', 'hid']);
    expect(r.tiles.every((t) => t.parent === null)).toBe(true);
    expect(r.tiles.map((t) => tooltip(t)).join('\n')).not.toContain('Started from');
  });

  it('a dormant parent groups its live child, and a pinned one pulls it into the pinned group', () => {
    const d = panel({ live: [live('x', 'idle', 1), kid('c', 'idle', 'd', 2)], ended: [dormant('d', 5)], filter: { showDormant: true } });
    expect(ids(d)).toEqual(['x', 'd', 'c']);
    const p = panel({ live: [live('x', 'waiting', 1), live('p', 'busy', 1), kid('c', 'busy', 'p')], pins: new Set(['p']) });
    expect(ids(p)).toEqual(['p', 'c', 'x']);
  });

  it('grandchildren nest, the same id under another agent is no child, and a loop keeps its tiles', () => {
    const r = panel({
      live: [live('a', 'idle', 1), kid('b', 'idle', 'a', 2), kid('c', 'idle', 'b', 3), live('oc', 'busy', 1, { provider: 'opencode', parent_id: 'a' })],
    });
    expect(ids(r)).toEqual(['a', 'b', 'c', 'oc']);
    expect(r.tiles.find((t) => t.id === 'a')!.children).toEqual({ busy: 0, waiting: 0 });
    const loop = panel({ live: [kid('l1', 'idle', 'l2'), kid('l2', 'busy', 'l1')] });
    expect(ids(loop).sort()).toEqual(['l1', 'l2']);
  });

  it('the tooltip names the parent and the children', () => {
    const r = panel({ live: [live('p', 'idle', 1), kid('c', 'busy', 'p')] });
    expect(tooltip(r.tiles[0])).toContain('\nSessions it started: 1 running\n');
    expect(tooltip(r.tiles[1])).toContain('\nStarted from: title p\n');
  });
});

describe('archive', () => {
  it('archived live sessions show only under SHOW ALL, flagged', () => {
    const rows = [live('a', 'busy', 1, { archived: true, kind: 'code' }), live('b', 'busy', 1)];
    expect(ids(panel({ live: rows }))).toEqual(['b']);
    const all = panel({ live: rows, filter: { showAll: true } });
    expect(all.tiles.find((t) => t.id === 'a')).toMatchObject({ archived: true, archivable: true });
  });

  it('a local archive leaves the panel at once, even pinned; a local unarchive brings it back', () => {
    const rows = [live('a', 'busy', 1, { kind: 'code' }), live('b', 'busy', 1, { archived: true, kind: 'code' })];
    const r = panel({ live: rows, pins: new Set(['a']), archived: new Map([['a', true], ['b', false]]) });
    expect(ids(r)).toEqual(['b']);
  });

  it('archived pinned sessions with no process get no offline tile', () => {
    expect(ids(panel({ ended: [dormant('d', 5, { archived: true })], pins: new Set(['d']) }))).toEqual([]);
    expect(ids(panel({ pins: new Set(['x']), archived: new Map([['x', true]]) }))).toEqual([]);
  });

  it('only sessions with a desktop record can be archived', () => {
    const r = panel({ live: [live('cli', 'busy', 1), live('desk', 'busy', 2, { kind: 'code', instance: 'Claude' })] });
    expect(r.tiles.map((t) => [t.id, t.archivable])).toEqual([['desk', true], ['cli', false]]);
  });
});

describe('source tags', () => {
  it('none when everything comes from one instance and one account', () => {
    const t = sourceTags([session('a', { instance: 'Claude', account_id: 'x1' }), session('b', { instance: 'Claude', account_id: 'x1' })]);
    expect([...t.values()].flat()).toEqual([]);
  });

  it('instance and account letters with distinct slots when there are two of each', () => {
    const t = sourceTags([
      session('a', { instance: 'Claude', account_id: 'ab12' }),
      session('b', { instance: 'Claude-personal', account_id: 'cd34' }),
    ]);
    const provider = 'claude_code';
    expect(t.get(C('a'))).toEqual([
      { text: 'D', slot: 0, kind: 'instance', source: 'Claude', provider, seenIn: [] },
      { text: 'AB', slot: 2, kind: 'account', source: 'ab12', provider, seenIn: ['Claude'] },
    ]);
    expect(t.get(C('b'))).toEqual([
      { text: 'P', slot: 1, kind: 'instance', source: 'Claude-personal', provider, seenIn: [] },
      { text: 'CD', slot: 3, kind: 'account', source: 'cd34', provider, seenIn: ['Claude-personal'] },
    ]);
  });

  it('an agent tag on every tile, Claude Code\'s too, when more than one agent is present (plugin design §9)', () => {
    const t = sourceTags([session('a'), session('o', { provider: 'opencode' })]);
    expect(t.get(C('a'))).toEqual([{ text: 'CC', slot: 0, kind: 'provider', source: 'claude_code', provider: 'claude_code', seenIn: [] }]);
    expect(t.get('opencode:o')).toEqual([{ text: 'OC', slot: 1, kind: 'provider', source: 'opencode', provider: 'opencode', seenIn: [] }]);
    expect([...sourceTags([session('a'), session('b')]).values()].flat()).toEqual([]);
  });

  it('an account tag knows every instance it was seen in', () => {
    const t = sourceTags([
      session('a', { instance: 'Claude', account_id: 'ab12' }),
      session('b', { instance: 'Claude-personal', account_id: 'ab12' }),
      session('c', { instance: 'Claude-personal', account_id: 'cd34' }),
    ]);
    expect(t.get(C('a'))?.find((g) => g.kind === 'account')?.seenIn).toEqual(['Claude', 'Claude-personal']);
    expect(t.get(C('c'))?.find((g) => g.kind === 'account')?.seenIn).toEqual(['Claude-personal']);
  });

  it('a tag\'s letters are the row\'s own (its provider made them), and a row without them gets none', () => {
    const t = sourceTags([
      session('a', { instance: 'one', instance_tag: 'Q', account_id: 'x', account_tag: 'ZZ' }),
      session('b', { instance: 'two', instance_tag: null, account_id: 'y', account_tag: null }),
    ]);
    expect(t.get(C('a'))!.map((g) => g.text)).toEqual(['Q', 'ZZ']);
    expect(t.get(C('b'))).toEqual([]);
  });
});

const ACCT_A = 'ab12ef00-0000-4000-8000-000000000001';
const ACCT_B = 'cd34ef00-0000-4000-8000-000000000002';

describe('tag legend', () => {
  // Two instances, an account each, and an opencode session: every kind of tag at once.
  const rows = [
    live('w', 'busy', 1, { kind: 'code', instance: 'Claude', account_id: ACCT_A }),
    live('p', 'idle', 2, { kind: 'code', instance: 'Claude-personal', account_id: ACCT_B }),
    live('o', 'busy', 3, { provider: 'opencode' }),
  ];
  const result = panel({ live: rows });
  const tiles = result.tiles;
  const legend = result.legend;

  it('lists each tag on the tiles once, in colour-slot order, with its colour slot', () => {
    expect(legend.map((e) => [e.tag.text, e.tag.kind, e.tag.slot])).toEqual([
      ['D', 'instance', 0], ['P', 'instance', 1], ['AB', 'account', 2], ['CD', 'account', 3], ['CC', 'provider', 4], ['OC', 'provider', 5],
    ]);
    expect(legend.every((e) => e.onTile)).toBe(true);
    // The same tag on two tiles is listed once.
    expect(tagLegend([...tiles, ...tiles].map((t) => t.tags), tiles)).toEqual(legend);
  });

  it('gives six tags six colours: no slot for a kind that isn\'t shown', () => {
    const palette = ['c0', 'c1', 'c2', 'c3', 'c4', 'c5'];
    expect(new Set(legend.map((e) => palette[e.tag.slot % palette.length])).size).toBe(6);
    // One instance (no instance tags): the accounts start at slot 0, the agents after them.
    const one = sourceTags([
      session('a', { instance: 'Claude', account_id: 'ab12' }), session('b', { instance: 'Claude', account_id: 'cd34' }),
      session('c', { provider: 'agy' }), session('d', { provider: 'opencode' }),
    ]);
    expect([...one.values()].flat().map((g) => [g.text, g.slot])).toEqual([['AB', 0], ['CC', 3], ['CD', 1], ['CC', 3], ['AGY', 2], ['OC', 4]]);
  });

  it('names the instance folder behind an instance tag', () => {
    const [d, p] = legend;
    expect(d.name).toBe('Claude desktop instance “Claude”');
    expect(d.detail).toContain('default Claude data folder');
    expect(p.name).toBe('Claude desktop instance “Claude-personal”');
    expect(p.detail).toContain('“Claude-personal”');
  });

  it('says plainly that an account tag is an account id prefix, and which instances its sessions were found in', () => {
    const ab = legend.find((e) => e.tag.text === 'AB')!;
    expect(ab.name).toBe('Claude account ab12ef00…');
    expect(ab.detail).toContain('first two characters of the account id');
    expect(ab.detail).toContain('Sessions found in the “Claude” instance.');
    expect(legend.find((e) => e.tag.text === 'CD')!.detail).toContain('Sessions found in the “Claude-personal” instance.');
    const both = describeTag({ text: 'AB', slot: 0, kind: 'account', source: ACCT_A, provider: 'claude_code', seenIn: ['Claude', 'Claude-personal'] });
    expect(both.detail).toContain('Sessions found in the “Claude” and “Claude-personal” instances.');
    // A short id is shown whole, and an account seen nowhere says nothing about where.
    const short = describeTag({ text: 'XY', slot: 0, kind: 'account', source: 'xy9', provider: 'claude_code', seenIn: [] });
    expect(short.name).toBe('Claude account xy9');
    expect(short.detail).not.toContain('Sessions found');
  });

  it('names the agent behind a provider tag', () => {
    const oc = legend.find((e) => e.tag.text === 'OC')!;
    expect(oc.name).toBe('opencode');
    expect(oc.detail).toBe('Sessions run by opencode.');
    expect(legend.find((e) => e.tag.text === 'CC')!.name).toBe('Claude Code');
    expect(describeTag({ text: 'AGY', slot: 0, kind: 'provider', source: 'agy', provider: 'agy', seenIn: [] }).name).toBe('agy');
  });

  it('is empty when no tile has a tag', () => {
    expect(panel({ live: [live('a', 'busy', 1), live('b', 'idle', 1)] }).legend).toEqual([]);
  });

  it('lists tags only hidden sessions have, marked as on no tile', () => {
    // The Claude-personal session is idle, so the BUSY knob hides it: every tile shows D, and the
    // legend still says what P is and why D shows.
    const r = panel({ live: rows, filter: { status: 'busy' } });
    expect(r.tiles.map((t) => t.id).sort()).toEqual(['o', 'w']);
    expect(r.legend.map((e) => [e.tag.text, e.onTile])).toEqual([
      ['D', true], ['P', false], ['AB', true], ['CD', false], ['CC', true], ['OC', true],
    ]);
  });

  it('leaves out ended sessions that could have no tile: archived, or dormant past the standby window', () => {
    const lone = [live('w', 'busy', 1, { kind: 'code', instance: 'Claude', account_id: ACCT_A })];
    const archived = dormant('a', 5, { instance: 'Claude-personal', archived: true });
    const old = dormant('o', 2 * 60, { instance: 'Claude-personal' }); // the default window is 1h
    expect(panel({ live: lone, ended: [archived, old] }).legend).toEqual([]);
    // SHOW ALL shows every dormant session, so the old one counts then; the archived one never.
    expect(panel({ live: lone, ended: [archived, old], filter: { showAll: true } }).legend.map((e) => e.tag.text)).toEqual(['D', 'P']);
    // An archived pinned session that ended gets no offline tile either.
    expect(panel({ live: lone, ended: [archived], pins: new Set(['a']) }).legend).toEqual([]);
  });

  it('counts dormant sessions with DORMANT off, and pinned sessions that ended', () => {
    const lone = [live('w', 'busy', 1, { kind: 'code', instance: 'Claude', account_id: ACCT_A })];
    const asleep = dormant('d', 5, { instance: 'Claude-personal', account_id: ACCT_A });
    const r = panel({ live: lone, ended: [asleep] });
    expect(r.tiles.map((t) => t.id)).toEqual(['w']);
    expect(r.legend.map((e) => [e.tag.text, e.onTile])).toEqual([['D', true], ['P', false]]);
    // An ended pinned CLI session from another agent.
    const pinnedOc = session('x', { provider: 'opencode', last: NOW - 5 * MIN });
    const p = panel({ live: lone, ended: [pinnedOc], pins: new Set(['opencode:x']), filter: { showPinned: false } });
    expect(p.legend.map((e) => [e.tag.text, e.onTile])).toEqual([['CC', true], ['OC', false]]);
  });

  it('documents every kind of tag, and that hidden and dormant sessions count', () => {
    const kinds = tagKinds();
    expect(kinds.map((k) => k.kind)).toEqual(['instance', 'account', 'provider']);
    for (const k of kinds) expect(k.text).toContain('the sessions the panel counts');
    expect(kinds[2]).toEqual({
      kind: 'provider', title: 'Agent: CC, OC, AGY',
      text: 'Shown when the sessions the panel counts come from more than one agent, then on every tile: CC for Claude Code, OC for opencode and AGY for agy.',
    });
    expect(TAG_COUNTED).toMatch(/hidden by a filter or not.*dormant/);
  });

  it('the skins\' tile tooltip leaves the tags to that line', () => {
    const w = tiles.find((t) => t.id === 'w')!;
    const tip = withTagLine(tooltip(w), w.tags);
    expect(tip.split('\n')[1]).toBe('proj · busy');
    expect(tip.split('\n')[2]).toBe('Tags: D = desktop instance Claude · AB = account ab12ef00… · CC = Claude Code');
  });

  it('adds a tag line to a tile tooltip, before what a click does', () => {
    const w = tiles.find((t) => t.id === 'w')!;
    expect(withTagLine('title\nproj · busy\nClick to open in Claude', w.tags)).toBe(
      'title\nproj · busy\nTags: D = desktop instance Claude · AB = account ab12ef00… · CC = Claude Code\nClick to open in Claude',
    );
    const o = tiles.find((t) => t.id === 'o')!;
    expect(withTagLine('one line', o.tags)).toBe('one line\nTags: OC = opencode');
    expect(withTagLine('a\nb', [])).toBe('a\nb');
  });
});

describe('filter persistence and controls', () => {
  it('parses what it saved and falls back field by field', () => {
    const f: Filter = { showAll: true, status: 'idle', standbyStop: 7, showPinned: false, showDormant: true };
    expect(parseFilter(JSON.stringify(f))).toEqual(f);
    expect(parseFilter(null)).toEqual(DEFAULT_FILTER);
    expect(parseFilter('{bad')).toEqual(DEFAULT_FILTER);
    expect(parseFilter(JSON.stringify({ status: 'nope', standbyStop: 99, showAll: 'yes' })))
      .toEqual({ ...DEFAULT_FILTER, standbyStop: STANDBY_STOPS.length - 1 });
  });

  it('standby labels and cutoffs', () => {
    expect(STANDBY_STOPS.map((_, i) => standbyLabel(i))).toEqual(['5m', '15m', '30m', '1h', '2h', '4h', '8h', '24h', '3d', '7d', '∞']);
    expect(standbyCutoffMs(DEFAULT_FILTER)).toBe(60 * MIN);
    expect(standbyCutoffMs({ ...DEFAULT_FILTER, standbyStop: 10 })).toBeNull();
    expect(endedFrom(DEFAULT_FILTER, NOW)).toBe(NOW - 60 * MIN);
    expect(endedFrom({ ...DEFAULT_FILTER, showAll: true }, NOW)).toBeNull();
  });

  it('the knob clicks round, turns clamp', () => {
    expect(clickKnob('any', false)).toBe('waiting');
    expect(clickKnob('busy', false)).toBe('any');
    expect(clickKnob('any', true)).toBe('busy');
    expect(turnKnob('idle', 5)).toBe('busy');
    expect(turnKnob('waiting', -3)).toBe('any');
  });
});

describe('clocks and redraws', () => {
  it('hours and minutes', () => {
    expect(clock(NOW - 4 * MIN - 59_000, NOW)).toBe('00:04');
    expect(clock(NOW - 64 * MIN, NOW)).toBe('01:04');
    expect(clock(NOW + 5000, NOW)).toBe('00:00');
  });

  it('no tiles and nothing near a cutoff: no timer', () => {
    expect(nca([], { live: [], ended: [], filter: DEFAULT_FILTER, now: NOW, pins: new Set(), holds: new Map(), archived: new Map() })).toBeNull();
  });

  it('the next minute flip of any clock', () => {
    const rows = [live('a', 'busy', 0.5), live('b', 'waiting', 2.25)];
    const r = panel({ live: rows });
    expect(nca(r.tiles, { live: rows, ended: [], filter: DEFAULT_FILTER, now: NOW, pins: new Set(), holds: new Map(), archived: new Map() })).toBe(NOW + 30_000);
  });

  it('an idle session about to cross the standby cutoff', () => {
    const rows = [live('i', 'idle', 59.9)];
    const filter = DEFAULT_FILTER;
    const at = nca([], { live: rows, ended: [], filter, now: NOW, pins: new Set(), holds: new Map(), archived: new Map() });
    expect(at).toBe(NOW - 59.9 * MIN + 60 * MIN + 1);
    expect(ids(buildPanel({ live: rows, ended: [], pins: new Set(), holds: new Map(), archived: new Map(), pinCache: {}, filter, now: at! }))).toEqual([]);
  });

  it('no cutoff wake-ups where the cutoff decides nothing (WAIT, BUSY, SHOW ALL, pinned)', () => {
    const rows = [live('i', 'idle', 59.9)];
    const at = (f: Partial<Filter>, pins = new Set<string>()) =>
      nca([], { live: rows, ended: [], filter: { ...DEFAULT_FILTER, ...f }, now: NOW, pins, holds: new Map(), archived: new Map() });
    expect(at({ status: 'waiting' })).toBeNull();
    expect(at({ status: 'busy' })).toBeNull();
    expect(at({ showAll: true })).toBeNull();
    expect(at({}, new Set(['i']))).toBeNull();
    expect(at({ status: 'idle' })).not.toBeNull();
  });

  it('archived idle sessions wake nothing; neither does a local archive', () => {
    const at = (rows: LiveRow[], archived = new Map<string, boolean>()) =>
      nca([], { live: rows, ended: [], filter: DEFAULT_FILTER, now: NOW, pins: new Set(), holds: new Map(), archived });
    expect(at([live('i', 'idle', 59.9, { archived: true })])).toBeNull();
    expect(at([live('i', 'idle', 59.9)], new Map([['i', true]]))).toBeNull();
    expect(at([live('i', 'idle', 59.9, { archived: true })], new Map([['i', false]]))).not.toBeNull();
  });

  it('a dormant session about to leave the standby window, and the ones that never would', () => {
    const at = (ended: SessionRow[], over: Partial<Pick<PanelInput, 'live' | 'pins' | 'archived'>> = {}, f: Partial<Filter> = {}) =>
      nca([], { live: [], ended, filter: { ...DEFAULT_FILTER, ...f }, now: NOW, pins: new Set(), holds: new Map(), archived: new Map(), ...over });
    const d = dormant('d', 59.5);
    // DORMANT off still counts it in the strip, so the crossing matters either way.
    expect(at([d])).toBe(NOW + 0.5 * MIN + 1);
    expect(at([d], {}, { showDormant: true })).toBe(NOW + 0.5 * MIN + 1);
    expect(at([d], { pins: new Set(['d']) })).toBeNull();
    expect(at([d], { archived: new Map([['d', true]]) })).toBeNull();
    expect(at([dormant('d', 59.5, { archived: true })])).toBeNull();
    expect(at([d], { live: [live('d', 'busy', 1)] })).toBeNull();
    expect(at([dormant('n', 0, { last: null, created: null })])).toBeNull();
    expect(at([dormant('old', 90)])).toBeNull();
    expect(at([d], {}, { status: 'busy' })).toBeNull();
    expect(at([d], {}, { showAll: true })).toBeNull();
  });

  it('no clock, and no clock wake-up, when the start time is unknown', () => {
    const r = panel({
      live: [live('l', 'busy', 0, { status_since: null, last: null, started: null })],
      ended: [dormant('d', 0, { last: null, created: null })],
      pins: new Set(['gone']),
      filter: { showDormant: true, standbyStop: STANDBY_STOPS.length - 1 },
    });
    expect(r.tiles.map((t) => [t.id, t.status, t.since])).toEqual([['gone', 'offline', null], ['l', 'busy', null], ['d', 'dormant', null]]);
    expect(nca(r.tiles, { live: [], ended: [], filter: DEFAULT_FILTER, now: NOW, pins: new Set(), holds: new Map(), archived: new Map() })).toBeNull();
    // A dormant row with no time is outside any finite window.
    expect(r.dormant).toBe(1);
    expect(panel({ ended: [dormant('d', 0, { last: null, created: null })] }).dormant).toBe(0);
  });

  it('a pinned session whose process just went is stamped then, for its offline clock', () => {
    const cache = { [C('p')]: { title: 'T', project: 'P', lastSeen: NOW - 180 * MIN, provider: 'claude_code' } };
    const c = updatePinCache(cache, new Set([C('p')]), [], NOW, [C('p')]);
    expect(c[C('p')].lastSeen).toBe(NOW);
    expect(updatePinCache(cache, new Set([C('p')]), [], NOW, [])).toBe(cache);
  });

  it('header counts', () => {
    const r = panel({ live: [live('w', 'waiting', 1), live('e', 'error', 1), live('b', 'busy', 1)], ended: [dormant('d', 1)], filter: { showDormant: true } });
    expect(summary(r.tiles)).toMatchObject({ waiting: 1, busy: 1, other: 1, dormant: 1, online: 3 });
  });
});

describe('holds (SY-42)', () => {
  const held = (...ids: [string, number, string?][]) =>
    new Map<string, Hold>(ids.map(([id, atMin, note]) => [id, { at: NOW - atMin * MIN, note: note ?? null }]));

  it('a held idle session is a held tile, clocked from its hold, after idle and before busy', () => {
    const r = panel({
      live: [live('b', 'busy', 1), live('h2', 'idle', 30), live('h1', 'idle', 30), live('i', 'idle', 1), live('w', 'waiting', 1)],
      holds: held(['h1', 20, 'review'], ['h2', 5]),
    });
    expect(r.tiles.map((t) => [t.id, t.status])).toEqual([['w', 'waiting'], ['i', 'idle'], ['h1', 'held'], ['h2', 'held'], ['b', 'busy']]);
    const h1 = r.tiles.find((t) => t.id === 'h1')!;
    expect([h1.since, h1.held, h1.holdNote]).toEqual([NOW - 20 * MIN, true, 'review']);
    expect(r.tiles.find((t) => t.id === 'i')).toMatchObject({ held: false, holdNote: null });
  });

  it('a held busy, waiting or error session keeps its status and shows the hold as pending', () => {
    const r = panel({ live: [live('b', 'busy', 1), live('w', 'waiting', 1)], holds: held(['b', 5, 'x'], ['w', 5]) });
    expect(r.tiles.map((t) => [t.id, t.status, t.held])).toEqual([['w', 'waiting', true], ['b', 'busy', true]]);
    expect(tooltip(r.tiles[1]).split('\n')[1]).toBe('proj · busy · held (x)');
  });

  it('the standby slider never hides a held session, live or dormant; DORMANT off neither', () => {
    const r = panel({
      live: [live('h', 'idle', 600)],
      ended: [dormant('hd', 600), dormant('d', 600), dormant('d2', 5)],
      holds: held(['h', 500], ['hd', 550]),
      filter: { standbyStop: 0 },
    });
    expect(r.tiles.map((t) => [t.id, t.status])).toEqual([['hd', 'held'], ['h', 'held']]); // longest held first
    expect(r.hidden).toBe(0);
    // The strip's dormant count leaves held ones out.
    expect(panel({ ended: [dormant('hd', 5), dormant('d', 5)], holds: held(['hd', 1]) }).dormant).toBe(1);
  });

  it('held shows at the ANY and IDLE knob positions only, and with SHOW ALL', () => {
    const inp = { live: [live('h', 'idle', 1)], ended: [dormant('hd', 1)], holds: held(['h', 1], ['hd', 1]) };
    expect(ids(panel({ ...inp, filter: { status: 'idle' } }))).toEqual(['h', 'hd']);
    expect(ids(panel({ ...inp, filter: { status: 'waiting' } }))).toEqual([]);
    expect(ids(panel({ ...inp, filter: { status: 'busy' } }))).toEqual([]);
    expect(ids(panel({ ...inp, filter: { status: 'busy', showAll: true } }))).toEqual(['h', 'hd']);
  });

  it('only a tile with a row behind it can be held (not one from the pin cache alone)', () => {
    const r = panel({
      live: [live('l', 'busy', 1)], ended: [dormant('p', 90)], pins: new Set(['p', 'gone']),
      pinCache: { gone: { title: 'Gone', project: 'P', lastSeen: NOW - MIN } },
    });
    expect(Object.fromEntries(r.tiles.map((t) => [t.id, t.holdable]))).toEqual({ gone: false, p: true, l: true });
  });

  it('a pinned dormant held session is held, not offline; an archived one has no tile', () => {
    const r = panel({ ended: [dormant('p', 90), dormant('a', 1, { archived: true })], pins: new Set(['p']), holds: held(['p', 30, 'n'], ['a', 1]) });
    expect(r.tiles.map((t) => [t.id, t.status, t.since, t.holdNote])).toEqual([['p', 'held', NOW - 30 * MIN, 'n']]);
  });

  it('a held session wakes no standby timer', () => {
    const at = (ended: SessionRow[], rows: LiveRow[]) =>
      nca([], { live: rows, ended, filter: DEFAULT_FILTER, now: NOW, pins: new Set(), holds: held(['i', 1], ['d', 1]), archived: new Map() });
    expect(at([], [live('i', 'idle', 59.9)])).toBeNull();
    expect(at([dormant('d', 59.5)], [])).toBeNull();
  });

  it('the header counts held apart, not online', () => {
    const r = panel({ live: [live('h', 'idle', 1), live('i', 'idle', 1)], ended: [dormant('hd', 1)], holds: held(['h', 1], ['hd', 1]) });
    expect(summary(r.tiles)).toMatchObject({ idle: 1, held: 2, online: 1 });
  });

  it('server holds come from meta (a live row\'s wins); overrides apply and settle', () => {
    const meta = (held_at: number | null, hold_note: string | null = null) =>
      ({ pinned: false, done: false, tags: [], note: '', updated: 1, ...(held_at === null ? {} : { held_at }), ...(hold_note ? { hold_note } : {}) });
    const server = serverHolds(
      { sessions: [live('a', 'idle', 1, { meta: meta(null) }), live('b', 'idle', 1, { meta: meta(5, 'n') })] },
      [session('a', { meta: meta(1) }), session('c', { meta: meta(2) }), session('d')],
    );
    expect([...server]).toEqual([[C('c'), { at: 2, note: null }], [C('b'), { at: 5, note: 'n' }]]);
    const over = new Map<string, Hold | null>([[C('b'), { at: 99, note: 'new' }], [C('c'), null], [C('e'), { at: 99, note: null }]]);
    const eff = applyHoldOverrides(server, over);
    // A pending note keeps the server's hold time; a new hold takes the click's.
    expect([...eff]).toEqual([[C('b'), { at: 5, note: 'new' }], [C('e'), { at: 99, note: null }]]);
    // A pending hold with no note keeps the server's note, and settles whatever note it has.
    const keep = new Map<string, Hold | null>([[C('b'), { at: 99, note: null }]]);
    expect(applyHoldOverrides(server, keep).get(C('b'))).toEqual({ at: 5, note: 'n' });
    expect(settleHolds(keep, server).size).toBe(0);
    expect(applyHoldOverrides(server, new Map())).toBe(server);
    const settled = settleHolds(over, new Map([[C('b'), { at: 5, note: 'new' }], [C('e'), { at: 7, note: null }]]));
    expect([...settled.keys()]).toEqual([]);
    const pending = settleHolds(over, server);
    expect([...pending.keys()]).toEqual([C('b'), C('c'), C('e')]);
    expect(pending).toBe(over);
  });
});

describe('titles', () => {
  it('title, else the folder (worktrees folded), else the id', () => {
    expect(titleOf({ id: 'x', title: '  ', cwd: '/p/repo/.claude/worktrees/wt' })).toBe('repo');
    expect(titleOf({ id: 'x', title: null, cwd: null })).toBe('x');
  });

  it('folds the worktree dirs the registry names, not a fixed one', () => {
    setRegistry({ worktree_dirs: ['.trees'] });
    expect(titleOf({ id: 'x', title: null, cwd: '/p/repo/.trees/wt' })).toBe('repo');
    expect(titleOf({ id: 'x', title: null, cwd: '/p/repo/.claude/worktrees/wt' })).toBe('wt');
  });
});
