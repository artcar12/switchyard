import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { arcadeLabel, RA, RA_PINNED_IDLE, retroArcade, SPRITES } from './retro_arcade';
import css from './retro_arcade.css?raw';

const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, provider: 'claude_code', kind: 'cli', tags: [], ...over,
});
const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');

describe('Retro Arcade', () => {
  it('gives every status, and pinned idle, its own colour', () => {
    const keys = STATUSES.map((s) => retroArcade.style(tile({ status: s }))['--c']);
    keys.push(retroArcade.style(tile({ status: 'idle', pinned: true }))['--c']);
    expect(new Set(keys).size).toBe(STATUSES.length + 1);
    for (const k of keys) expect(String(k)).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
    expect(RA_PINNED_IDLE).toBe('92 255 92');
    // session-tiles' ArcadeSkin.color, as r g b.
    expect(RA).toMatchObject({ waiting: '255 45 111', idle: '255 225 77', busy: '61 224 255', unknown: '176 124 255',
      dormant: '106 122 176', offline: '85 85 106' });
  });

  it('names every status in arcade words, with the reason after waiting and error', () => {
    const label = (over: Partial<Tile>) => arcadeLabel(tile(over));
    expect(label({ status: 'waiting' })).toEqual({ text: 'INSERT COIN', why: null });
    expect(label({ status: 'waiting', waitingFor: 'tool_use' })).toEqual({ text: 'INSERT COIN', why: 'TOOL USE' });
    expect(label({ status: 'busy' }).text).toBe('NOW PLAYING');
    expect(label({ status: 'idle' }).text).toBe('PRESS START');
    expect(label({ status: 'idle', pinned: true }).text).toBe('PRESS START');
    expect(label({ status: 'error' })).toEqual({ text: 'TILT', why: null });
    expect(label({ status: 'error', errorKind: 'rate_limit' })).toEqual({ text: 'TILT', why: 'RATE LIMIT' });
    expect(label({ status: 'held' })).toEqual({ text: 'PAUSED', why: null });
    expect(label({ status: 'held', holdNote: 'CI run' })).toEqual({ text: 'PAUSED', why: 'CI RUN' });
    expect(label({ status: 'unknown' }).text).toBe('UNKNOWN');
    expect(label({ status: 'dormant' }).text).toBe('CONTINUE?');
    expect(label({ status: 'offline' }).text).toBe('GAME OVER');
    expect(new Set(STATUSES.map((s) => label({ status: s }).text)).size).toBe(STATUSES.length);
  });

  it('draws an 8x8 sprite of its own for every status', () => {
    for (const s of STATUSES) {
      expect(SPRITES[s], s).toHaveLength(8);
      for (const row of SPRITES[s]) expect(row, s).toMatch(/^[#.]{8}$/);
    }
    expect(new Set(STATUSES.map((s) => SPRITES[s].join('/'))).size).toBe(STATUSES.length);
  });

  it('loops only opacity, on keyframes of its own, which the shared still and reduce-motion rules stop', () => {
    const names = [...plain.matchAll(/@keyframes\s+([\w-]+)/g)].map((m) => m[1]);
    expect(names.sort()).toEqual(['arcade-attract', 'arcade-chase3', 'arcade-chase6']);
    // No skin rule sets an animation with !important, which would outrank `.still * { animation: none !important }`.
    expect(plain).not.toMatch(/animation[^;]*!important/);
    // The chase's segments keep the shared .chase opacity (0.12, and 0.3 at rest when still).
    expect(plain).not.toMatch(/\.chase i\s*\{[^}]*opacity/);
  });
  it('keeps its pixels crisp, its title glow unclipped and its status word whole', () => {
    // Stars: crisp 1 and 2 px squares in SVG tiles, not soft radial dots.
    const stars = [...plain.matchAll(/%3Crect x='(\d+)' y='(\d+)' width='(\d)' height='\3'/g)];
    expect(stars).toHaveLength(14);
    for (const m of stars) expect(['1', '2']).toContain(m[3]);
    expect((plain.match(/shape-rendering='crispEdges'/g) ?? []).length).toBe(14);
    // The glow (6 px) fits in the title's padding, which a matching negative margin takes back.
    expect(plain).toMatch(/\.arcade \.hdr \.title \{[^}]*padding: 6px; margin: -6px;/);
    // The word keeps its width when there are tags (they wrap first); tags are 3 px apart (TagRow).
    expect(plain).toMatch(/\.cab \.lbl \{[^}]*flex: 0 1 auto;/);
    expect(plain).toMatch(/\.cab \.r3 \{ flex-wrap: wrap; gap: 2px 3px; \}/);
  });
});
