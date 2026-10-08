import { describe, expect, it } from 'vitest';
import { ANSWER_MS, createOpenWatcher, OPEN_GIVE_UP_MS, OPEN_POLL_MS, type OpenEnd } from './opening';
import type { OpenState } from './types/generated';

/** A fake clock: timers run only when the test advances time. */
function clock() {
  let t = 0;
  let ids = 0;
  let timers: { id: number; at: number; f: () => void }[] = [];
  return {
    now: () => t,
    setTimer: (f: () => void, ms: number) => { timers.push({ id: ++ids, at: t + ms, f }); return ids; },
    clearTimer: (id: unknown) => { timers = timers.filter((x) => x.id !== id); },
    pending: () => timers.length,
    /** Move to the next timer and run it, then let the promises it started settle. */
    async step() {
      timers.sort((a, b) => a.at - b.at);
      const next = timers.shift();
      if (!next) throw new Error('no timer');
      t = next.at;
      next.f();
      for (let i = 0; i < 5; i++) await Promise.resolve();
    },
  };
}

function rig(answers: Record<string, () => OpenState | Promise<OpenState>>) {
  const c = clock();
  const asked: { token: string; at: number }[] = [];
  const ends: [string, OpenEnd][] = [];
  const w = createOpenWatcher({
    state: async (token) => {
      asked.push({ token, at: c.now() });
      const a = answers[token];
      if (!a) throw Object.assign(new Error('no such open'), { status: 404 });
      return a();
    },
    now: c.now,
    setTimer: c.setTimer,
    clearTimer: c.clearTimer,
  });
  const watch = (token: string) => w.watch(token, (end) => ends.push([token, end]));
  return { c, w, asked, ends, watch };
}

describe('open watcher', () => {
  it('asks every OPEN_POLL_MS while waiting and stops once the script ran', async () => {
    let state: OpenState = 'waiting';
    const r = rig({ a: () => state });
    expect(r.c.pending()).toBe(0);
    r.watch('a');
    expect(r.asked).toEqual([]);
    await r.c.step();
    await r.c.step();
    expect(r.asked.map((q) => q.at)).toEqual([OPEN_POLL_MS, 2 * OPEN_POLL_MS]);
    expect(OPEN_POLL_MS).toBeGreaterThanOrEqual(1000);
    state = 'started';
    await r.c.step();
    expect(r.ends).toEqual([['a', 'started']]);
    // Nothing left to watch: no timer, no more requests.
    expect(r.c.pending()).toBe(0);
    expect(r.w.size()).toBe(0);
  });

  it('reports a stalled terminal once, and an unknown token as unknown', async () => {
    let n = 0;
    const r = rig({ s: () => (++n >= 3 ? 'stalled' : 'waiting') });
    r.watch('s');
    r.watch('gone');
    await r.c.step();
    expect(r.ends).toEqual([['gone', 'unknown']]);
    await r.c.step();
    await r.c.step();
    expect(r.ends).toEqual([['gone', 'unknown'], ['s', 'stalled']]);
    expect(r.c.pending()).toBe(0);
  });

  it('gives up after OPEN_GIVE_UP_MS of failed or waiting answers', async () => {
    const r = rig({ w: () => { throw new Error('ipc hiccup'); } });
    r.watch('w');
    while (r.ends.length === 0) await r.c.step();
    expect(r.ends).toEqual([['w', 'unknown']]);
    expect(r.c.now()).toBeGreaterThanOrEqual(OPEN_GIVE_UP_MS);
    expect(r.c.now()).toBeLessThan(OPEN_GIVE_UP_MS + 2 * OPEN_POLL_MS);
    expect(r.c.pending()).toBe(0);
  });

  it('a request that never answers does not stop the others or the give-up', async () => {
    const r = rig({ hang: () => new Promise<OpenState>(() => {}), ok: () => 'started' });
    r.watch('hang');
    r.watch('ok');
    while (r.ends.length < 2) await r.c.step();
    expect(r.ends).toEqual([['ok', 'started'], ['hang', 'unknown']]);
    expect(r.c.now()).toBeLessThan(OPEN_GIVE_UP_MS + ANSWER_MS + 2 * OPEN_POLL_MS);
    expect(r.c.pending()).toBe(0);
  });

  it('keeps one timer for several opens', async () => {
    const r = rig({ a: () => 'waiting', b: () => 'waiting' });
    r.watch('a');
    r.watch('b');
    expect(r.c.pending()).toBe(1);
    await r.c.step();
    expect(r.asked.map((q) => q.token)).toEqual(['a', 'b']);
    expect(r.c.pending()).toBe(1);
  });
});
