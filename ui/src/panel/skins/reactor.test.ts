import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import css from './reactor.css?raw';
import { channel, reactor, RX_NEEDLE, RX_SWING, rxLine, rxStamp } from './reactor';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, archived: false, archivable: false, stale: false, provider: 'claude_code', kind: 'cli', tags: [], ...over,
});
const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');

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
});
