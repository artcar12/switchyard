import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { trackOf } from '../effects';
import { MH_TORCH, medievalHall, mhDim, mhLabel } from './medieval_hall';
import { onTracks } from './tree';
import css from './medieval_hall.css?raw';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
});
const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');

/** The declarations of the first rule whose selector is exactly `sel`. */
function decls(sel: string): Record<string, string> {
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1].trim().replace(/\s+/g, ' ') !== sel) continue;
    return Object.fromEntries(m[2].split(';').filter((d) => d.includes(':'))
      .map((d) => [d.slice(0, d.indexOf(':')).trim(), d.slice(d.indexOf(':') + 1).trim().replace(/\s+/g, ' ')]));
  }
  throw new Error(`medieval_hall.css has no ${sel}`);
}

describe('Medieval Hall', () => {
  it('fits its name under SKIN', () => {
    expect(medievalHall.short).toBe('MEDIEVAL');
    expect(medievalHall.short.length).toBeLessThanOrEqual(9);
  });

  it('gives every status, and pinned idle, its own tincture', () => {
    const colours = STATUSES.map((s) => medievalHall.style(tile({ status: s }))['--c']);
    colours.push(medievalHall.style(tile({ status: 'idle', pinned: true }))['--c']);
    for (const c of colours) expect(String(c)).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
    expect(new Set(colours).size).toBe(STATUSES.length + 1);
  });

  it('hangs idle, dormant and offline banners dim, but not a pinned idle one', () => {
    const dim = (over: Partial<Tile>) => mhDim(tile(over));
    expect(dim({ status: 'idle' })).toBe(true);
    expect(dim({ status: 'dormant' })).toBe(true);
    expect(dim({ status: 'offline' })).toBe(true);
    expect(dim({ status: 'idle', pinned: true })).toBe(false);
    for (const s of ['waiting', 'busy', 'held', 'error', 'unknown'] as const) expect(dim({ status: s }), s).toBe(false);
    expect(medievalHall.style(tile({ status: 'dormant' }))).toMatchObject({ '--a': 0.55, '--g': 0.45 });
    expect(medievalHall.style(tile({ status: 'busy' }))['--a']).toBeUndefined();
  });

  it('names every status in its status line, each in its own colour', () => {
    const label = (over: Partial<Tile>) => mhLabel(tile(over)).text;
    expect(label({ status: 'waiting' })).toBe('Summons: thy presence');
    expect(label({ status: 'waiting', waitingFor: 'tool_use' })).toBe('Summons: tool use');
    expect(label({ status: 'busy' })).toBe('At work');
    expect(label({ status: 'idle' })).toBe('At rest');
    expect(label({ status: 'held' })).toBe('Abiding');
    expect(label({ status: 'held', holdNote: 'CI run' })).toBe('Abiding: CI run');
    expect(label({ status: 'error' })).toBe('Stricken');
    expect(label({ status: 'error', errorKind: 'rate_limit' })).toBe('Stricken: rate limit');
    expect(label({ status: 'unknown' })).toBe('Fate unknown');
    expect(label({ status: 'dormant' })).toBe('Slumbering');
    expect(label({ status: 'offline' })).toBe('Departed');
    const classes = STATUSES.map((s) => mhLabel(tile({ status: s })).cls);
    expect(new Set(classes).size).toBe(STATUSES.length);
    for (const c of classes) expect(decls(`.hb .why.${c}`).color, c).toBeTruthy();
  });

  it('flickers only the torch, by opacity, on a summoning banner', () => {
    const fx = (s: TileStatus) => onTracks(medievalHall.Tile({ t: tile({ status: s }), now: 0, badges: null }))
      .map((n) => `${n.cls}:${n.fx}`);
    expect(fx('waiting')).toEqual([`l glow torch:${MH_TORCH}`, `t charge torch:${MH_TORCH}`]);
    for (const s of STATUSES.filter((x) => x !== 'waiting')) expect(fx(s), s).toEqual([]);
    // Flicker.torch's keyframes (1.4 s), each held for 140 ms.
    const torch = trackOf(MH_TORCH)!;
    expect(torch.prop).toBe('opacity');
    expect(torch.step * torch.values.length).toBe(1400);
    expect(torch.values.map(Number)).toEqual([1, 0.72, 0.95, 0.6, 0.88, 0.78, 1, 0.66, 0.9, 0.82]);
    expect(plain).not.toMatch(/animation|@keyframes/);
  });
});
