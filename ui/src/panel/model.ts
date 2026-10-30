// Panel state as pure functions (no DOM, no transport), so it can be unit-tested: which sessions
// get a tile and in what order, the control strip's filters, pins, holds, dormant and offline
// tiles, source tags, and when the clocks next need a redraw. The rules follow session-tiles'
// VisibilityRules.swift, TileFilter and PinStore; differences are noted where they occur.
import type { LiveResponse, LiveRow, LiveStatus, OpenTarget, ProviderId, ProviderInfo, SessionRow } from '../api';
import { parseRef, providerInfo, refOf, registry, type Registry } from '../registry';

/** A tile's status: a live status, held, or one of session-tiles' two "asleep" states.
 *  held (SY-42): an idle or dormant session the user marked as waiting on something Switchyard
 *  can't see. dormant: a Claude desktop session with no running process. offline: a pinned session
 *  whose process has gone. */
export type TileStatus = LiveStatus | 'held' | 'dormant' | 'offline';

/** Status knob positions, in knob order. */
export const KNOB = ['any', 'waiting', 'idle', 'busy'] as const;
export type Knob = (typeof KNOB)[number];
export const KNOB_LABEL: Record<Knob, string> = { any: 'ANY', waiting: 'WAIT', idle: 'IDLE', busy: 'BUSY' };

/** How long an idle (standby) or dormant session stays visible, in minutes; null keeps it forever. */
export const STANDBY_STOPS: (number | null)[] = [5, 15, 30, 60, 120, 240, 480, 1440, 4320, 10080, null];
export const DEFAULT_STANDBY_STOP = 3; // 1h

/** What the control strip is set to (session-tiles TileFilter). */
export interface Filter {
  /** Every live session, ignoring the status knob and the standby slider. */
  showAll: boolean;
  status: Knob;
  /** Index into STANDBY_STOPS. */
  standbyStop: number;
  /** Off: pinned tiles are hidden, offline ones included (SHOW ALL still shows live pinned ones). */
  showPinned: boolean;
  /** Adds dormant tiles, within the standby window, for the ANY and IDLE knob positions. */
  showDormant: boolean;
}

export const DEFAULT_FILTER: Filter = {
  showAll: false, status: 'any', standbyStop: DEFAULT_STANDBY_STOP, showPinned: true, showDormant: false,
};

/** A filter read back from storage; anything missing or malformed takes the default. */
export function parseFilter(raw: string | null | undefined): Filter {
  let o: Record<string, unknown> = {};
  try {
    const v = raw ? JSON.parse(raw) : null;
    if (v && typeof v === 'object' && !Array.isArray(v)) o = v;
  } catch { /* corrupt: defaults */ }
  const bool = (k: keyof Filter) => (typeof o[k] === 'boolean' ? (o[k] as boolean) : (DEFAULT_FILTER[k] as boolean));
  const stop = o.standbyStop;
  return {
    showAll: bool('showAll'),
    status: KNOB.includes(o.status as Knob) ? (o.status as Knob) : DEFAULT_FILTER.status,
    standbyStop: Number.isInteger(stop) ? clampStop(stop as number) : DEFAULT_FILTER.standbyStop,
    showPinned: bool('showPinned'),
    showDormant: bool('showDormant'),
  };
}

export const clampStop = (i: number) => Math.min(Math.max(i, 0), STANDBY_STOPS.length - 1);

/** The standby cutoff in ms, or null for ∞. */
export function standbyCutoffMs(f: Filter): number | null {
  const m = STANDBY_STOPS[clampStop(f.standbyStop)];
  return m === null ? null : m * 60_000;
}

/** "5m", "1h", "24h", "3d", "∞" (session-tiles TileFilter.standbyLabel). */
export function standbyLabel(stop: number): string {
  const m = STANDBY_STOPS[clampStop(stop)];
  if (m === null) return '∞';
  if (m > 1440) return `${m / 1440}d`;
  return m < 60 ? `${m}m` : `${m / 60}h`;
}

/** The knob turned by `step` detents, clamped (scroll, drag and arrow keys). */
export function turnKnob(k: Knob, step: number): Knob {
  const i = Math.min(Math.max(KNOB.indexOf(k) + step, 0), KNOB.length - 1);
  return KNOB[i];
}

/** A click turns the knob one detent and wraps; Alt/Option turns it back (session-tiles Knob). */
export function clickKnob(k: Knob, back: boolean): Knob {
  const n = KNOB.length;
  return KNOB[(KNOB.indexOf(k) + (back ? n - 1 : 1)) % n];
}

/** Whether the standby slider has any effect (session-tiles dims it otherwise). */
export const standbyLive = (f: Filter) => !f.showAll && (f.status === 'any' || f.status === 'idle');

// ---- tiles

/** What a source tag stands for: the agent's instance (Claude's desktop data folder), its account,
 *  or the agent. */
export type TagKind = 'instance' | 'account' | 'provider';

/** A source tag: which desktop instance, account or agent a tile belongs to. `slot` picks the
 *  skin's colour. */
