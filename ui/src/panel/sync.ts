// The bookkeeping behind the panel's reads and writes, as pure functions so it can be unit-tested:
// which answer is still current, the order writes go out in, and settings shown with unsaved
// changes on top. The fetching itself is in data.ts.
import type { Settings } from '../api';

/** Sequence numbers for overlapping reads: an answer counts only if no newer read started since. */
export function sequence() {
  let n = 0;
  return { next: () => ++n, current: (mine: number) => mine === n };
}

/** Runs tasks one at a time per key, in call order: each starts once the previous one for the same
 *  key has settled, whether it succeeded or not. Different keys run side by side. */
export function keyedQueue() {
  const tails = new Map<string, Promise<void>>();
  return <T>(key: string, task: () => Promise<T>): Promise<T> => {
    const run = (tails.get(key) ?? Promise.resolve()).then(task);
    const tail = run.then(() => undefined, () => undefined);
    tails.set(key, tail);
    tail.then(() => { if (tails.get(key) === tail) tails.delete(key); });
    return run;
  };
}

/** A per-id override map with one entry set (or removed, for undefined). */
export function withOverride(m: Map<string, boolean>, id: string, v: boolean | undefined): Map<string, boolean> {
  const n = new Map(m);
  if (v === undefined) n.delete(id);
  else n.set(id, v);
  return n;
}

/** After a failed write: put back the override from before it, but only if it still holds the
 *  value that write tried (a later click on the same tile stands). Same map when nothing changes. */
export function revertOverride(m: Map<string, boolean>, id: string, tried: boolean, before: boolean | undefined): Map<string, boolean> {
  return m.get(id) === tried ? withOverride(m, id, before) : m;
}

// ---- settings: the backend's copy with the panel's own changes on top

export interface SettingsSync {
  /** The settings as last read from or saved to the backend; null until the first answer. */
  server: Settings | null;
  /** Fields the save in flight is sending. */
  sending: Partial<Settings>;
  /** Fields changed since that save started; the next save sends them. */
  queued: Partial<Settings>;
  /** Bumped when a read starts and when a save lands: a read's answer counts only if nothing
   *  bumped it since, so neither an older read nor one that may predate a save overwrites it. */
  gen: number;
}

export const EMPTY_SYNC: SettingsSync = { server: null, sending: {}, queued: {}, gen: 0 };

/** What the panel shows: the backend's settings with the unsaved changes on top. */
export const shownSettings = (s: SettingsSync): Settings | null =>
  s.server ? { ...s.server, ...s.sending, ...s.queued } : null;

/** A change to save; it shows at once and goes out with the next save. */
export const queueSave = (s: SettingsSync, patch: Partial<Settings>): SettingsSync =>
  ({ ...s, queued: { ...s.queued, ...patch } });

/** Starts the next save, if one is due and none is in flight: the queued fields move to `sending`
 *  and are returned. */
export function takeQueued(s: SettingsSync): { sync: SettingsSync; send: Partial<Settings> } | null {
  if (Object.keys(s.sending).length > 0 || Object.keys(s.queued).length === 0) return null;
  return { sync: { ...s, sending: s.queued, queued: {} }, send: s.queued };
}

/** The PUT body: only the fields this window changed, on the latest settings the backend gave, so
 *  a value changed elsewhere isn't written back over. */
export const saveBody = (latest: Settings, send: Partial<Settings>): Settings => ({ ...latest, ...send });

export const saveLanded = (s: SettingsSync, saved: Settings): SettingsSync =>
  ({ ...s, server: saved, sending: {}, gen: s.gen + 1 });

/** The save was refused: its fields fall back to the backend's (or to a newer queued change). */
export const saveFailed = (s: SettingsSync): SettingsSync => ({ ...s, sending: {} });

export function readStarted(s: SettingsSync): { sync: SettingsSync; token: number } {
  const gen = s.gen + 1;
  return { sync: { ...s, gen }, token: gen };
}

export const readLanded = (s: SettingsSync, settings: Settings, token: number): SettingsSync =>
  token === s.gen ? { ...s, server: settings } : s;
