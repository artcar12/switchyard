import { describe, expect, it } from 'vitest';
import type { Settings } from '../api';
import { DEFAULT_SETTINGS } from '../settings/defaults';
import { DEFAULT_LOOK, lookOf, shellProps, TILE_SIZES, tileScale } from './appearance';
import css from './panel.css?raw';

// ---- a small reader for panel.css: its rules by selector, and calc() evaluated for given variables

function rules(text: string): Map<string, Record<string, string>> {
  const out = new Map<string, Record<string, string>>();
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const sel = m[1].trim().replace(/\s+/g, ' ');
    const decls: Record<string, string> = { ...out.get(sel) };
    for (const d of m[2].split(';')) {
      const i = d.indexOf(':');
      if (i > 0) decls[d.slice(0, i).trim()] = d.slice(i + 1).trim().replace(/\s+/g, ' ');
    }
    out.set(sel, decls);
  }
  return out;
}
const CSS = rules(css);

function decl(sel: string, prop: string): string {
  const v = CSS.get(sel)?.[prop];
  if (v === undefined) throw new Error(`panel.css has no ${prop} in ${sel}`);
  return v;
}

/** A length in px: a plain `Npx` or a calc() of px, numbers and the given variables. */
function px(value: string, vars: Record<string, number>): number {
  const expr = value
    .replace(/var\((--[\w-]+)\)/g, (_, v: string) => {
      if (!(v in vars)) throw new Error(`no value for ${v} in ${value}`);
      return String(vars[v]);
    })
    .replace(/calc\(/g, '(')
    .replace(/(\d*\.?\d+)px/g, '$1');
  if (!/^[\d.\s+\-*/()]+$/.test(expr)) throw new Error(`can't evaluate ${value}`);
  return Number(new Function(`return ${expr}`)());
}

/** Splits a value at `sep` outside parentheses. */
function split(value: string, sep: RegExp): string[] {
  const out: string[] = [];
  let depth = 0, cur = '';
  for (const ch of value) {
    if (ch === '(') depth += 1;
    if (ch === ')') depth -= 1;
    if (depth === 0 && sep.test(ch)) { if (cur.trim()) out.push(cur.trim()); cur = ''; } else cur += ch;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

/** The first argument of `minmax(...)` in a grid template: the column min width. */
function columnMin(template: string): string {
  const at = template.indexOf('minmax(') + 'minmax('.length;
  let depth = 0, end = at;
  for (; end < template.length; end++) {
    if (template[end] === '(') depth += 1;
    else if (template[end] === ')') { if (depth === 0) break; depth -= 1; }
  }
  return split(template.slice(at, end), /,/)[0];
}

const SCALE = { small: 0.8, medium: 1, large: 1.25 } as const;

describe('tile size (SY-27)', () => {
  it('is small, medium or large, medium unscaled and the default', () => {
    expect(TILE_SIZES.map((t) => [t.id, t.short, t.scale])).toEqual([['small', 'S', 0.8], ['medium', 'M', 1], ['large', 'L', 1.25]]);
    expect(DEFAULT_SETTINGS.tile_size).toBe('medium');
    expect(DEFAULT_LOOK.tile_size).toBe('medium');
    expect(tileScale('medium')).toBe(1);
  });

  it('shows the stored size, and medium until the settings load or for a value it does not know', () => {
    const s = (over: Partial<Settings>): Settings => ({ ...DEFAULT_SETTINGS, ...over });
    expect(lookOf(null)).toEqual(DEFAULT_LOOK);
    expect(lookOf(s({ tile_size: 'small', skin: 'starship' }))).toEqual({ skin: 'starship', tile_size: 'small' });
    expect(lookOf(s({ tile_size: 'huge' as Settings['tile_size'] })).tile_size).toBe('medium');
  });

  it('reaches the skins as data-tile-size and --tile-scale on the shell', () => {
    for (const t of TILE_SIZES) {
      const p = shellProps({ ...DEFAULT_LOOK, tile_size: t.id });
      expect(p['data-tile-size']).toBe(t.id);
      expect(p.style['--tile-scale']).toBe(String(t.scale));
    }
  });

  it('scales each skin’s own grid metrics, medium being today’s', () => {
    // session-tiles GridMetrics and tile frames: DJ Deck 112 wide, 84 high, gap 8, padding 7;
    // Starship 165 wide, 62 high, gap 7, padding 7 x 9.
    const skins = [
      { grid: '.dj .grid', tile: '.pad', w: 112, h: 84, gap: 8, pad: [7] },
      { grid: '.ss .grid', tile: '.st', w: 165, h: 62, gap: 7, pad: [7, 9] },
    ];
    for (const k of skins) {
      for (const [size, scale] of Object.entries(SCALE)) {
        const vars = { '--tile-scale': scale };
        const at = (v: string) => px(v, vars);
        expect(at(columnMin(decl(k.grid, 'grid-template-columns'))), `${k.grid} ${size}`).toBeCloseTo(k.w * scale, 6);
        expect(at(decl(k.grid, 'gap'))).toBeCloseTo(k.gap * scale, 6);
        expect(at(decl(k.tile, 'min-height'))).toBeCloseTo(k.h * scale, 6);
        const pad = split(decl(k.tile, 'padding'), /\s/).map(at);
        expect(pad).toEqual(k.pad.map((p) => expect.closeTo(p * scale, 6)));
      }
    }
  });

  it('never scales text with the tile size', () => {
    for (const [sel, d] of CSS) {
      for (const prop of ['font-size', 'font']) {
        expect(d[prop] ?? '', `${sel} ${prop}`).not.toContain('--tile-scale');
      }
    }
  });
});