export interface SourceTag {
  text: string;
  slot: number;
  kind: TagKind;
  /** The value behind the tag: the instance's name, the whole account id, or the provider. */
  source: string;
  /** The provider whose wording describes it (for a provider tag, `source` again). */
  provider: ProviderId;
  /** Account tags: the desktop instances whose sessions use the account, sorted; else empty. */
  seenIn: string[];
}

export interface Tile {
  /** The session's ref (`provider:id`, refOf), or a bare id for a pin the migration couldn't
   *  place: the key of its pin, hold and archive flag. */
  ref: string;
  id: string;
  status: TileStatus;
  title: string;
  project: string;
  /** Epoch ms the tile's clock counts from: when the status began (live), the last activity
   *  (dormant), or when the session was last seen (offline). null when unknown: no clock. */
  since: number | null;
  waitingFor: string | null;
  errorKind: string | null;
  resetsAt: number | null;
  /** The stored pin (with the user's pending change), whatever the PINNED switch says: the badge
   *  shows it and a click flips it. */
  pinned: boolean;
  /** The stored hold (with the user's pending change): the hold badge shows it. A busy, waiting
   *  or error tile can be held too (its status shows until it is idle). */
  held: boolean;
  /** What the hold waits on; null when not held or held without a note. */
  holdNote: string | null;
  /** A row is behind the tile (live or ended), so it can be held: a pinned tile drawn from the pin
   *  cache alone has no hold badge, as a hold the backend never reports would stay pending. */
  holdable: boolean;
  /** The desktop record's archive flag; archived tiles only show under SHOW ALL. */
  archived: boolean;
  /** The row says it can be archived (`archivable`, its provider's archive capability). */
  archivable: boolean;
  /** The engine stopped refreshing live rows (LiveRow.stale). */
  stale: boolean;
  /** null for a pin with no provider (a bare ref): no agent tag, no Open. */
  provider: ProviderId | null;
  /** Where a click opens it (the row's `open_via`). */
  openVia: OpenTarget;
  tags: SourceTag[];
  /** The tile of the session that started this one (SY-45), when the panel shows it: this tile
   *  comes right after it. null otherwise, and then it shows as any other tile. */
  parent: { ref: string; title: string } | null;
  /** The sessions it started that are busy or waiting now (SY-45), shown or not. Its own status
   *  stays its own: an idle parent with a busy child is idle. */
  children: ChildCount;
}

/** How many of a session's children are busy and how many are waiting. */
export interface ChildCount { busy: number; waiting: number }

const NO_CHILDREN: ChildCount = { busy: 0, waiting: 0 };

/** The ref of the session that started `r` (`parent_id`, the same provider's), or null. */
export const parentRefOf = (r: Pick<SessionRow, 'provider' | 'parent_id'>): string | null =>
  r.parent_id ? refOf({ provider: r.provider, id: r.parent_id }) : null;

/** Busy and waiting children per parent ref, from the live rows; a stale row's status isn't counted. */
export function childCounts(live: Pick<LiveRow, 'provider' | 'parent_id' | 'status' | 'stale'>[]): Map<string, ChildCount> {
  const out = new Map<string, ChildCount>();
  for (const r of live) {
    const p = parentRefOf(r);
    if (!p || r.stale || (r.status !== 'busy' && r.status !== 'waiting')) continue;
    const c = out.get(p) ?? { busy: 0, waiting: 0 };
    out.set(p, { ...c, [r.status]: c[r.status] + 1 });
  }
  return out;
}

/** "1 running", "2 running · 1 waiting": a parent's busy and waiting children; null with none. */
export function childText(c: ChildCount): string | null {
  const parts = [c.busy && `${c.busy} running`, c.waiting && `${c.waiting} waiting`].filter(Boolean);
  return parts.length ? parts.join(' · ') : null;
}

/** Tiles with each child right after its parent's tile (and the children before it), recursively,
 *  and marked with it; every other tile keeps its place. `parents` maps a tile's ref to its
 *  parent's ref. A loop of parents (not expected) can't recurse: each tile is placed once, the loop's first tile
 *  where it was and the rest after it. */
export function groupChildren(tiles: Tile[], parents: Map<string, string>): Tile[] {
  const byRef = new Map(tiles.map((t) => [t.ref, t]));
  const kids = new Map<string, Tile[]>();
  const under = (t: Tile) => {
    const p = parents.get(t.ref);
    return p !== undefined && p !== t.ref && byRef.has(p) ? p : null;
  };
  for (const t of tiles) {
    const p = under(t);
    if (p) kids.set(p, [...(kids.get(p) ?? []), t]);
  }
  const out: Tile[] = [];
  const placed = new Set<string>();
  const place = (t: Tile, parent: Tile | null) => {
    if (placed.has(t.ref)) return;
    placed.add(t.ref);
    out.push(parent ? { ...t, parent: { ref: parent.ref, title: parent.title } } : t);
    for (const k of kids.get(t.ref) ?? []) place(k, t);
  };
  for (const t of tiles) if (!under(t)) place(t, null);
  for (const t of tiles) place(t, null);
  return out;
}

