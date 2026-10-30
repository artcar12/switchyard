import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { djDeck, djLabel } from './dj_deck';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
});

describe('DJ Deck', () => {
  it('gives every status, and pinned idle, its own colour, and every status a level', () => {
    const keys = STATUSES.map((s) => djDeck.style(tile({ status: s }))['--c']);
    keys.push(djDeck.style(tile({ status: 'idle', pinned: true }))['--c']);
    for (const k of keys) expect(String(k)).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
    expect(new Set(keys).size).toBe(STATUSES.length + 1);
    for (const s of STATUSES) expect(djDeck.style(tile({ status: s }))['--lv0'], s).toBeTypeOf('number');
  });

  it('labels a held pad with its note; busy and idle pads stay unlabelled', () => {
    const label = (over: Partial<Tile>) => djLabel(tile(over));
    expect(label({ status: 'held' })).toBe('⏸ PAUSE');
    expect(label({ status: 'held', holdNote: 'CI run' })).toBe('⏸ PAUSE · CI RUN');
    expect(label({ status: 'busy' })).toBeNull();
    expect(label({ status: 'idle' })).toBeNull();
  });
});
