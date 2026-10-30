import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { classic, classicLabel, shortDuration } from './classic';
import css from './classic.css?raw';

const MIN = 60_000;
const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
});

/** The custom properties set in the first rule whose selector is exactly `sel`. */
function vars(sel: string): Record<string, string> {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1].trim() !== sel) continue;
    return Object.fromEntries([...m[2].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)].map((d) => [d[1], d[2].trim().replace(/\s+/g, ' ')]));
  }
  throw new Error(`classic.css has no ${sel}`);
}

describe('Classic', () => {
  it('shows session-tiles’ short duration', () => {
    const now = 1_000 * MIN;
    expect(shortDuration(now, now)).toBe('0m');
    expect(shortDuration(now - 12 * MIN - 59_000, now)).toBe('12m');
    expect(shortDuration(now - 185 * MIN, now)).toBe('3h 05m');
    expect(shortDuration(now + 5_000, now)).toBe('0m');
  });

  it('names every status that its colour alone doesn’t', () => {
    const label = (over: Partial<Tile>) => classicLabel(tile(over))?.text ?? null;
    expect(label({ status: 'waiting' })).toBe('Waiting');
    expect(label({ status: 'waiting', waitingFor: 'tool_use' })).toBe('Waiting: tool use');
    expect(label({ status: 'error' })).toBe('Error');
    expect(label({ status: 'error', errorKind: 'rate_limit' })).toBe('Error: rate limit');
    expect(label({ status: 'unknown' })).toBe('Status: unknown');
    expect(label({ status: 'held' })).toBe('Held');
    expect(label({ status: 'held', holdNote: 'CI run' })).toBe('Held: CI run');
    expect(label({ status: 'dormant' })).toBe('Not running');
    expect(label({ status: 'offline' })).toBe('Offline');
    expect(label({ status: 'busy' })).toBeNull();
    expect(label({ status: 'idle' })).toBeNull();
  });

  it('gives every status, and pinned idle, its own colour in dark and in light mode', () => {
    const keys = STATUSES.map((s) => classic.style(tile({ status: s }))['--c']);
    keys.push(classic.style(tile({ status: 'idle', pinned: true }))['--c']);
    expect(new Set(keys).size).toBe(STATUSES.length + 1);
    const names = keys.map((k) => String(k).match(/^var\((--cl-[\w-]+)\)$/)![1]);
    for (const sel of ['.classic', ':root[data-theme="light"] .classic', ':root:not([data-theme="dark"]) .classic']) {
      const v = vars(sel);
      const values = names.map((n) => v[n]);
      for (const [i, x] of values.entries()) expect(x, `${sel} ${names[i]}`).toMatch(/^rgb\(/);
      expect(new Set(values).size, sel).toBe(names.length);
    }
    expect(vars(':root:not([data-theme="dark"]) .classic')).toEqual(vars(':root[data-theme="light"] .classic'));
  });

  it('has no looping effects, so animations off leaves nothing running', () => {
    expect(css.replace(/\/\*[\s\S]*?\*\//g, '')).not.toMatch(/@keyframes|animation/);
  });
});
