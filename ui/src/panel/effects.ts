// The skins' looping effects (SY-40): blinks, chases, level meters, flickers and needles, stepped by
// one JS ticker instead of running as CSS animations. While any CSS animation runs, WebKitGTK paints
// every frame at the display rate (17-22% of a core on the Latitude, SY-10); here the page changes,
// and so is painted, only when an effect takes its next step, a few times a second.
//
// An effect is a track: a property (opacity or transform), a step in ms and the values it takes in
// turn, one per step, looping. A skin puts an element on a track with `fx(name)` (a data-fx
// attribute; data-fx-k delays it by k steps, as a chase's k-th segment). Values are read off the
// wall clock, so effects with the same step stay in step however late their tile appeared. The
// Panel keeps one Ticker: after every render it hands the ticker the shell's data-fx elements, and
// the ticker writes each element's value inline, only when it changes, then sets one timer for the
// next change of any of them. No effect on screen, no timer. With the animation switch off (or the
// OS's reduce-motion setting on) the ticker stops and takes its values off again, so every element
// shows the resting look its CSS gives it.
import { useEffect, useLayoutEffect, useState } from 'preact/hooks';

export type FxProp = 'opacity' | 'transform';

export interface Track {
  prop: FxProp;
  /** Ms per step; the track loops every values.length steps. */
  step: number;
  values: readonly string[];
}

const TRACKS = new Map<string, Track>();

/** Defines a track under a name (once, at module load) and returns the name. */
export function defineTrack(name: string, t: Track): string {
  if (!(t.step > 0) || t.values.length === 0) throw new Error(`effect track ${name}: needs a step and values`);
  // The shared shapes (blinkTrack, chaseTrack) define the same name again with the same track; a
  // different track under a taken name would step one skin's elements on another's values. Not
  // under vite dev (import.meta.hot), where a hot-updated skin redefines the tracks it edited; the
  // tests load every skin with the guard on.
  const was = TRACKS.get(name);
  const same = was && was.prop === t.prop && was.step === t.step && was.values.length === t.values.length
    && was.values.every((v, i) => v === t.values[i]);
  if (was && !same && !import.meta.hot) {
    throw new Error(`effect track ${name}: already defined differently`);
  }
  TRACKS.set(name, t);
  return name;
}

export const trackOf = (name: string): Track | undefined => TRACKS.get(name);
export const trackNames = (): string[] => [...TRACKS.keys()];

/** The attributes that put an element on a track, k steps behind it. */
export function fx(name: string, k = 0): Record<string, string> {
  return k ? { 'data-fx': name, 'data-fx-k': String(k) } : { 'data-fx': name };
}

const n2 = (v: number) => String(Math.round(v * 1000) / 1000);
const mod = (i: number, n: number) => ((i % n) + n) % n;

/** The value an element k steps behind shows at `now` (ms on the wall clock). */
export function valueAt(t: Track, now: number, k = 0): string {
  return t.values[mod(Math.floor(now / t.step) - k, t.values.length)];
}

/** When that value next changes: a step boundary, or Infinity for a track that never changes. */
export function nextChange(t: Track, now: number, k = 0): number {
  const i = Math.floor(now / t.step);
  const v = t.values[mod(i - k, t.values.length)];
  for (let j = 1; j <= t.values.length; j++) {
    if (t.values[mod(i + j - k, t.values.length)] !== v) return (i + j) * t.step;
  }
  return Infinity;
}

// ---- the shared track shapes

/** LayerEffects' blink (opacity 1 → low over `period` ms and back) as an on/off blink: full for
 *  one period, low for the next. */
export function blinkTrack(low: number, period: number): string {
  return defineTrack(`blink-${n2(low)}-${period}`, { prop: 'opacity', step: period, values: ['1', n2(low)] });
}

/** LEDChase: one lit segment, a 0.55 and 0.3 tail, the rest at 0.12, moving one segment per step.
 *  The k-th segment is put on it k steps behind (fx(name, k)). */
export function chaseTrack(n: number, step: number): string {
  const values = Array.from({ length: n }, (_, i) => n2([1, 0.55, 0.3][i] ?? 0.12));
  return defineTrack(`chase-${n}-${step}`, { prop: 'opacity', step, values });
}

/** CSS's ease-in-out (cubic-bezier(.42, 0, .58, 1)) at x in [0, 1]. */
export function easeInOut(x: number): number {
  // Solve the curve's x(s) = x for s by bisection, then return y(s).
  const bez = (s: number, a: number, b: number) => 3 * a * s * (1 - s) ** 2 + 3 * b * s * s * (1 - s) + s ** 3;
  let lo = 0, hi = 1;
  for (let i = 0; i < 30; i++) {
    const mid = (lo + hi) / 2;
    if (bez(mid, 0.42, 0.58) < x) lo = mid; else hi = mid;
  }
  return bez((lo + hi) / 2, 0, 1);
}

