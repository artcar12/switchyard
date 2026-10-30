import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { trackOf } from '../effects';
import { CY_CHASE, CY_NEON, cyberLabel, cyberpunk } from './cyberpunk';
import { all, onTracks, tree } from './tree';
import css from './cyberpunk.css?raw';

const MIN = 60_000;
const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'Proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
});
const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');

/** The declarations of the rules whose selector list includes exactly `sel`. */
function decls(sel: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!m[1].split(',').map((s) => s.trim()).includes(sel)) continue;
    for (const d of m[2].split(';')) {
      const i = d.indexOf(':');
      if (i > 0) out[d.slice(0, i).trim()] = d.slice(i + 1).trim().replace(/\s+/g, ' ');
    }
  }
  return out;
}

function renderTile(over: Partial<Tile>) {
  const t = tile(over);
  const nodes = all(tree(cyberpunk.Tile({ t, now: t.since === null ? 0 : t.since + 65 * MIN, badges: null })));
  const find = (cls: string) => nodes.filter((n) => n.cls.split(' ').includes(cls));
  return { one: (cls: string) => find(cls)[0] ?? null, find };
}

describe('Cyberpunk', () => {
  it('gives every status, and pinned idle, its own colour', () => {
    const keys = STATUSES.map((s) => cyberpunk.style(tile({ status: s }))['--c']);
    keys.push(cyberpunk.style(tile({ status: 'idle', pinned: true }))['--c']);
    for (const k of keys) expect(String(k)).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
    expect(new Set(keys).size).toBe(STATUSES.length + 1);
  });

  it('names every status with its kanji tag and status line', () => {
    const label = (over: Partial<Tile>) => cyberLabel(tile(over));
    expect(label({ status: 'waiting' })).toEqual({ kanji: '警告', line: '!! INPUT REQUIRED !!' });
    expect(label({ status: 'waiting', waitingFor: 'tool_use' }).line).toBe('!! TOOL USE !!');
    expect(label({ status: 'busy' })).toEqual({ kanji: '稼働', line: '▶ JACKED IN' });
    expect(label({ status: 'idle' })).toEqual({ kanji: '待機', line: '// IDLE' });
    expect(label({ status: 'held' })).toEqual({ kanji: '保留', line: '// ON HOLD' });
    expect(label({ status: 'held', holdNote: 'CI run' }).line).toBe('// ON HOLD · CI RUN');
    expect(label({ status: 'error' })).toEqual({ kanji: '故障', line: '!! SYSTEM FAULT !!' });
    expect(label({ status: 'error', errorKind: 'rate_limit' }).line).toBe('!! SYSTEM FAULT · RATE LIMIT !!');
    expect(label({ status: 'unknown' })).toEqual({ kanji: '不明', line: '// UNKNOWN' });
    expect(label({ status: 'dormant' })).toEqual({ kanji: '休眠', line: '// SLEEP MODE' });
    expect(label({ status: 'offline' })).toEqual({ kanji: '切断', line: '// FLATLINED' });
    expect(new Set(STATUSES.map((s) => label({ status: s }).kanji)).size).toBe(STATUSES.length);
  });

  it('draws the tile: kanji, title, lower-case project, clock, tags, and the chase only when busy', () => {
    const el = renderTile({ status: 'busy', since: 0, tags: [{ text: 'P', slot: 1, kind: 'instance', source: 'data-a', instances: [] }] as unknown as Tile['tags'] });
    expect(el.one('kj')?.text).toBe('稼働');
    expect(el.one('name')?.text).toBe('A title');
    expect(el.one('proj')?.text).toBe('proj');
    expect(el.one('clock')?.text).toBe('01:05');
    expect(el.one('tag')?.style['--tc']).toBe(cyberpunk.tags[1]);
    expect(el.one('chase')?.children).toHaveLength(8);
    expect(el.one('status')?.text).toBe('▶ JACKED IN');
    const idle = renderTile({ status: 'idle' });
    expect(idle.one('chase')).toBeNull();
    expect(idle.one('clock')).toBeNull();
    expect(idle.one('status')?.text).toBe('// IDLE');
  });

  it('buzzes only waiting tiles, chases only busy ones, steps only opacity, and dims the asleep ones', () => {
    const fx = (over: Partial<Tile>) => onTracks(cyberpunk.Tile({ t: tile(over), now: 0, badges: null }))
      .map((n) => `${n.cls}:${n.fx}:${n.k}`);
    expect(fx({ status: 'waiting' })).toEqual([`l neon:${CY_NEON}:0`, `status:${CY_NEON}:0`]);
    expect(fx({ status: 'busy' })).toEqual(Array.from({ length: 8 }, (_, k) => `:${CY_CHASE}:${k}`));
    for (const s of STATUSES.filter((x) => x !== 'waiting' && x !== 'busy')) expect(fx({ status: s }), s).toEqual([]);
    // Flicker.neon's 18 values, each held for two chase steps, so the two change together.
    const neon = trackOf(CY_NEON)!, chase = trackOf(CY_CHASE)!;
    expect(neon.values.map(Number)).toEqual([1, 1, 1, 1, .15, 1, .35, 1, 1, 1, 1, 1, 1, .1, .8, 1, 1, 1]);
    expect([neon.prop, neon.step, chase.prop, chase.step]).toEqual(['opacity', 160, 'opacity', 80]);
    expect(chase.values.map(Number)).toEqual([1, .55, .3, .12, .12, .12, .12, .12]);
    expect(plain).not.toMatch(/animation|@keyframes/);
    expect(decls('.cyt.s-dormant > .tube').opacity).toBe('.5');
    expect(decls('.cyt.s-offline > .tube').opacity).toBe('.5');
    expect(decls('.cyt.s-dormant .name').color).toBe('#8c7aa8');
  });

  it('keeps its rain free of characters the CSS readers split on', () => {
    const bg = decls('.cy').background;
    expect(bg).toMatch(/^url\("data:image\/svg\+xml,%3Csvg/);
    expect(bg.slice('url("'.length, bg.indexOf('")'))).not.toMatch(/[;{}#<>"]/);
  });
});