/** What's remembered about a pinned session so its tile can stay up after its process ends
 *  (session-tiles PinnedSession). A display cache only; the pin itself lives in the backend. */
export interface PinInfo {
  title: string;
  project: string;
  /** Its provider and where it opens, so an ended pinned tile keeps its agent tag and Open. Missing
   *  in an entry from before provider refs (keyed by the bare id) until updatePinCache rekeys it. */
  provider?: ProviderId;
  openVia?: OpenTarget;
  /** When its process was last seen; null when it was pinned asleep with no known time (no clock). */
  lastSeen: number | null;
}

/** Tile order by status (session-tiles SessionStatus: waiting, idle, busy, unknown, dormant,
 *  offline). Switchyard adds error, which session-tiles didn't have: after busy; and held (SY-42):
 *  after idle. */
const RANK: Record<TileStatus, number> = { waiting: 0, idle: 1, held: 2, busy: 3, error: 4, unknown: 5, dormant: 6, offline: 7 };

/** A folder's last segment, with a worktree folded into its project (`<project>/<dir>/<name>`
 *  for each of the registry's worktree dirs). */
const lastSegment = (p: string | null | undefined, dirs = registry().worktreeDirs) => {
  if (!p) return '';
  let cut = p.replace(/\/+$/, '');
  for (const d of dirs) {
    const at = cut.indexOf(`/${d.replace(/^\/+|\/+$/g, '')}/`);
    if (at >= 0) cut = cut.slice(0, at);
  }
  return cut.slice(cut.lastIndexOf('/') + 1);
};

/** Title shown on a tile: the session's title, else its folder, else its id. */
export function titleOf(r: Pick<SessionRow, 'id' | 'title' | 'cwd'>): string {
  return r.title?.trim() || lastSegment(r.cwd) || r.id;
}

/** Project shown on a tile: the session's project, else its folder (worktrees folded). */
export function projectOf(r: Pick<SessionRow, 'project' | 'cwd'>): string {
  return r.project || lastSegment(r.cwd) || '';
}

type TagSource = Pick<SessionRow, 'id' | 'instance' | 'account_id' | 'provider' | 'instance_tag' | 'account_tag'>;

/** Source tags per session ref. As in session-tiles, a kind of tag only appears when there is more
 *  than one of it: instances when sessions come from two instances, accounts when from two
 *  accounts; the provider makes each tag's letters (`instance_tag`, `account_tag`). Switchyard adds
 *  an agent tag when more than one agent has sessions, then on every tile (plugin design §9).
 *  Every distinct value gets its own colour slot, the same on every tile. */
export function sourceTags(rows: TagSource[], reg: Registry = registry()): Map<string, SourceTag[]> {
  const distinct = (xs: (string | null)[]) => [...new Set(xs.filter((x): x is string => !!x))].sort();
  const instances = distinct(rows.map((r) => r.instance));
  const accounts = distinct(rows.map((r) => r.account_id));
  const providers = distinct(rows.map((r) => r.provider));
  const byInstance = instances.length > 1, byAccount = accounts.length > 1, byProvider = providers.length > 1;
  // Colour slots run over the tags actually drawn, so N tags take N slots and the colours only repeat
  // once a skin's run out: no slots for a kind that isn't shown.
  const accountBase = byInstance ? instances.length : 0;
  const providerBase = accountBase + (byAccount ? accounts.length : 0);
  // Where each account was seen, so its tag can say which instances' sessions use it.
  const seenIn = new Map<string, string[]>();
  if (byAccount) for (const a of accounts) seenIn.set(a, distinct(rows.filter((r) => r.account_id === a).map((r) => r.instance)));
  const out = new Map<string, SourceTag[]>();
  for (const r of rows) {
    const ref = refOf(r);
    if (out.has(ref)) continue;
    const t: SourceTag[] = [];
    if (byInstance && r.instance && r.instance_tag) {
      t.push({
        text: r.instance_tag, slot: instances.indexOf(r.instance), kind: 'instance', source: r.instance, provider: r.provider, seenIn: [],
      });
    }
    if (byAccount && r.account_id && r.account_tag) {
      t.push({
        text: r.account_tag, slot: accountBase + accounts.indexOf(r.account_id), kind: 'account',
        source: r.account_id, provider: r.provider, seenIn: seenIn.get(r.account_id) ?? [],
      });
    }
    if (byProvider) {
      t.push({
        text: providerInfo(r.provider, reg)?.tag ?? r.provider.toUpperCase(), slot: providerBase + providers.indexOf(r.provider),
        kind: 'provider', source: r.provider, provider: r.provider, seenIn: [],
      });
    }
    out.set(ref, t);
  }
  return out;
}

// ---- what the tags mean (SY-23)

/** An account is shown by the start of its id (an agent's data may name no account). */
const shortId = (id: string) => (id.length > 8 ? `${id.slice(0, 8)}…` : id);

/** The value a tag's wording puts for `{source}`: an account id shortened. */
const shown = (g: SourceTag) => (g.kind === 'account' ? shortId(g.source) : g.source);

