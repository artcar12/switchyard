import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { ssLabel, starship } from './starship';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
});

describe('Starship', () => {
  it('gives every status, and pinned idle, its own colour', () => {
    const keys = STATUSES.map((s) => starship.style(tile({ status: s }))['--c']);
    keys.push(starship.style(tile({ status: 'idle', pinned: true }))['--c']);
    for (const k of keys) expect(String(k)).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
    expect(new Set(keys).size).toBe(STATUSES.length + 1);
  });

  it('names every status in its status line, a held one with its note', () => {
    const label = (over: Partial<Tile>) => ssLabel(tile(over));
    expect(label({ status: 'waiting' })).toBe('⚠ AWAITING ORDERS');
    expect(label({ status: 'held' })).toBe('⏸ HOLD');
    expect(label({ status: 'held', holdNote: 'CI run' })).toBe('⏸ HOLD · CI RUN');
    expect(label({ status: 'idle' })).toBe('STANDBY');
    expect(new Set(STATUSES.map((s) => label({ status: s }))).size).toBe(STATUSES.length);
  });
});
