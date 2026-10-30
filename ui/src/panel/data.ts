// The panel's data: the live snapshot, the sessions with no process (dormant, held and offline
// tiles), the settings, and the user's pending pin, hold and archive changes. Everything goes
// through the api seam and is refetched on the backend's `changed` event; nothing polls, except a
// terminal resume on its way, every 2 s for at most about 2 minutes (opening.ts). The decisions
// about what to show are in model.ts.
import { OPEN_STALLED, openErrorText, openWatcher } from '../actions';
import { api, type LiveResponse, type SessionRow, type Settings } from '../api';
import { refOf } from '../registry';
import { createStore } from '../state';
import { inTauri, transport } from '../transport';
import {
  applyHoldOverrides, applyOverrides, endedFrom, parseFilter, serverHolds, serverPins, settleHolds, settleOverrides,
  updatePinCache, type Filter, type Hold, type PinInfo, type Tile,
} from './model';
import {
  EMPTY_SYNC, keyedQueue, queueSave, readLanded, readStarted, revertOverride, saveBody, saveFailed, saveLanded,
  sequence, shownSettings, takeQueued, withOverride, type SettingsSync,
} from './sync';

export interface PanelData {
  live: LiveResponse | null;
  ended: SessionRow[];
  /** The stored settings with the panel's unsaved changes on top (sync.ts). */
  settings: Settings | null;
  /** Pins the user changed that the backend doesn't report yet: ref → pinned. Every per-session
   *  map here is keyed by the session's ref (`provider:id`). */
  pinOverrides: Map<string, boolean>;
  /** Archive flags the user set that the backend doesn't report yet: ref → archived. */
  archiveOverrides: Map<string, boolean>;
  /** Holds the user set (a Hold) or cleared (null) that the backend doesn't report yet. */
  holdOverrides: Map<string, Hold | null>;
  pinCache: Record<string, PinInfo>;
  /** The live snapshot couldn't be read. */
  error: string | null;
  /** The last failed action, shown as a banner until clicked or a few seconds pass. */
  notice: { id: number; text: string } | null;
  /** Sessions resumed in a terminal that hasn't run the resume yet: ref → the latest resume's
   *  token (opening.ts). */
  opening: ReadonlyMap<string, string>;
}

const FILTER_KEY = 'switchyard.panel.filter';
const PINS_KEY = 'switchyard.panel.pins';