const wordingOf = (g: SourceTag, reg: Registry) => {
  const info = providerInfo(g.provider, reg);
  return g.kind === 'instance' ? info?.instance_wording : g.kind === 'account' ? info?.account_wording : null;
};

const fill = (text: string, g: SourceTag) => text.split('{source}').join(shown(g));

/** A tag in a few words, as a tile's tooltip lists it: "P = desktop instance Claude-personal". */
export function tagHint(g: SourceTag, reg: Registry = registry()): string {
  const w = wordingOf(g, reg);
  const agent = providerInfo(g.provider, reg)?.name ?? g.provider;
  return `${g.text} = ${g.kind === 'provider' ? agent : w ? fill(w.hint, g) : `${agent} ${g.kind} ${shown(g)}`}`;
}

/** A tile's tooltip with a line naming what each of its tags stands for, put before the last line
 *  (what a click does). Unchanged for a tile with no tags. */
export function withTagLine(tip: string, tags: SourceTag[], reg: Registry = registry()): string {
  if (!tags.length) return tip;
  const lines = tip.split('\n');
  const line = `Tags: ${tags.map((g) => tagHint(g, reg)).join(' · ')}`;
  return lines.length > 1 ? [...lines.slice(0, -1), line, lines[lines.length - 1]].join('\n') : `${tip}\n${line}`;
}

/** One row of the tag legend: the tag as tiles show it, what it stands for, a plain-words
 *  explanation, and whether a tile shows it right now. */
export interface LegendEntry {
  tag: SourceTag;
  name: string;
  detail: string;
  /** A tile on the panel carries it now; else only sessions the panel hides (filtered out,
   *  dormant with DORMANT off) have it. */
  onTile: boolean;
}

const quoted = (xs: string[]) => {
  const q = xs.map((x) => `“${x}”`);
  return q.length > 1 ? `${q.slice(0, -1).join(', ')} and ${q[q.length - 1]}` : q[0];
};

/** What a tag means, in words a person can check against their own setup: the provider's wording
 *  for its instances and accounts (`{source}` the tag's value), its name for an agent tag. */
export function describeTag(g: SourceTag, reg: Registry = registry()): Pick<LegendEntry, 'name' | 'detail'> {
  const info = providerInfo(g.provider, reg);
  const agent = info?.name ?? g.provider;
  if (g.kind === 'provider') return { name: agent, detail: `Sessions run by ${agent}.` };
  const w = wordingOf(g, reg);
  const seen = g.seenIn.length ? ` Sessions found in the ${quoted(g.seenIn)} instance${g.seenIn.length > 1 ? 's' : ''}.` : '';
  if (!w) return { name: `${agent} ${g.kind} ${shown(g)}`, detail: seen.trim() };
  const own = w.details.find(([v]) => v === g.source)?.[1];
  return { name: fill(w.name, g), detail: (own ?? fill(w.detail, g)) + seen };
}

const tagKey = (g: SourceTag) => `${g.kind}:${g.provider}:${g.source}`;

/** The legend: every tag the panel gives out (`all`: each counted session's tags, sourceTags'
 *  values), each once, in colour-slot order (instances, then accounts, then agents), marked by
 *  whether one of the `shown` tiles carries it. Listing the hidden ones too explains a tag whose
 *  counterpart is only on hidden sessions (every tile shows D because the P sessions are filtered
 *  out). */
export function tagLegend(all: Iterable<SourceTag[]>, onScreen: { tags: SourceTag[] }[], reg: Registry = registry()): LegendEntry[] {
  const seen = new Map<string, SourceTag>();
  for (const tags of all) for (const g of tags) if (!seen.has(tagKey(g))) seen.set(tagKey(g), g);
  const onTile = new Set(onScreen.flatMap((t) => t.tags.map(tagKey)));
  return [...seen.values()].sort((a, b) => a.slot - b.slot)
    .map((tag) => ({ tag, ...describeTag(tag, reg), onTile: onTile.has(tagKey(tag)) }));
}

/** Which sessions the panel counts when it decides whether a kind of tag shows. */
export const TAG_COUNTED = 'The panel counts every session it could show as a tile, not only the tiles on screen: every '
  + 'running session, hidden by a filter or not; desktop sessions dormant within the STANDBY window (any age under SHOW '
  + 'ALL or ∞), whether DORMANT is on or off; and pinned sessions that ended. An archived session counts only while it runs.';

/** The kinds of tag and when each shows: the text of the panel's legend and the dashboard's help,
 *  from the enabled providers' wording (their instance and account rules, then the agent tags). */
export function tagKinds(reg: Registry = registry()): { kind: TagKind; title: string; text: string }[] {
  const out: { kind: TagKind; title: string; text: string }[] = [];
  for (const kind of ['instance', 'account'] as const) {
    for (const p of reg.providers) {
      const w = kind === 'instance' ? p.instance_wording : p.account_wording;
      if (w && !out.some((k) => k.kind === kind && k.title === w.title)) out.push({ kind, title: w.title, text: w.rule });
    }
  }
  const agents = (xs: ProviderInfo[]) => xs.map((p) => `${p.tag} for ${p.name}`);
  const named = agents(reg.providers);
  const list = named.length > 1 ? `${named.slice(0, -1).join(', ')} and ${named[named.length - 1]}` : named[0];
  out.push({
    kind: 'provider', title: `Agent: ${reg.providers.map((p) => p.tag).join(', ') || 'none'}`,
    text: `Shown when the sessions the panel counts come from more than one agent, then on every tile${list ? `: ${list}` : ''}.`,
  });
  return out;
}

