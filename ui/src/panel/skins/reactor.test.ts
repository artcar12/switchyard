import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { contrast } from '../legend';
import css from './reactor.css?raw';
import reactorSrc from './reactor.tsx?raw';
import { channel, reactor, RX_NEEDLE, RX_SWING, rxLine, rxStamp } from './reactor';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, provider: 'claude_code', kind: 'cli', tags: [], ...over,
});
const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');

/** The declarations of the rule whose selector is exactly `sel`. */
function rule(sel: string): Record<string, string> {
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1].trim() !== sel) continue;
    return Object.fromEntries(m[2].split(';').filter((d) => d.includes(':'))
      .map((d) => [d.slice(0, d.indexOf(':')).trim(), d.slice(d.indexOf(':') + 1).trim().replace(/\s+/g, ' ')]));
  }
  throw new Error(`reactor.css has no ${sel}`);
}
const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(' ');

/** The body of a @keyframes block. */
function keyframes(name: string): string {
  const at = plain.indexOf(`@keyframes ${name} {`);
  if (at < 0) throw new Error(`reactor.css has no @keyframes ${name}`);
  let depth = 0, i = plain.indexOf('{', at);
  const start = i + 1;
  for (; i < plain.length; i++) {
    depth += plain[i] === '{' ? 1 : plain[i] === '}' ? -1 : 0;
    if (depth === 0) break;
  }
  return plain.slice(start, i);
}

