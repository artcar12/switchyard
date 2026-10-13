import { describe, expect, it } from 'vitest';
import {
  blinkTrack, chaseTrack, defineTrack, easeInOut, fx, keyframes, nextChange, sampled, Ticker, trackOf, valueAt, type Clock,
  type FxElement,
} from './effects';

/** A clock whose time and single timer the test moves by hand. */
function fakeClock(start = 0) {
  let now = start, id = 0;
  const timers = new Map<number, { at: number; f: () => void }>();
  const clock: Clock = {
    now: () => now,
    setTimeout: (f, ms) => { timers.set(++id, { at: now + ms, f }); return id; },
    clearTimeout: (i) => { timers.delete(i as number); },
  };
  return {
    clock, timers,
    /** Moves time on, firing each timer that falls due, in order. */
    advance(ms: number) {
      const end = now + ms;
      for (;;) {
        const due = [...timers.entries()].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!due) break;
        timers.delete(due[0]);
        now = due[1].at;
        due[1].f();
      }
      now = end;
    },
  };
}

/** An element on a track, recording what the ticker writes. */
function el(name: string | null, k = 0) {
  const attrs: Record<string, string> = name ? fx(name, k) : {};
  const style: Record<string, string> = {};
  const writes: string[] = [];
  const e: FxElement & { style: Record<string, unknown>; attrs: Record<string, string>; writes: string[]; css: Record<string, string> } = {
    attrs, writes, css: style,
    getAttribute: (n) => attrs[n] ?? null,
    style: {
      setProperty: (p: string, v: string) => { style[p] = v; writes.push(`${p}=${v}`); },
      removeProperty: (p: string) => { const v = style[p] ?? ''; delete style[p]; writes.push(`-${p}`); return v; },
    },
  };
  return e;
}

describe('tracks', () => {
  it('read their value off the wall clock, k steps behind for a delayed element', () => {
    const t = { prop: 'opacity' as const, step: 100, values: ['1', '0.5', '0.2'] };
    expect([0, 99, 100, 250, 300, 1234].map((n) => valueAt(t, n))).toEqual(['1', '1', '0.5', '0.2', '1', '1']);
    expect([0, 100, 200].map((n) => valueAt(t, n, 1))).toEqual(['0.2', '1', '0.5']);
    // Same step, same phase, however late the element appeared.
    expect(valueAt(t, 3_000_050)).toBe(valueAt(t, 50));
  });

  it('change at the next step boundary where the value differs, skipping held values', () => {
    const t = { prop: 'opacity' as const, step: 100, values: ['1', '1', '1', '0', '1'] };
    expect(nextChange(t, 0)).toBe(300);
    expect(nextChange(t, 310)).toBe(400);
    expect(nextChange(t, 420)).toBe(800);
    expect(nextChange(t, 0, 3)).toBe(100);
    expect(nextChange({ prop: 'opacity', step: 100, values: ['1', '1'] }, 0)).toBe(Infinity);
  });

  it('come in the shared shapes: an on/off blink and an LED chase', () => {
    expect(trackOf(blinkTrack(0.25, 400))).toEqual({ prop: 'opacity', step: 400, values: ['1', '0.25'] });
    expect(blinkTrack(0.25, 400)).toBe('blink-0.25-400');
    expect(trackOf(chaseTrack(5, 100))!.values).toEqual(['1', '0.55', '0.3', '0.12', '0.12']);
    expect(trackOf(chaseTrack(3, 120))!.values).toEqual(['1', '0.55', '0.3']);
    expect(fx('a')).toEqual({ 'data-fx': 'a' });
    expect(fx('a', 2)).toEqual({ 'data-fx': 'a', 'data-fx-k': '2' });
    expect(() => defineTrack('bad', { prop: 'opacity', step: 0, values: ['1'] })).toThrow();
    // A name is one track: defined again the same is fine, differently is a mistake.
    expect(blinkTrack(0.25, 400)).toBe('blink-0.25-400');
    expect(() => defineTrack('blink-0.25-400', { prop: 'opacity', step: 400, values: ['1', '0.3'] })).toThrow();
  });

  it('sample an eased keyframe loop for as many steps as it takes to repeat', () => {
    expect(easeInOut(0)).toBeCloseTo(0, 5);
    expect(easeInOut(0.5)).toBeCloseTo(0.5, 5);
    expect(easeInOut(1)).toBeCloseTo(1, 5);
    expect(easeInOut(0.25)).toBeLessThan(0.25);
    const kf = keyframes([0, 10]);
    expect([0, 0.25, 0.5, 0.75].map(kf).map((v) => Math.round(v * 100) / 100)).toEqual([0, 5, 10, 5]);
    // A 460 ms loop sampled every 200 ms repeats after 23 samples (4.6 s).
    expect(sampled(460, 200, (x) => x)).toHaveLength(23);
    expect(sampled(600, 150, (x) => x)).toEqual([0, 0.25, 0.5, 0.75]);
  });
});