/** How tag colours work, under the kinds. */
export const TAG_COLOURS_NOTE = 'Every value has its own colour, the same on every tile; the colours repeat only once the skin’s run out (each skin has five).';

// ---- pins and archive: the backend's state with the user's pending changes on top

/** Pinned session refs as the backend reports them: a live row's meta, or the pinned list. */
export function serverPins(live: Pick<LiveResponse, 'sessions' | 'pinned'> | null): Set<string> {
  const s = new Set<string>();
  if (!live) return s;
  for (const p of live.pinned) if (p.kind === 'session' && p.pinned) s.add(p.ref);
  for (const r of live.sessions) {
    if (r.meta?.pinned) s.add(refOf(r));
    else if (r.meta && !r.meta.pinned) s.delete(refOf(r));
  }
  return s;
}

/** A set with per-ref overrides applied (true adds, false removes). */
export function applyOverrides(base: Set<string>, overrides: Map<string, boolean>): Set<string> {
  const s = new Set(base);
  for (const [id, on] of overrides) {
    if (on) s.add(id);
    else s.delete(id);
  }
  return s;
}

/** Drops the overrides the backend now agrees with, so later changes from elsewhere show through.
 *  Returns the same map when nothing settled (cheap equality for state updates). */
export function settleOverrides(overrides: Map<string, boolean>, server: Set<string>): Map<string, boolean> {
  let out: Map<string, boolean> | null = null;
  for (const [id, on] of overrides) {
    if (server.has(id) === on) {
      out ??= new Map(overrides);
      out.delete(id);
    }
  }
  return out ?? overrides;
}

// ---- holds (SY-42): the backend's holds with the user's pending changes on top

/** A session's hold: since when (epoch ms) and its note. */
export interface Hold { at: number; note: string | null }

/** Held sessions by ref as the backend reports them: each live and ended row's meta (a live row's
 *  wins). */
export function serverHolds(live: Pick<LiveResponse, 'sessions'> | null, ended: SessionRow[]): Map<string, Hold> {
  const m = new Map<string, Hold>();
  for (const r of [...ended, ...(live?.sessions ?? [])]) {
    const at = r.meta?.held_at;
    if (at != null) m.set(refOf(r), { at, note: r.meta?.hold_note ?? null });
    else m.delete(refOf(r));
  }
  return m;
}

/** Holds with the user's pending changes applied: a Hold sets one, null clears it. A pending hold
 *  with no note keeps the note the backend has (a hold without a note doesn't clear one). */
export function applyHoldOverrides(base: Map<string, Hold>, overrides: Map<string, Hold | null>): Map<string, Hold> {
  if (overrides.size === 0) return base;
  const m = new Map(base);
  for (const [id, h] of overrides) {
    if (h) m.set(id, { at: base.get(id)?.at ?? h.at, note: h.note ?? base.get(id)?.note ?? null });
    else m.delete(id);
  }
  return m;
}

/** Drops the hold overrides the backend now agrees with (held or not, and the same note, or any
 *  note for a hold without one). Returns the same map when nothing settled. */
export function settleHolds(overrides: Map<string, Hold | null>, server: Map<string, Hold>): Map<string, Hold | null> {
  let out: Map<string, Hold | null> | null = null;
  for (const [id, h] of overrides) {
    const s = server.get(id);
    if (h ? !!s && (h.note === null || s.note === h.note) : !s) {
      out ??= new Map(overrides);
      out.delete(id);
    }
  }
  return out ?? overrides;
}

// ---- the panel

export interface PanelInput {
  /** Live rows (GET /api/live). */
  live: LiveRow[];
  /** Sessions with no live process (GET /api/sessions?status=ended): dormant tiles come from the
   *  ones with a desktop record (`dormant`), and offline pinned tiles take their title from here. */
  ended: SessionRow[];
  /** Pinned session refs, overrides applied. */
  pins: Set<string>;
  /** Held sessions by ref, overrides applied (applyHoldOverrides). */
  holds: Map<string, Hold>;
  /** Archive flags the user just set, ahead of the backend: ref → archived. */
  archived: Map<string, boolean>;
  /** Last-known title and project of pinned sessions by ref, for offline tiles not in `ended`. */
  pinCache: Record<string, PinInfo>;
  /** The providers' names and tags (default: the last live answer's). */
  registry?: Registry;
  filter: Filter;
  now: number;
}

export interface PanelResult {
  tiles: Tile[];
  /** Live sessions the filters hid. */
  hidden: number;
  /** Dormant sessions the DORMANT switch would show (or is showing). */
  dormant: number;
  /** Every source tag the counted sessions get, marked by whether a tile shows it (tagLegend). */
  legend: LegendEntry[];
}