function read(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
function write(key: string, v: string) {
  try { localStorage.setItem(key, v); } catch { /* storage blocked: kept for this session only */ }
}
function readPinCache(): Record<string, PinInfo> {
  try {
    const v = JSON.parse(read(PINS_KEY) || '{}');
    return v && typeof v === 'object' && !Array.isArray(v) ? v : {};
  } catch { return {}; }
}

export const panelStore = createStore<PanelData>({
  live: null, ended: [], settings: null, pinOverrides: new Map(), archiveOverrides: new Map(), holdOverrides: new Map(),
  pinCache: readPinCache(), error: null, notice: null, opening: new Map(),
});

// The control strip's switches, knob and slider are per machine and per viewer, like
// session-tiles' UserDefaults; the backend's Settings has no place for them.
export const filterStore = createStore<Filter>(parseFilter(read(FILTER_KEY)));
export function setFilter(patch: Partial<Filter>) {
  const prev = filterStore.get();
  const next = { ...prev, ...patch };
  filterStore.set(next);
  write(FILTER_KEY, JSON.stringify(next));
  // A wider standby window or SHOW ALL needs older sessions than the last fetch asked for.
  if (next.standbyStop !== prev.standbyStop || next.showAll !== prev.showAll) refreshEnded();
}

/** Pinned refs as shown: the backend's pins with the user's pending changes on top. */
export const effectivePins = (d: PanelData) => applyOverrides(serverPins(d.live), d.pinOverrides);

/** Holds as shown: the backend's holds with the user's pending changes on top. */
export const effectiveHolds = (d: PanelData) => applyHoldOverrides(serverHolds(d.live, d.ended), d.holdOverrides);

// ---- fetching

const liveSeq = sequence();
export async function refreshLive() {
  const mine = liveSeq.next();
  try {
    const live = await api.live();
    if (!liveSeq.current(mine)) return;
    panelStore.set((d) => {
      const pinOverrides = settleOverrides(d.pinOverrides, serverPins(live));
      const holdOverrides = settleHolds(d.holdOverrides, serverHolds(live, d.ended));
      const next = {
        ...d, live, error: null, pinOverrides, holdOverrides, archiveOverrides: settleArchive(d.archiveOverrides, live, d.ended),
      };
      return withPinCache(next, d.live?.sessions.map(refOf));
    });
  } catch (e) {
    if (liveSeq.current(mine)) panelStore.set((d) => ({ ...d, error: (e as Error).message || 'unreachable' }));
  }
}

const endedSeq = sequence();
/** Sessions with no live process, within the standby window: dormant tiles and offline pins.
 *  Rows that can be dormant (`dormant_eligible`: Claude desktop Code sessions, as session-tiles'
 *  dormant tiles are the Claude app's sidebar); a pinned CLI session that ended shows from the pin
 *  cache. Held ones (`held=1`) whatever their age, for held tiles. */
export async function refreshEnded() {
  const mine = endedSeq.next();
  const q: Record<string, string> = { status: 'ended', dormant_eligible: '1', sort: '-last', limit: '1000' };
  const from = endedFrom(filterStore.get(), Date.now());
  if (from !== null) q.from = String(from);
  try {
    const r = await api.sessions(q);
    if (!endedSeq.current(mine)) return;
    const seen = new Set(r.sessions.map(refOf));
    // Pinned sessions that ended before the standby window (or can't be dormant) still need their
    // row (title, archive flag) for an offline tile; `pinned=1` asks for them, only when one is
    // missing.
    const d0 = panelStore.get();
    const liveRefs = new Set(d0.live?.sessions.map(refOf));
    const missing = [...effectivePins(d0)].some((ref) => !liveRefs.has(ref) && !seen.has(ref));
    const [p, h] = await Promise.all([
      missing ? api.sessions({ status: 'ended', pinned: '1', limit: '1000' }).catch(() => null) : null,
      api.sessions({ status: 'ended', held: '1', limit: '1000' }).catch(() => null),
    ]);
    if (!endedSeq.current(mine)) return;
    const ended = [...r.sessions];
    for (const s of [...(p?.sessions ?? []), ...(h?.sessions ?? [])]) {
      if (!seen.has(refOf(s))) { seen.add(refOf(s)); ended.push(s); }
    }
    panelStore.set((d) => ({
      ...d, ended, archiveOverrides: settleArchive(d.archiveOverrides, d.live, ended),
      holdOverrides: settleHolds(d.holdOverrides, serverHolds(d.live, ended)),
    }));
  } catch {
    /* keep the last list; the live tiles don't depend on it */
  }
}

// Settings: the backend's copy with the panel's own unsaved changes on top, so a reload (another
// window saved) never drops a change still on its way out.
let sync: SettingsSync = EMPTY_SYNC;
function setSync(next: SettingsSync) {
  sync = next;
  const settings = shownSettings(next);
  const d = panelStore.get();
  if (JSON.stringify(settings) !== JSON.stringify(d.settings)) panelStore.set({ ...d, settings });
}

export async function refreshSettings() {
  const { sync: started, token } = readStarted(sync);
  sync = started;
  try {
    const settings = await api.settings();
    setSync(readLanded(sync, settings, token));
  } catch {
    /* keep what we have; until the first answer animations stay off */
  }
}

/** An archive override is settled once the backend reports the same flag for that session. */
function settleArchive(o: Map<string, boolean>, live: LiveResponse | null, ended: SessionRow[]): Map<string, boolean> {
  if (o.size === 0) return o;
  const flag = new Map<string, boolean>();
  for (const r of ended) flag.set(refOf(r), r.archived);
  for (const r of live?.sessions ?? []) flag.set(refOf(r), r.archived);
  let out: Map<string, boolean> | null = null;
  for (const [id, a] of o) {
    if (flag.get(id) === a) {
      out ??= new Map(o);
      out.delete(id);
    }
  }
  return out ?? o;
}

/** `wasLive`: the refs live in the previous snapshot. */
function withPinCache(d: PanelData, wasLive: string[] = []): PanelData {
  const cache = updatePinCache(d.pinCache, effectivePins(d), d.live?.sessions ?? [], Date.now(), wasLive);
  if (cache === d.pinCache) return d;
  write(PINS_KEY, JSON.stringify(cache));
  return { ...d, pinCache: cache };
}

// Settings and the ended list change rarely next to the live rows (a busy session changes the
// snapshot every poll), so a burst of `changed` events refetches them at most this often.
const SLOW_MS = 5000;
let slowTimer: number | undefined;
let lastSlow = 0;
function refreshSlow() {
  if (slowTimer !== undefined) return;
  const wait = Math.max(0, lastSlow + SLOW_MS - Date.now());
  slowTimer = window.setTimeout(() => {
    slowTimer = undefined;
    lastSlow = Date.now();
    refreshSettings();
    refreshEnded();
  }, wait);
}

let started = false;
export function startPanelData() {
  if (started) return;
  started = true;
  lastSlow = Date.now();
  refreshSettings();
  // After the live answer, which says which sessions are pinned.
  refreshLive().then(() => refreshEnded());
  transport.onChanged((payload) => {
    refreshLive();
    // A write from any window (the backend names it) is picked up at once, not on the slow clock:
    // a settings save in the dashboard, a pin or an archive. The Mac overlay never takes focus,
    // so this is how it hears of them.
    const source = (payload as { source?: unknown } | null)?.source;
    if (source === 'settings') refreshSettings();
    else if (source === 'meta' || source === 'archive') refreshEnded();
    else refreshSlow();
  });
  // A hidden panel may miss nothing (events still arrive), but a shown one should be current at once.
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') {
      refreshLive();
      refreshSlow();
    }
  });
}

