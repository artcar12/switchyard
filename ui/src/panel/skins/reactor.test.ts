import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { contrast } from '../legend';
import css from './reactor.css?raw';
import reactorSrc from './reactor.tsx?raw';
import { trackOf } from '../effects';
import { channel, reactor, RX_NEEDLE, RX_STEP, RX_SWING, rxLine, rxStamp } from './reactor';
import { onTracks } from './tree';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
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

  it('swings the waiting and busy needles from their rest angle, and rests the others', () => {
    expect(Object.keys(RX_SWING).sort()).toEqual(['busy', 'waiting']);
    const deg = (v: string) => Number(v.match(/^rotate\((-?[\d.]+)deg\)$/)![1]);
    for (const [status, name] of Object.entries(RX_SWING)) {
      const t = trackOf(name!)!;
      expect(t.prop, status).toBe('transform');
      expect(t.step, status).toBe(RX_STEP);
      expect(deg(t.values[0]), status).toBe(RX_NEEDLE[status as TileStatus]);
    }
    // Trembling in the red: session-tiles' keyframes, each held one step.
    expect(trackOf(RX_SWING.waiting!)!.values.map(deg)).toEqual([55, 59, 53, 58, 54]);
    // Hunting: its keyframes every third step, eased between, 3.15 s a loop.
    const run = trackOf(RX_SWING.busy!)!.values.map(deg);
    expect(run).toHaveLength(21);
    expect([0, 3, 6, 9, 12, 15, 18].map((i) => run[i])).toEqual([-25, 20, -5, 38, 5, 30, -15]);
    // Every needle stays on the scale (-60..60).
    for (const a of [...Object.values(RX_NEEDLE), ...run]) expect(Math.abs(a)).toBeLessThanOrEqual(60);
  });

  it('steps only the SCRAM lamps and the needles, on one grid, so animations off stops everything', () => {
    const fx = (s: TileStatus) => onTracks(reactor.Tile({ t: tile({ status: s }), now: 0, badges: null })).map((n) => `${n.cls}:${n.fx}`);
    const lamp = 'fill:blink-0.15-450';
    expect(fx('waiting')).toEqual([lamp, `ndl:${RX_SWING.waiting}`]);
    expect(fx('busy')).toEqual([`ndl:${RX_SWING.busy}`]);
    for (const s of ['idle', 'error', 'unknown', 'dormant', 'offline'] as const) expect(fx(s), s).toEqual([]);
    expect(trackOf('blink-0.15-450')!.step % RX_STEP).toBe(0);
    // The header's SCRAM lamp flashes only while a session waits.
    const head = (s: TileStatus) => onTracks(reactor.Header({ tiles: [tile({ status: s })], close: null })).map((n) => n.fx);
    expect(head('waiting')).toEqual(['blink-0.15-450']);
    expect(head('busy')).toEqual([]);
    expect(plain).not.toMatch(/animation|@keyframes/);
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