const isArchived = (r: SessionRow, local: Map<string, boolean>) => local.get(refOf(r)) ?? r.archived;

/** A held tile shows at the ANY and IDLE knob positions (held is a kind of idle), whatever the
 *  standby slider says; SHOW ALL shows it too. */
const heldVisible = (f: Filter) => f.showAll || f.status === 'any' || f.status === 'idle';

// An unknown start time (null) shows no clock. For the standby cutoff an idle session with none
// counts as just started (kept), a dormant one as too old (hidden unless the window is ∞).
function liveVisible(status: TileStatus, since: number | null, f: Filter, now: number): boolean {
  if (status === 'held') return heldVisible(f);
  if (f.showAll) return true;
  if (f.status !== 'any' && f.status !== status) return false;
  const cutoff = standbyCutoffMs(f);
  if (status === 'idle' && cutoff !== null && since !== null && now - since > cutoff) return false;
  return true;
}

function dormantVisible(since: number | null, f: Filter, now: number): boolean {
  if (f.showAll) return true;
  if (f.status !== 'any' && f.status !== 'idle') return false;
  const cutoff = standbyCutoffMs(f);
  return cutoff === null || (since !== null && now - since <= cutoff);
}

// When a tile's clock starts and its standby window runs from. An idle tile ages from the last
// message (opening a session starts a new process, which resets its idle status: SY-39); busy,
// waiting and error tiles count time in their status. With no message yet, as before.
const liveSince = (r: LiveRow): number | null =>
  (r.status === 'idle' ? r.last_message : null) ?? r.status_since ?? r.last ?? r.started ?? null;
const endedSince = (r: SessionRow): number | null => r.last_message ?? r.last ?? r.created ?? null;

/** A live row's tile status: held when it is idle and held; busy, waiting and error keep theirs. */
const liveStatus = (r: LiveRow, holds: Map<string, Hold>): TileStatus =>
  r.status === 'idle' && holds.has(refOf(r)) ? 'held' : r.status;

/** Which sessions get a tile and in what order (session-tiles VisibilityRules.ordered):
 *
 * - Pinned tiles first and always shown; a pinned session with no process becomes an offline
 *   tile. With PINNED off they are hidden instead (SHOW ALL still shows live ones).
 * - Within each group: waiting (longest first), idle, held (longest held first), busy, error,
 *   unknown (oldest status first), dormant (most recent first), offline.
 * - A held idle or dormant session (SY-42) is a held tile, its clock from the hold. The standby
 *   slider never hides it and it needs no DORMANT switch; it shows at the ANY and IDLE knob
 *   positions. A pinned dormant one is held rather than offline.
 * - An archived session gets no tile, pinned or not; SHOW ALL still shows live ones (dimmed) so
 *   they can be unarchived.
 * - Dormant tiles (DORMANT on) follow the standby window and the ANY and IDLE knob positions;
 *   with SHOW ALL every one shows.
 * - A linked session (SY-45) whose parent has a tile comes right after it, marked with it, in
 *   whichever group the parent's tile is; one whose parent has no tile shows as any other. */