// ---- actions

let noticeId = 0;
let noticeTimer: number | undefined;
export function notify(text: string) {
  const id = ++noticeId;
  panelStore.set((d) => ({ ...d, notice: { id, text } }));
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => dismissNotice(id), 8000);
}
export function dismissNotice(id?: number) {
  panelStore.set((d) => (d.notice && (id === undefined || d.notice.id === id) ? { ...d, notice: null } : d));
}

// One pin or archive write per session at a time, in click order, so a double-click's requests
// can't land in the other order: the last click wins.
const perSession = keyedQueue();

/** Pin or unpin a session (POST /api/meta), going by the tile's badge (the stored pin with any
 *  pending change). Shows at once; reverts if the backend refuses. */
export async function togglePin(t: Tile) {
  const d = panelStore.get();
  const pinned = !effectivePins(d).has(t.ref);
  const before = d.pinOverrides.get(t.ref);
  panelStore.set((p) => {
    const next = { ...p, pinOverrides: withOverride(p.pinOverrides, t.ref, pinned) };
    if (!pinned) return withPinCache(next);
    // Remember the tile so it can stay up as an offline tile after its process ends.
    const lastSeen = t.status === 'offline' || t.status === 'dormant' ? t.since : Date.now();
    const info = { title: t.title, project: t.project, lastSeen, ...(t.provider ? { provider: t.provider, openVia: t.openVia } : {}) };
    const pinCache = { ...p.pinCache, [t.ref]: info };
    write(PINS_KEY, JSON.stringify(pinCache));
    return { ...next, pinCache };
  });
  try {
    await perSession(`pin:${t.ref}`, () => api.setMeta({ kind: 'session', ref: t.ref, pinned }));
  } catch (e) {
    // Only undo this click's change: a later click on the same tile stands.
    panelStore.set((p) => {
      const pinOverrides = revertOverride(p.pinOverrides, t.ref, pinned, before);
      return pinOverrides === p.pinOverrides ? p : { ...p, pinOverrides };
    });
    notify(`Couldn't ${pinned ? 'pin' : 'unpin'} “${t.title}”: ${(e as Error).message}`);
  }
}

/** Hold a session with an optional note, or clear its hold (POST /api/meta, SY-42). A blank note
 *  is left out of the request, so a note the session has (from the CLI) stays. Shows at once;
 *  reverts if the backend refuses. */