/** Samples a `period`-ms loop every `step` ms: `at` gives the loop's value at a point of it (0 to
 *  1). As many samples as it takes for them to repeat, so a track of them loops seamlessly. */
export function sampled(period: number, step: number, at: (phase: number) => number): number[] {
  const n = period / gcd(period, step);
  return Array.from({ length: n }, (_, i) => at(((i * step) % period) / period));
}

/** Evenly spaced keyframes, eased between, looping back to the first (a CSS keyframe list). */
export const keyframes = (kf: number[]) => (phase: number) => {
  const x = phase * kf.length, i = Math.floor(x) % kf.length;
  return kf[i] + (kf[(i + 1) % kf.length] - kf[i]) * easeInOut(x - Math.floor(x));
};

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

// ---- the ticker

/** What the ticker needs of an element (an HTMLElement has it). */
export interface FxElement {
  getAttribute(name: string): string | null;
  style: { setProperty(prop: string, value: string): void; removeProperty(prop: string): string };
}

export interface Clock {
  now(): number;
  setTimeout(f: () => void, ms: number): unknown;
  clearTimeout(id: unknown): void;
}

const WALL: Clock = {
  now: () => Date.now(),
  setTimeout: (f, ms) => window.setTimeout(f, ms),
  clearTimeout: (id) => window.clearTimeout(id as number),
};

interface Entry { track: Track; k: number; value: string | null }

export class Ticker {
  private els = new Map<FxElement, Entry>();
  private timer: unknown = null;
  constructor(private clock: Clock = WALL) {}

  /** Whether a step is waiting on the timer. */
  get running(): boolean { return this.timer !== null; }
  /** How many elements are on a track. */
  get size(): number { return this.els.size; }

  /** Puts the ticker on these elements (every data-fx element on screen), drops the ones that are
   *  gone or off their track, applies the current values and sets the timer. */
  sync(els: Iterable<FxElement>) {
    const seen = new Set<FxElement>();
    for (const el of els) {
      const track = trackOf(el.getAttribute('data-fx') ?? '');
      if (!track) continue;
      const k = Number(el.getAttribute('data-fx-k')) || 0;
      const was = this.els.get(el);
      if (was && was.track === track && was.k === k) { seen.add(el); continue; }
      if (was && was.track.prop !== track.prop) el.style.removeProperty(was.track.prop);
      this.els.set(el, { track, k, value: null });
      seen.add(el);
    }
    for (const [el, e] of this.els) {
      if (!seen.has(el)) { el.style.removeProperty(e.track.prop); this.els.delete(el); }
    }
    this.tick();
  }

  /** Stops the timer and takes every value off, back to the CSS's resting look. */
  stop() {
    this.cancel();
    for (const [el, e] of this.els) el.style.removeProperty(e.track.prop);
    this.els.clear();
  }

  private cancel() {
    if (this.timer !== null) this.clock.clearTimeout(this.timer);
    this.timer = null;
  }

  private tick = () => {
    this.cancel();
    const now = this.clock.now();
    let next = Infinity;
    for (const [el, e] of this.els) {
      const v = valueAt(e.track, now, e.k);
      if (v !== e.value) { el.style.setProperty(e.track.prop, v); e.value = v; }
      next = Math.min(next, nextChange(e.track, now, e.k));
    }
    // 1 ms past the boundary, so the step has turned when the timer fires.
    if (next < Infinity) this.timer = this.clock.setTimeout(this.tick, next - now + 1);
  };
}

// ---- the panel's hook

const REDUCE = '(prefers-reduced-motion: reduce)';
const reduced = () => typeof matchMedia === 'function' && matchMedia(REDUCE).matches;

/** Whether the OS asks for reduced motion, followed live. */
function useReducedMotion(): boolean {
  const [on, setOn] = useState(reduced);
  useEffect(() => {
    if (typeof matchMedia !== 'function') return;
    const q = matchMedia(REDUCE);
    const f = () => setOn(q.matches);
    q.addEventListener?.('change', f);
    return () => q.removeEventListener?.('change', f);
  }, []);
  return on;
}

/** Runs the skins' effects inside `root` while `on` (the animation switch) is, and the OS doesn't
 *  ask for reduced motion: after every render of the calling component, and stopped on unmount.
 *  Returns whether they run (the shell's data-steps, which scopes the skins' will-change). */
export function useEffectTicker(root: { current: HTMLElement | null }, on: boolean): boolean {
  const [own] = useState(() => new Ticker());
  const reduce = useReducedMotion(); // called on every render: hooks keep their order
  const run = on && !reduce;
  useLayoutEffect(() => {
    if (run && root.current) own.sync(root.current.querySelectorAll<HTMLElement>('[data-fx]'));
    else own.stop();
  });
  useEffect(() => () => own.stop(), [own]);
  return run;
}