export function buildPanel(inp: PanelInput): PanelResult {
  const { live, ended, filter: f, now } = inp;
  const reg = inp.registry ?? registry();
  // Pins that group and keep tiles: none with PINNED off. A tile's `pinned` is the stored pin.
  const pinned = f.showPinned ? inp.pins : new Set<string>();
  const liveRefs = new Set(live.map(refOf));
  const endedByRef = new Map(ended.map((r) => [refOf(r), r]));
  // Tags count the sessions that could have a tile, whatever the filters hide (TAG_COUNTED): every
  // live row, pinned ended ones, and dormant ones inside the standby window; never an archived
  // ended one.
  const cutoff = standbyCutoffMs(f);
  const holds = inp.holds;
  const heldDormant = (r: SessionRow) => r.dormant && holds.has(refOf(r));
  const counted = ended.filter((r) => !liveRefs.has(refOf(r)) && !isArchived(r, inp.archived) && (inp.pins.has(refOf(r)) || heldDormant(r)
    || (r.dormant && (f.showAll || cutoff === null || (endedSince(r) !== null && now - endedSince(r)! <= cutoff)))));
  const tags = sourceTags([...live, ...counted], reg);
  const hold = (ref: string) => ({ held: holds.has(ref), holdNote: holds.get(ref)?.note ?? null });
  const liveTileSince = (r: LiveRow, status: TileStatus) => (status === 'held' ? holds.get(refOf(r))!.at : liveSince(r));
  const kids = childCounts(live);

  const shown = live.filter((r) => {
    const ref = refOf(r);
    if (isArchived(r, inp.archived) || (!f.showPinned && inp.pins.has(ref))) return f.showAll;
    const status = liveStatus(r, holds);
    return pinned.has(ref) || liveVisible(status, liveTileSince(r, status), f, now);
  });

  const tiles: Tile[] = shown.map((r) => {
    const ref = refOf(r);
    const status = liveStatus(r, holds);
    return {
      ref,
      id: r.id,
      status,
      title: titleOf(r),
      project: projectOf(r),
      since: liveTileSince(r, status),
      waitingFor: r.waiting_for,
      errorKind: r.error_kind,
      resetsAt: r.resets_at,
      pinned: inp.pins.has(ref),
      ...hold(ref),
      archived: isArchived(r, inp.archived),
      holdable: true,
      archivable: r.archivable,
      stale: r.stale,
      provider: r.provider,
      openVia: r.open_via,
      tags: tags.get(ref) ?? [],
      parent: null,
      children: kids.get(ref) ?? NO_CHILDREN,
    };
  });

  for (const ref of pinned) {
    if (liveRefs.has(ref)) continue;
    const row = endedByRef.get(ref);
    if (row && isArchived(row, inp.archived)) continue;
    if (!row && inp.archived.get(ref)) continue;
    const cached = inp.pinCache[ref];
    const held = !!row && heldDormant(row);
    // A pin with no row: its provider and id from the ref; a bare ref (one the migration couldn't
    // place) has no provider, so no agent tag and no Open, and is never taken for any one agent's.
    const { provider, id } = row ?? parseRef(ref);
    tiles.push({
      ref,
      id,
      status: held ? 'held' : 'offline',
      title: row ? titleOf(row) : cached?.title || id,
      project: row ? projectOf(row) : cached?.project || '',
      // session-tiles counts an offline tile's time from when it was last seen running.
      since: held ? holds.get(ref)!.at : cached?.lastSeen ?? (row ? endedSince(row) : null),
      waitingFor: null,
      errorKind: null,
      resetsAt: null,
      pinned: true,
      ...hold(ref),
      archived: false,
      holdable: !!row,
      archivable: row?.archivable ?? false,
      stale: false,
      provider,
      openVia: row?.open_via ?? (provider ? cached?.openVia ?? 'none' : 'none'),
      tags: tags.get(ref) ?? [],
      parent: null,
      children: kids.get(ref) ?? NO_CHILDREN,
    });
  }

  const asleep = ended.filter((r) => r.dormant && !liveRefs.has(refOf(r)) && !inp.pins.has(refOf(r)) && !isArchived(r, inp.archived));
  const eligible = asleep.filter((r) => !holds.has(refOf(r)) && dormantVisible(endedSince(r), f, now));
  const held = heldVisible(f) ? asleep.filter((r) => holds.has(refOf(r))) : [];
  for (const r of [...held, ...(f.showDormant ? eligible : [])]) {
    const ref = refOf(r);
    const h = holds.get(ref);
    tiles.push({
      ref,
      id: r.id,
      status: h ? 'held' : 'dormant',
      title: titleOf(r),
      project: projectOf(r),
      since: h ? h.at : endedSince(r),
      waitingFor: null,
      errorKind: null,
      resetsAt: null,
      pinned: false,
      ...hold(ref),
      archived: false,
      holdable: true,
      archivable: r.archivable,
      stale: false,
      provider: r.provider,
      openVia: r.open_via,
      tags: tags.get(ref) ?? [],
      parent: null,
      children: kids.get(ref) ?? NO_CHILDREN,
    });
  }

  tiles.sort((a, b) => {
    const ap = pinned.has(a.ref), bp = pinned.has(b.ref);
    if (ap !== bp) return ap ? -1 : 1;
    if (a.status !== b.status) return RANK[a.status] - RANK[b.status];
    if (a.since !== b.since) {
      // Unknown start times last.
      if (a.since === null || b.since === null) return a.since === null ? 1 : -1;
      return a.status === 'dormant' ? b.since - a.since : a.since - b.since;
    }
    return a.ref < b.ref ? -1 : a.ref > b.ref ? 1 : 0;
  });
  // Children under their parent's tile (SY-45): a live row's link wins over an ended row's.
  const parents = new Map<string, string>();
  for (const r of [...ended, ...live]) {
    const p = parentRefOf(r);
    if (p) parents.set(refOf(r), p);
    else parents.delete(refOf(r));
  }
  return { tiles: groupChildren(tiles, parents), hidden: live.length - shown.length, dormant: eligible.length, legend: tagLegend(tags.values(), tiles, reg) };
}

/** The pin cache brought up to date: pinned sessions seen live are stamped now, and so are pinned
 *  sessions that were live in the previous snapshot (`wasLive`, refs) and aren't any more, so an
 *  offline tile counts from when its process went (session-tiles PinStore.update); unpinned ones
 *  are dropped, except those of a provider that is off (the backend leaves its pins out until it
 *  is on again). An entry from before provider refs (keyed by the bare id, no provider) moves to
 *  each pinned ref with that id (the backend's migrated pins, one per agent that has the id),
 *  taking its provider; while the backend's pin is still the bare id (the migration couldn't
 *  place it) it stays, unresolved; else it goes as any unpinned entry. Returns the same object
 *  when nothing changed, so the caller only writes on a change. */