describe('Reactor', () => {
  it('gives every status, and pinned idle, its own lamp and its own stamp', () => {
    const all = [...STATUSES.map((s) => tile({ status: s })), tile({ status: 'idle', pinned: true })];
    const lamps = all.map((t) => reactor.style(t)['--c']);
    for (const l of lamps) expect(l).toMatch(/^\d+ \d+ \d+$/);
    expect(new Set(lamps).size).toBe(all.length);
    // The stamp's word tells the statuses apart; pinned idle is STBY in its own colour.
    expect(new Set(STATUSES.map((s) => rxStamp(tile({ status: s })).text)).size).toBe(STATUSES.length);
    expect(new Set(all.map((t) => rxStamp(t).color)).size).toBe(all.length);
    expect(all.map((t) => reactor.style(t)['--sc'])).toEqual(all.map((t) => rxStamp(t).color));
  });

  it('stamps session-tiles’ words, FAULT for an error', () => {
    const text = (over: Partial<Tile>) => rxStamp(tile(over)).text;
    expect(['waiting', 'busy', 'idle', 'error', 'dormant', 'offline'].map((s) => text({ status: s as TileStatus })))
      .toEqual(['SCRAM', 'RUN', 'STBY', 'FAULT', 'COLD', 'OFF']);
    // Held (SY-42) is Switchyard's.
    expect(text({ status: 'held' })).toBe('HOLD');
    expect(text({ status: 'idle', pinned: true })).toBe('STBY');
  });

  it('says what a waiting or failed session needs, and channel and project otherwise', () => {
    const line = (over: Partial<Tile>) => rxLine(tile(over));
    expect(line({ status: 'waiting' })).toEqual({ text: 'OPERATOR REQUIRED', alarm: true });
    expect(line({ status: 'waiting', waitingFor: 'tool_use' })).toEqual({ text: 'TOOL USE', alarm: true });
    expect(line({ status: 'error' })).toEqual({ text: 'SYSTEM FAULT', alarm: true });
    expect(line({ status: 'error', errorKind: 'rate_limit' })).toEqual({ text: 'RATE LIMIT', alarm: true });
    expect(line({ id: 'x', status: 'busy', project: 'demo' })).toEqual({ text: `${channel('x')} · demo`, alarm: false });
    expect(line({ id: 'x', status: 'idle', project: '' }).text).toBe(channel('x'));
    expect(line({ status: 'held', holdNote: 'CI run' })).toEqual({ text: 'CI RUN', alarm: false });
    expect(line({ id: 'x', status: 'held', project: 'demo' }).text).toBe(`${channel('x')} · demo`);
  });

  it('numbers channels as session-tiles did: stable, two digits', () => {
    // h = 7; h = h * 31 + scalar (wrapping UInt32): "a" is 7 * 31 + 97 = 314, so CH-14.
    expect(channel('a')).toBe('CH-14');
    expect(channel('')).toBe('CH-07');
    expect(channel('session-0001')).toBe(channel('session-0001'));
    // Long ids wrap around 2^32 rather than lose precision.
    const id = 'f3b5c2d0-1a2b-4c3d-8e9f-0123456789ab';
    let h = 7n;
    for (const ch of id) h = (h * 31n + BigInt(ch.codePointAt(0)!)) % 2n ** 32n;
    expect(channel(id)).toBe(`CH-${String(h % 100n).padStart(2, '0')}`);
    for (const id2 of ['x', 'yy', 'a-much-longer-id', '😀']) expect(channel(id2)).toMatch(/^CH-\d\d$/);
  });

  it('swings the waiting and busy needles from their first keyframe, and rests the others', () => {
    expect(RX_SWING).toEqual({ waiting: 'swing-wait', busy: 'swing-run' });
    const first = (name: string) => Number(keyframes(`rx-${name}`).match(/0%\s*\{\s*transform:\s*rotate\((-?[\d.]+)deg\)/)![1]);
    expect(first('swing-wait')).toBe(RX_NEEDLE.waiting);
    expect(first('swing-run')).toBe(RX_NEEDLE.busy);
    for (const [status, name] of Object.entries(RX_SWING)) {
      const body = keyframes(`rx-${name}`);
      // Loops back to where it started.
      const all = [...body.matchAll(/rotate\((-?[\d.]+)deg\)/g)].map((m) => Number(m[1]));
      expect(all.at(-1), status).toBe(all[0]);
      expect(plain).toMatch(new RegExp(`\\.ndl\\.${name} \\{ animation: rx-${name} [\\d.]+s ease-in-out infinite; \\}`));
    }
    // Every needle stays on the scale (-60..60).
    for (const a of Object.values(RX_NEEDLE)) expect(Math.abs(a)).toBeLessThanOrEqual(60);
  });

  it('loops only the lamp blink (shared) and the needles, so animations off stops everything', () => {
    const anims = [...plain.matchAll(/animation(?:-name)?\s*:\s*([\w-]+)/g)].map((m) => m[1]);
    expect(anims.sort()).toEqual(['rx-swing-run', 'rx-swing-wait']);
    expect([...plain.matchAll(/@keyframes\s+([\w-]+)/g)].map((m) => m[1]).sort()).toEqual(['rx-swing-run', 'rx-swing-wait']);
  });

  it('clamps the title to two lines', () => {
    expect(plain).toMatch(/\.rxm \.name \{[^}]*-webkit-line-clamp: 2;/);
  });

  it('letters its banners in dark inks that read on their placards (4.5:1 at least)', () => {
    for (const kind of ['err', 'warn']) {
      const r = rule(`.rx .banner.${kind}`);
      expect(r.color, kind).toMatch(/^#[\da-f]{6}$/);
      expect(r.background, kind).toMatch(/^#[\da-f]{6}$/);
      expect(contrast(rgb(r.color), rgb(r.background)), kind).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('drops the clock, then the tags, then the dial when the row is short, and never the lamp or stamp', () => {
    const inst = rule('.rxm .row .inst');
    expect(inst['flex-direction']).toBe('row-reverse');
    expect(inst['flex-wrap']).toBe('wrap');
    expect(inst.overflow).toBe('hidden');
    expect(inst['min-width']).toBe('0');
    const sp = inst.gap.indexOf(' ');
    const rowGap = inst.gap.slice(0, sp), colGap = inst.gap.slice(sp + 1);
    expect(parseFloat(rowGap)).toBeGreaterThan(28);
    // The ::before's margin cancels the gap after it, so the dial needs exactly its own width.
    expect(rule('.rxm .row .inst::before')['margin-left']).toBe(colGap.replace('calc(', 'calc(-'));
    const id = rule('.rxm .row .id');
    expect(id.flex).toBe('0 1 auto');
    expect(rule('.rxm .row').overflow).toBe('hidden');
    expect(rule('.rxm .row')['flex-wrap']).toBeUndefined();
    // Markup order, right to left: dial, tags, clock.
    const src = reactorSrc.slice(reactorSrc.indexOf('<span class="inst">'));
    const at = (s: string) => src.indexOf(s);
    expect(at('<Dial')).toBeLessThan(at('class="tags"'));
    expect(at('class="tags"')).toBeLessThan(at('class="clk"'));
  });

  it('keeps the lamp glow inside the tile: the row reaches out exactly as far as the body padding', () => {
    const pad = rule('.rxm .body').padding.split(/ (?=calc)/);
    const row = rule('.rxm .row');
    expect(row.padding).toBe(`8px ${pad[1]}`);
    expect(row.margin).toBe(`-8px ${pad[1].replace('calc(', 'calc(-')}`);
  });
});
