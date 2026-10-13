import { Fragment, type VNode } from 'preact';
import { describe, expect, it } from 'vitest';
import type { Tile, TileStatus } from '../model';
import { cyberLabel, cyberpunk } from './cyberpunk';
import css from './cyberpunk.css?raw';

const MIN = 60_000;
const STATUSES: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
const tile = (over: Partial<Tile>): Tile => ({
  id: 'a', status: 'idle', title: 'A title', project: 'Proj', since: null, waitingFor: null, errorKind: null, resetsAt: null,
  pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false, provider: 'claude_code', kind: 'cli', tags: [], ...over,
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

interface Node { cls: string; style: Record<string, string>; text: string; children: Node[] }

/** The tile's element tree, function components (Tags) expanded: no DOM needed. */
function tree(v: unknown): Node[] {
  if (v === null || v === undefined || typeof v === 'boolean') return [];
  if (typeof v === 'string' || typeof v === 'number') return [{ cls: '', style: {}, text: String(v), children: [] }];
  if (Array.isArray(v)) return v.flatMap(tree);
  const n = v as VNode<Record<string, unknown>>;
  if (typeof n.type === 'function' && n.type !== Fragment) return tree((n.type as (p: unknown) => unknown)(n.props));
  const children = tree(n.props.children);
  if (n.type === Fragment) return children;
  const text = children.map((c) => c.text).join('');
  return [{ cls: String(n.props.class ?? ''), style: (n.props.style ?? {}) as Record<string, string>, text, children }];
}
const all = (ns: Node[]): Node[] => ns.flatMap((n) => [n, ...all(n.children)]);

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

  it('buzzes only waiting tiles, plays only opacity loops, and dims the asleep ones', () => {
    expect(decls('.cyt.s-waiting .neon').animation).toBe('cy-neon 2.6s linear infinite');
    expect(decls('.cyt.s-waiting .r3 .status').animation).toBe('cy-neon 2.6s linear infinite');
    const animated = [...plain.matchAll(/([^{}]+)\{[^{}]*animation(-name)?\s*:/g)].map((m) => m[1].trim());
    expect(animated).toEqual(['.cyt.s-waiting .neon, .cyt.s-waiting .r3 .status', '.cyt .chase i']);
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