export function updatePinCache(
  cache: Record<string, PinInfo>, pins: Set<string>, live: LiveRow[], now: number, wasLive: Iterable<string> = [],
  reg: Registry = registry(),
): Record<string, PinInfo> {
  let out: Record<string, PinInfo> | null = null;
  const edit = () => (out ??= { ...cache });
  for (const [key, info] of Object.entries(cache)) {
    if (info.provider || pins.has(key)) continue;
    const to = [...pins].filter((ref) => { const r = parseRef(ref); return r.provider && r.id === key; });
    if (!to.length) continue;
    delete edit()[key];
    for (const ref of to) {
      const provider = parseRef(ref).provider!;
      // Where it opens: the row's when it is live (below), else as a resumable agent's ended session.
      const openVia: OpenTarget = providerInfo(provider, reg)?.capabilities.includes('resume') ? 'terminal' : 'none';
      if (!cache[ref]) edit()[ref] = { ...info, provider, openVia };
    }
  }
  for (const [ref, info] of Object.entries(out ?? cache)) {
    if (!pins.has(ref) && !(info.provider && !providerInfo(info.provider, reg))) delete edit()[ref];
  }
  const liveRefs = new Set(live.map(refOf));
  for (const ref of wasLive) {
    const prev = (out ?? cache)[ref];
    if (pins.has(ref) && !liveRefs.has(ref) && prev && prev.lastSeen !== now) {
      edit()[ref] = { ...prev, lastSeen: now };
    }
  }
  for (const r of live) {
    const ref = refOf(r);
    if (!pins.has(ref)) continue;
    const prev = (out ?? cache)[ref];
    const title = titleOf(r), project = projectOf(r);
    // lastSeen moves at most once a minute, so a busy session doesn't rewrite storage on every poll.
    if (!prev || prev.title !== title || prev.project !== project || prev.lastSeen === null || now - prev.lastSeen >= 60_000
      || prev.provider !== r.provider || prev.openVia !== r.open_via) {
      edit()[ref] = { title, project, lastSeen: now, provider: r.provider, openVia: r.open_via };
    }
  }
  return out ?? cache;
}

// ---- clocks

/** "00:04", "01:04", "52:10": hours and minutes since `since` (session-tiles clockDuration). Tiles
 *  with an unknown start (`since` null) show no clock at all. */
export function clock(since: number, now: number): string {
  const m = Math.floor(Math.max(0, now - since) / 60_000);
  return `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
}

/** When the panel next looks different with no new data: the next minute flip of any tile's clock,
 *  or an idle or dormant session crossing the standby cutoff (a held one never does). null when
 *  nothing will change (no tiles, nothing near a cutoff), so no timer runs at all. */
export function nextChangeAt(
  tiles: Tile[], inp: Pick<PanelInput, 'live' | 'ended' | 'filter' | 'now' | 'pins' | 'archived' | 'holds'>,
): number | null {
  const { now, filter: f } = inp;
  let next = Infinity;
  for (const t of tiles) {
    if (t.since === null) continue;
    const elapsed = Math.max(0, now - t.since);
    next = Math.min(next, t.since + (Math.floor(elapsed / 60_000) + 1) * 60_000);
  }
  const cutoff = standbyCutoffMs(f);
  // Only where the cutoff decides anything: ANY or IDLE, not SHOW ALL, and only for sessions it
  // can show or hide. Pinned ones are kept (PINNED on) or hidden (off) whatever the time; archived
  // ones are hidden; a dormant row with a live process is a live tile; held ones are kept.
  if (cutoff !== null && standbyLive(f)) {
    const liveRefs = new Set(inp.live.map(refOf));
    const wake = (since: number | null) => {
      if (since === null) return;
      const at = since + cutoff + 1;
      if (at > now) next = Math.min(next, at);
    };
    for (const r of inp.live) {
      if (r.status !== 'idle' || inp.pins.has(refOf(r)) || inp.holds.has(refOf(r)) || isArchived(r, inp.archived)) continue;
      wake(liveSince(r));
    }
    for (const r of inp.ended) {
      if (!r.dormant || liveRefs.has(refOf(r)) || inp.pins.has(refOf(r)) || inp.holds.has(refOf(r)) || isArchived(r, inp.archived)) continue;
      wake(endedSince(r));
    }
  }
  return next === Infinity ? null : next;
}

/** Header counts (session-tiles PanelSummary). Held tiles count apart from idle; `online` leaves
 *  them out, as it does dormant ones. */
export function summary(tiles: Tile[]) {
  const n = (s: TileStatus) => tiles.filter((t) => t.status === s).length;
  const waiting = n('waiting'), idle = n('idle'), busy = n('busy');
  const other = n('error') + n('unknown');
  return {
    waiting, idle, busy, other, held: n('held'), dormant: n('dormant'), offline: n('offline'), online: waiting + idle + busy + other,
  };
}

/** The `from` bound for the ended-sessions query: the standby window, or none (∞, SHOW ALL). */
export function endedFrom(f: Filter, now: number): number | null {
  const cutoff = standbyCutoffMs(f);
  return f.showAll || cutoff === null ? null : now - cutoff;
}