export async function setHold(t: Tile, held: boolean, note: string | null = null) {
  const clean = note?.trim() || null;
  const want: Hold | null = held ? { at: Date.now(), note: clean } : null;
  const before = panelStore.get().holdOverrides.get(t.ref);
  panelStore.set((p) => ({ ...p, holdOverrides: withOverride(p.holdOverrides, t.ref, want) }));
  try {
    const body = held && clean ? { held, hold_note: clean } : { held };
    await perSession(`hold:${t.ref}`, () => api.setMeta({ kind: 'session', ref: t.ref, ...body }));
  } catch (e) {
    // Only undo this click's change: a later click on the same tile stands.
    panelStore.set((p) => {
      const holdOverrides = revertOverride(p.holdOverrides, t.ref, want, before);
      return holdOverrides === p.holdOverrides ? p : { ...p, holdOverrides };
    });
    notify(`Couldn't ${held ? 'hold' : 'unhold'} “${t.title}”: ${(e as Error).message}`);
  }
}

/** Archive or unarchive a session (one whose row is `archivable`). The tile leaves (or returns)
 *  at once. */
export async function setArchived(t: Tile, archived: boolean) {
  const before = panelStore.get().archiveOverrides.get(t.ref);
  panelStore.set((p) => ({ ...p, archiveOverrides: withOverride(p.archiveOverrides, t.ref, archived) }));
  try {
    const r = await perSession(`archive:${t.ref}`, () => api.archive(t.ref, archived));
    if (!r.ok) throw new Error('refused');
  } catch (e) {
    panelStore.set((p) => {
      const archiveOverrides = revertOverride(p.archiveOverrides, t.ref, archived, before);
      return archiveOverrides === p.archiveOverrides ? p : { ...p, archiveOverrides };
    });
    notify(`Couldn't ${archived ? 'archive' : 'unarchive'} “${t.title}”: ${(e as Error).message}`);
  }
}

/** Open the session where it lives (its desktop app, or a terminal: its `open_via`). A
 *  terminal resume shows the tile as opening until the terminal ran it; if it hasn't after about
 *  2 minutes, a notice says the terminal didn't start (SY-15.3). */
export async function openTile(t: Tile) {
  dismissNotice();
  // A pin with no provider (a bare ref) can't be opened as any one agent's session.
  if (!t.provider) {
    notify(`“${t.title}” can't be opened: Switchyard doesn't know which agent it belongs to.`);
    return;
  }
  try {
    const r = await api.open(t.ref);
    const token = r.pending;
    if (r.via !== 'terminal' || !token) return;
    setOpening(t.ref, token);
    openWatcher.watch(token, (end) => {
      // A newer resume of the same session (allowed once this one waited 2 minutes) owns the
      // tile now: this one's end changes nothing.
      if (panelStore.get().opening.get(t.ref) !== token) return;
      setOpening(t.ref, null);
      if (end === 'stalled') notify(`“${t.title}”: ${OPEN_STALLED}`);
    });
  } catch (e) {
    notify(`Couldn't open “${t.title}”: ${openErrorText(e, t.provider)}`);
  }
}

function setOpening(ref: string, token: string | null) {
  panelStore.set((d) => {
    const opening = new Map(d.opening);
    if (token) opening.set(ref, token);
    else opening.delete(ref);
    return { ...d, opening };
  });
}

/** Save some settings (skin, animations). Shows at once; reverts if the backend refuses. Saves go
 *  out one at a time; changes made while one is in flight go together in the next. Each sends only
 *  the fields the panel changed, on a fresh read taken just before, so a change made elsewhere (the
 *  dashboard's autostart, overlay or live-status values) isn't written back over. */
export function saveSettings(patch: Partial<Settings>) {
  if (!sync.server) {
    notify('Settings are not loaded yet.');
    return;
  }
  setSync(queueSave(sync, patch));
  void flushSettings();
}

let flushing = false;
async function flushSettings() {
  if (flushing) return;
  flushing = true;
  try {
    for (let next = takeQueued(sync); next; next = takeQueued(sync)) {
      setSync(next.sync);
      try {
        const fresh = await api.settings();
        const saved = await api.saveSettings(saveBody(fresh, next.send));
        setSync(saveLanded(sync, saved));
      } catch (e) {
        setSync(saveFailed(sync));
        notify(`Couldn't save the setting: ${(e as Error).message}`);
      }
    }
  } finally {
    flushing = false;
  }
}

/** The close button: hide the panel window; the tray's "Show panel" brings it back. */
export async function hidePanel() {
  if (!inTauri) {
    notify('The close button hides the panel in the app; the tray brings it back.');
    return;
  }
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().hide();
  } catch (e) {
    notify(`Couldn't hide the panel: ${(e as Error).message}`);
  }
}
