import { describe, expect, it } from 'vitest';
import type { Settings } from '../api';
import { DEFAULT_SETTINGS } from '../settings/defaults';
import {
  EMPTY_SYNC, keyedQueue, queueSave, readLanded, readStarted, revertOverride, saveBody, saveFailed, saveLanded, sequence,
  shownSettings, takeQueued, withOverride, type SettingsSync,
} from './sync';

const S: Settings = { ...DEFAULT_SETTINGS, skin: 'dj_deck', animations: false };
const loaded: SettingsSync = { ...EMPTY_SYNC, server: S };

/** A promise and the functions that settle it, for ordering tests. */
function deferred<T = void>() {
  let resolve!: (v: T) => void, reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}
const tick = () => new Promise((r) => setTimeout(r, 0));

describe('sequence guards', () => {
  it('only the newest read counts', () => {
    const seq = sequence();
    const a = seq.next(), b = seq.next();
    expect(seq.current(a)).toBe(false);
    expect(seq.current(b)).toBe(true);
  });
});

describe('per-session write queue', () => {
  it('runs one key in call order, each after the previous settles, failure or not', async () => {
    const q = keyedQueue();
    const log: string[] = [];
    const first = deferred();
    const p1 = q('s', async () => { log.push('1 start'); await first.promise; log.push('1 end'); throw new Error('refused'); });
    const p2 = q('s', async () => { log.push('2'); return 2; });
    await tick();
    expect(log).toEqual(['1 start']);
    first.resolve();
    await expect(p1).rejects.toThrow('refused');
    await expect(p2).resolves.toBe(2);
    expect(log).toEqual(['1 start', '1 end', '2']);
  });

  it('different keys run side by side', async () => {
    const q = keyedQueue();
    const hold = deferred();
    const log: string[] = [];
    void q('a', async () => { await hold.promise; log.push('a'); });
    await q('b', async () => { log.push('b'); });
    expect(log).toEqual(['b']);
    hold.resolve();
  });
});

describe('reverting a failed pin or archive', () => {
  it('puts back the previous override when the failed write is still the latest', () => {
    const m = withOverride(new Map(), 's', true);
    expect([...revertOverride(m, 's', true, undefined)]).toEqual([]);
    expect([...revertOverride(withOverride(m, 's', false), 's', false, true)]).toEqual([['s', true]]);
  });

  it('leaves a later click alone', () => {
    const m = new Map([['s', false]]);
    expect(revertOverride(m, 's', true, undefined)).toBe(m);
  });
});

describe('settings saves', () => {
  it('a change shows at once, on top of a reload that lands meanwhile', () => {
    let s = queueSave(loaded, { skin: 'starship' });
    expect(shownSettings(s)?.skin).toBe('starship');
    const r = readStarted(s);
    s = readLanded(r.sync, { ...S, overlay: !S.overlay }, r.token);
    expect(shownSettings(s)).toMatchObject({ skin: 'starship', overlay: !S.overlay });
  });

  it('sends only the changed fields, on the latest settings', () => {
    const t = takeQueued(queueSave(loaded, { animations: true }))!;
    expect(t.send).toEqual({ animations: true });
    const elsewhere: Settings = { ...S, overlay: !S.overlay, skin: 'starship' };
    expect(saveBody(elsewhere, t.send)).toEqual({ ...elsewhere, animations: true });
  });

  it('one save at a time; changes made meanwhile go together in the next', () => {
    let s = queueSave(loaded, { skin: 'starship' });
    const first = takeQueued(s)!;
    s = queueSave(queueSave(first.sync, { animations: true }), { skin: 'dj_deck' });
    expect(takeQueued(s)).toBeNull();
    expect(shownSettings(s)).toMatchObject({ skin: 'dj_deck', animations: true });
    s = saveLanded(s, { ...S, skin: 'starship' });
    expect(shownSettings(s)).toMatchObject({ skin: 'dj_deck', animations: true });
    const second = takeQueued(s)!;
    expect(second.send).toEqual({ animations: true, skin: 'dj_deck' });
    expect(takeQueued(second.sync)).toBeNull();
  });

  it('a save that lands is kept even if a read started during it; that read is dropped', () => {
    const t = takeQueued(queueSave(loaded, { skin: 'starship' }))!;
    const r = readStarted(t.sync);
    let s = saveLanded(r.sync, { ...S, skin: 'starship' });
    s = readLanded(s, S, r.token); // the read saw the backend before the PUT
    expect(shownSettings(s)?.skin).toBe('starship');
  });

  it('of two overlapping reads only the newer counts; a read after a save counts', () => {
    const a = readStarted(loaded);
    const b = readStarted(a.sync);
    let s = readLanded(b.sync, { ...S, skin: 'starship' }, b.token);
    s = readLanded(s, S, a.token);
    expect(s.server?.skin).toBe('starship');
    const c = readStarted(saveLanded(s, S));
    expect(readLanded(c.sync, { ...S, animations: true }, c.token).server?.animations).toBe(true);
  });

  it('a refused save falls back to the stored value, or to a newer queued change', () => {
    const t = takeQueued(queueSave(loaded, { skin: 'starship', animations: true }))!;
    const s = saveFailed(queueSave(t.sync, { animations: false }));
    expect(shownSettings(s)).toMatchObject({ skin: S.skin, animations: false });
    expect(takeQueued(s)?.send).toEqual({ animations: false });
  });
});