describe('the ticker', () => {
  const T = defineTrack('test-blink', { prop: 'opacity', step: 400, values: ['1', '0.2'] });
  const S = defineTrack('test-swing', { prop: 'transform', step: 150, values: ['rotate(1deg)', 'rotate(2deg)', 'rotate(3deg)'] });

  it('applies the current values at once and sets one timer for the next change', () => {
    const c = fakeClock(450);
    const tk = new Ticker(c.clock);
    const a = el(T), b = el(S, 1), none = el(null);
    tk.sync([a, b, none]);
    expect(a.css).toEqual({ opacity: '0.2' });
    expect(b.css).toEqual({ transform: 'rotate(3deg)' }); // step 3, one behind: values[2]
    expect(none.writes).toEqual([]);
    expect(tk.size).toBe(2);
    expect(c.timers.size).toBe(1);
    expect([...c.timers.values()][0].at).toBe(601); // the swing's next step, 1 ms past it
    c.advance(200); // 650: the swing stepped at 600
    expect(b.css).toEqual({ transform: 'rotate(1deg)' });
    expect(a.writes).toEqual(['opacity=0.2']); // unchanged values aren't written again
    c.advance(151); // 801: the blink turned at 800
    expect(a.css).toEqual({ opacity: '1' });
    expect(c.timers.size).toBe(1);
  });

  it('writes only on a change and wakes only for one', () => {
    const held = defineTrack('test-held', { prop: 'opacity', step: 100, values: ['1', '1', '1', '1', '0'] });
    const c = fakeClock(0);
    const tk = new Ticker(c.clock);
    const a = el(held);
    tk.sync([a]);
    let wakes = 0;
    const f = c.clock.setTimeout;
    c.clock.setTimeout = (fn, ms) => { wakes++; return f(fn, ms); };
    c.advance(1001);
    expect(a.writes).toEqual(['opacity=1', 'opacity=0', 'opacity=1', 'opacity=0', 'opacity=1']);
    expect(wakes).toBe(4); // just past 400, 500, 900 and 1000
  });

  it('takes its value off an element that left, or left its track, and moves one to a new track', () => {
    const c = fakeClock(0);
    const tk = new Ticker(c.clock);
    const a = el(T), b = el(S);
    tk.sync([a, b]);
    tk.sync([a]);
    expect(b.css).toEqual({});
    expect(tk.size).toBe(1);
    a.attrs['data-fx'] = S; // the same element, now a swinging needle
    tk.sync([a]);
    expect(a.css).toEqual({ transform: 'rotate(1deg)' });
    delete a.attrs['data-fx'];
    tk.sync([a]);
    expect(a.css).toEqual({});
    expect(tk.size).toBe(0);
    expect(c.timers.size).toBe(0); // nothing on screen, no timer
    expect(tk.running).toBe(false);
  });

  it('stops: no timer, every value taken off', () => {
    const c = fakeClock(0);
    const tk = new Ticker(c.clock);
    const a = el(T), b = el(S);
    tk.sync([a, b]);
    expect(tk.running).toBe(true);
    tk.stop();
    expect(tk.running).toBe(false);
    expect(c.timers.size).toBe(0);
    expect([a.css, b.css]).toEqual([{}, {}]);
    c.advance(5000);
    expect([a.css, b.css]).toEqual([{}, {}]);
  });
});
