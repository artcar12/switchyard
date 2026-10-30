import { describe, expect, it } from 'vitest';
import type { Settings } from '../api';
import { DEFAULT_SETTINGS } from '../settings/defaults';
import { DEFAULT_LOOK, FONTS, lookOf, shellProps, TEXT_SIZES, TILE_SIZES, tileScale } from './appearance';
import legendCss from './legend.css?raw';
import css from './panel.css?raw';
import panelTsx from './Panel.tsx?raw';
import sharedTsx from './skins/shared.tsx?raw';
import stripTsx from './Strip.tsx?raw';
import { nextChange, trackOf } from './effects';
import type { Tile, TileStatus } from './model';
import { SKIN_BY_ID, SKINS, skinDef, type SkinDef } from './skins';
import { all, hasClass, onTracks, tree } from './skins/tree';

// The skin contract (top of panel.css) is checked for every skin in the registry, against the shared
// CSS and every skin's own file (skins/<id>.css).
const SKIN_CSS: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>('./skins/*.css', { query: '?raw', import: 'default', eager: true }))
    .map(([path, text]) => [path.replace(/^\.\/skins\/|\.css$/g, ''), text]),
);

// ---- a small reader for the panel's CSS: its rules by selector, and calc() evaluated for given variables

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
// In load order: panel.css, then the skins' files (main.tsx).
const CSS = rules([css, ...Object.values(SKIN_CSS)].join('\n'));

function decl(sel: string, prop: string): string {
  const v = CSS.get(sel)?.[prop];
  if (v === undefined) throw new Error(`the panel's CSS has no ${prop} in ${sel}`);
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

/** A selector's compounds, split at its combinators outside parentheses and brackets. */
function compounds(sel: string): string[] {
  const out: string[] = [];
  let depth = 0, cur = '';
  for (const ch of sel.trim()) {
    if (ch === '(' || ch === '[') depth++;
    else if (ch === ')' || ch === ']') depth--;
    if (depth === 0 && /[\s>+~]/.test(ch)) { if (cur) out.push(cur); cur = ''; } else cur += ch;
  }
  if (cur) out.push(cur);
  return out;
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
    expect(lookOf(s({ tile_size: 'small', skin: 'starship' }))).toEqual({ ...DEFAULT_LOOK, skin: 'starship', tile_size: 'small' });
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
    // session-tiles GridMetrics and tile frames, as each skin states them (SkinDef.metrics); DJ Deck's
    // and Starship's are pinned here too, so a slip in their definitions shows.
    expect(skinDef('dj_deck').metrics).toEqual({ minWidth: 112, minHeight: 84, gap: 8, padding: [7] });
    expect(skinDef('starship').metrics).toEqual({ minWidth: 165, minHeight: 62, gap: 7, padding: [7, 9] });
    const skins = SKINS.map((d) => ({
      grid: `.${d.shell} .grid`, tile: `.${d.tile}`, w: d.metrics.minWidth, h: d.metrics.minHeight, gap: d.metrics.gap, pad: d.metrics.padding,
    }));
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

/** A font size (from `font-size`, or the size in a `font` shorthand) in px for the given variables. */
function fontPx(d: Record<string, string>, vars: Record<string, number>): number | null {
  const v = d['font-size'] ?? (d.font ? split(d.font, /\s/).find((p) => /px/.test(p)) : undefined);
  return v === undefined || !/px/.test(v) ? null : px(v, vars);
}

// Today's sizes (DJ Deck and Starship at 100%), which the default must keep.
const TEXT_PX: Record<string, number> = {
  '.pad .name': 11.5, '.pad .why': 8.5, '.pad .proj': 8.5, '.pad .tag': 8, '.pad .clock': 9.5,
  '.st .name': 10.5, '.st .r2': 9, '.st .status': 9, '.st .tag': 8.5,
  '.strip .lab': 8, '.strip .val': 9, '.skin-menu': 12, '.ss .skin-menu': 11, '.opening-tag': 9,
};

describe('text size (SY-28)', () => {
  it('offers 100 to 150 percent, 100 the default and unscaled', () => {
    expect([...TEXT_SIZES]).toEqual([100, 115, 130, 150]);
    expect(DEFAULT_SETTINGS.text_size).toBe(100);
    expect(shellProps(DEFAULT_LOOK).style['--text-scale']).toBe('1');
  });

  it('reaches the skins as --text-scale, and a stored value out of range shows as 100%', () => {
    const s = (text_size: number): Settings => ({ ...DEFAULT_SETTINGS, text_size });
    expect(shellProps(lookOf(s(130))).style['--text-scale']).toBe('1.3');
    expect(shellProps(lookOf(s(150))).style['--text-scale']).toBe('1.5');
    for (const bad of [99, 151, Number.NaN]) expect(lookOf(s(bad)).text_size).toBe(100);
  });

  it('scales every font size outside the header, and only those', () => {
    for (const [sel, d] of CSS) {
      const at1 = fontPx(d, { '--text-scale': 1 });
      if (at1 === null) continue;
      if (sel.includes('.hdr')) {
        expect(d['font-size'] ?? d.font, sel).not.toContain('--text-scale');
        continue;
      }
      for (const n of TEXT_SIZES) {
        expect(fontPx(d, { '--text-scale': n / 100 }), `${sel} at ${n}%`).toBeCloseTo(at1 * (n / 100), 6);
      }
    }
  });

  it('keeps each skin’s own sizes at 100%', () => {
    for (const [sel, size] of Object.entries(TEXT_PX)) {
      expect(fontPx(CSS.get(sel) ?? {}, { '--text-scale': 1 }), sel).toBe(size);
    }
  });

  it('moves what lines up with text along with it, and nothing at 100%', () => {
    expect(px(decl('.st .led', 'margin-top'), { '--text-scale': 1 })).toBe(3);
    // Centred on the first line of the name: (10.5 x 1.25 x scale - 7) / 2, offset as today's 3 px.
    expect(px(decl('.st .led', 'margin-top'), { '--text-scale': 1.5 }) - 3).toBeCloseTo((10.5 * 1.25 * 0.5) / 2, 6);
    expect(px(decl('.strip .c.wide', 'min-width'), { '--text-scale': 1 })).toBe(44);
  });

  it('keeps long titles inside the tile: clamped to three lines at most and broken anywhere', () => {
    expect(decl('.pad .name', '-webkit-line-clamp')).toBe('3');
    expect(decl('.st .name', '-webkit-line-clamp')).toBe('3');
    for (const sel of SKINS.map((d) => `.${d.tile} .name`)) {
      expect(Number(decl(sel, '-webkit-line-clamp')), sel).toBeLessThanOrEqual(3);
      expect(decl(sel, 'display'), sel).toBe('-webkit-box');
      expect(decl(sel, 'overflow')).toBe('hidden');
      expect(decl(sel, 'overflow-wrap')).toBe('anywhere');
    }
    for (const sel of ['.pad .why', '.pad .proj', '.st .sector', '.st .status']) expect(decl(sel, 'text-overflow')).toBe('ellipsis');
  });
});

/** Substitutes var(--x) and var(--x, fallback) in `value` from `vars`, as the browser does for a
 *  custom property (an undefined one without a fallback makes the whole value invalid: null). */
function resolve(value: string, vars: Record<string, string>): string | null {
  let out = '', i = 0;
  while (i < value.length) {
    const at = value.indexOf('var(', i);
    if (at < 0) { out += value.slice(i); break; }
    out += value.slice(i, at);
    let depth = 0, end = at + 4;
    for (; end < value.length; end++) {
      if (value[end] === '(') depth += 1;
      else if (value[end] === ')') { if (depth === 0) break; depth -= 1; }
    }
    const inner = value.slice(at + 4, end);
    const comma = split(inner, /,/);
    const name = comma[0];
    const fallback = inner.includes(',') ? inner.slice(inner.indexOf(',') + 1).trim() : null;
    const v = name in vars ? resolve(vars[name], vars) : fallback === null ? null : resolve(fallback, vars);
    if (v === null) return null;
    out += v;
    i = end + 1;
  }
  return out;
}

/** The font stacks a skin's tiles get for a look: --font and --font-mono on the shell. */
function fontStacks(skin: string, font: (typeof FONTS)[number]['id']) {
  const p = shellProps({ ...DEFAULT_LOOK, font });
  const shell = { ...CSS.get('.shell'), ...(p['data-font'] ? CSS.get('.shell[data-font]') : {}) };
  const vars: Record<string, string> = {};
  for (const [k, v] of Object.entries({ ...CSS.get(skin), ...p.style })) if (k.startsWith('--')) vars[k] = v;
  return { font: resolve(shell['--font'], vars), mono: resolve(shell['--font-mono'], vars) };
}

const DJ_FONT = "ui-rounded, 'SF Pro Rounded', system-ui, sans-serif";
const SS_FONT = 'ui-monospace, SFMono-Regular, Menlo, monospace';

describe('font (SY-29)', () => {
  it('offers the skin’s own (the default) and fonts every machine has', () => {
    expect(FONTS.map((f) => f.id)).toEqual(['skin', 'geist', 'geist_mono', 'system', 'serif', 'mono']);
    expect(FONTS[0]).toEqual({ id: 'skin', name: 'Skin default', family: null });
    expect(DEFAULT_SETTINGS.font).toBe('skin');
    expect(DEFAULT_LOOK.font).toBe('skin');
    // Bundled (the dashboard's @fontsource packages) or ending in a generic family.
    for (const f of FONTS.slice(1)) expect(f.family, f.id).toMatch(/^'Geist (Mono )?Variable'$|(system-ui|serif|monospace)$/);
  });

  it('reaches the skins as data-font and --panel-font, and not at all for the skin’s own', () => {
    const skin = shellProps(DEFAULT_LOOK);
    expect(skin['data-font']).toBeUndefined();
    expect(skin.style['--panel-font']).toBeUndefined();
    const geist = shellProps({ ...DEFAULT_LOOK, font: 'geist' });
    expect(geist['data-font']).toBe('geist');
    expect(geist.style['--panel-font']).toBe("'Geist Variable'");
    expect(lookOf({ ...DEFAULT_SETTINGS, font: 'comic_sans' as Settings['font'] }).font).toBe('skin');
  });

  it('keeps each skin’s fonts by default', () => {
    expect(fontStacks('.dj', 'skin')).toEqual({ font: DJ_FONT, mono: 'ui-monospace, monospace' });
    expect(fontStacks('.ss', 'skin')).toEqual({ font: SS_FONT, mono: SS_FONT });
  });

  it('puts the chosen font in front of the skin’s, so a missing one falls back to it', () => {
    for (const f of FONTS.slice(1)) {
      expect(fontStacks('.dj', f.id)).toEqual({ font: `${f.family}, ${DJ_FONT}`, mono: `${f.family}, ui-monospace, monospace` });
      expect(fontStacks('.ss', f.id)).toEqual({ font: `${f.family}, ${SS_FONT}`, mono: `${f.family}, ${SS_FONT}` });
    }
  });

  it('works the same in every skin: the skin’s own fonts by default, the chosen one in front of them', () => {
    for (const d of SKINS) {
      const k = `.${d.shell}`;
      const own = CSS.get(k)?.['--skin-font'];
      expect(own, `${k} --skin-font`).toBeTruthy();
      const mono = CSS.get(k)?.['--skin-font-mono'] ?? own;
      expect(fontStacks(k, 'skin'), k).toEqual({ font: own, mono });
      for (const f of FONTS.slice(1)) expect(fontStacks(k, f.id), `${k} ${f.id}`).toEqual({ font: `${f.family}, ${own}`, mono: `${f.family}, ${mono}` });
    }
  });

  it('leaves font families to the contract: only --skin-font names one', () => {
    for (const [sel, d] of CSS) {
      if (d['font-family'] !== undefined && sel !== '.shell') expect(d['font-family'], sel).toMatch(/^var\(--font(-mono)?\)$/);
      if (d.font !== undefined && d.font !== 'inherit') expect(d.font, sel).toMatch(/var\(--font(-mono)?\)$/);
    }
    expect(decl('.shell', 'font-family')).toBe('var(--font)');
  });
});

describe('what doesn’t fit in a tile', () => {
  it('Starship’s chase lights wrap out of sight instead of running under the tags', () => {
    const eng = (p: string) => decl('.st .eng', p);
    expect(eng('min-width')).toBe('0');
    expect(eng('flex-wrap')).toBe('wrap');
    expect(eng('overflow')).toBe('hidden');
    expect(decl('.st .eng .chase', 'flex')).toBe('none');
    const [rowGap, columnGap] = split(eng('gap'), /\s/);
    expect(columnGap).toBe('6px');
    expect(eng('line-height')).toBe('1.2');
    expect(decl('.st .status', 'font-size')).toBe('calc(9px * var(--text-scale))');
    for (const n of TEXT_SIZES) {
      const vars = { '--text-scale': n / 100 };
      const cap = px(eng('max-height'), vars);
      // Exactly one line of the status (9 px at line-height 1.2), so the row doesn't grow when the
      // lights wrap; the wrapped line of lights starts below it.
      expect(cap, `${n}%`).toBeCloseTo(9 * 1.2 * (n / 100), 6);
      expect(px(rowGap, vars), `${n}%`).toBeGreaterThan(cap);
    }
  });

  it('number readouts keep fixed-width digits in any font', () => {
    expect(skinDef('dj_deck').numerals).toEqual(['.dj .hdr .ctr', '.pad .clock']);
    expect(skinDef('starship').numerals).toEqual(['.ss .hdr .hrow', '.st .tplus']);
    for (const sel of [...SKINS.flatMap((d) => d.numerals), '.strip .val']) {
      expect(decl(sel, 'font-variant-numeric'), sel).toBe('tabular-nums');
    }
  });
});

describe('a header too wide for the window', () => {
  it('keeps the close button and the counters, the secondary label giving way first, then the title', () => {
    expect(decl('.close', 'flex')).toBe('none');
    const headers = [
      { keep: ['.cy .hdr .ctr'], first: '.cy .hdr .kana', then: '.cy .hdr .title' },
      { keep: ['.ss .hrow .alert', '.ss .hrow .ok'], first: '.ss .hrow .b', then: '.ss .hrow .a' },
    ];
    const shrink = (sel: string) => Number(split(decl(sel, 'flex'), /\s/)[1]);
    for (const h of headers) {
      for (const sel of h.keep) expect(decl(sel, 'flex'), sel).toBe('none');
      for (const sel of [h.first, h.then]) {
        expect(decl(sel, 'min-width'), sel).toBe('0');
        expect(decl(sel, 'overflow'), sel).toBe('hidden');
      }
      expect(decl(h.then, 'text-overflow')).toBe('ellipsis');
      expect(shrink(h.first), h.first).toBeGreaterThanOrEqual(100 * shrink(h.then));
    }
  });
});

describe('the look menu', () => {
  it('wraps its rows of short choices rather than clip them, and never scrolls sideways', () => {
    expect(decl('.skin-menu .row', 'flex-wrap')).toBe('wrap');
    // Line breaks go by each choice's min-content, as min-width stays auto.
    expect(decl('.skin-menu .row button', 'flex')).toBe('1 1 0');
    expect(decl('.skin-menu .row button', 'font-variant-numeric')).toBe('tabular-nums');
    expect(CSS.get('.skin-menu .row button')?.['min-width']).toBeUndefined();
    expect(decl('.skin-menu', 'overflow-x')).toBe('hidden');
    expect(decl('.skin-menu', 'overflow-y')).toBe('auto');
    // Its width can't depend on where it is placed (a shrink-to-fit width beside `right` would).
    expect(decl('.skin-menu', 'width')).toBe('max-content');
  });
});

/** Every element on an effect track in a skin's header and tiles, a tile in every status (busy twice,
 *  with and without tags) and a pinned idle one: everything the skin can step at once. */
function skinTracks(d: SkinDef) {
  const statuses: TileStatus[] = ['waiting', 'busy', 'idle', 'held', 'error', 'unknown', 'dormant', 'offline'];
  const tile = (status: TileStatus, over: Partial<Tile> = {}): Tile => ({
    id: status, status, title: 'A title', project: 'proj', since: 0, waitingFor: null, errorKind: null, resetsAt: null,
    pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false,
    ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
  });
  const tiles = [...statuses.map((s) => tile(s)), tile('idle', { pinned: true }),
    tile('busy', { tags: [{ text: 'x', slot: 0, kind: 'provider', source: 'x', provider: 'x', seenIn: [] }] })];
  return [d.Header({ tiles, close: null }), ...tiles.map((t) => d.Tile({ t, now: 60_000, badges: null }))].flatMap(onTracks);
}

describe('linked sessions in every skin (SY-45)', () => {
  const tile = (over: Partial<Tile>): Tile => ({
    id: 'a', status: 'idle', title: 'A title', project: 'proj', since: 0, waitingFor: null, errorKind: null, resetsAt: null,
    pinned: false, held: false, holdNote: null, holdable: true, archived: false, archivable: false, stale: false,
    ref: 'claude_code:a', provider: 'claude_code', openVia: 'terminal', tags: [], parent: null, children: { busy: 0, waiting: 0 }, ...over,
  });
  const text = (d: SkinDef, t: Tile) => all(tree(d.Tile({ t, now: 60_000, badges: null })));
  for (const d of SKINS) {
    it(`${d.name} marks a child and shows a parent's busy and waiting children, keeping its status`, () => {
      const kidMark = text(d, tile({ parent: { ref: 'claude_code:p', title: 'Parent' } })).filter((n) => hasClass(n, 'lnk'));
      expect(kidMark.map((n) => n.text)).toEqual(['↳']);
      const parent = tile({ status: 'idle', children: { busy: 1, waiting: 2 } });
      expect(text(d, parent).filter((n) => hasClass(n, 'kids')).map((n) => n.text)).toEqual(['1 running · 2 waiting']);
      expect(d.style(parent)).toEqual(d.style(tile({ status: 'idle' })));
      const plain = text(d, tile({}));
      expect(plain.some((n) => hasClass(n, 'lnk') || hasClass(n, 'kids'))).toBe(false);
    });
  }
});

/** The @keyframes blocks in a stylesheet: name and the properties they animate. */
function keyframes(text: string): { name: string; props: string[] }[] {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, '');
  const out: { name: string; props: string[] }[] = [];
  for (const m of plain.matchAll(/@keyframes\s+([\w-]+)\s*\{/g)) {
    let depth = 1, i = m.index! + m[0].length;
    for (; i < plain.length && depth > 0; i++) depth += plain[i] === '{' ? 1 : plain[i] === '}' ? -1 : 0;
    const body = plain.slice(m.index! + m[0].length, i - 1);
    const props = [...body.matchAll(/([\w-]+)\s*:/g)].map((p) => p[1]);
    out.push({ name: m[1], props });
  }
  return out;
}

/** Every class name a JSX file puts in a `class` attribute: the literal text of `class="..."`, and
 *  the string literals and template text of `class={...}`. */
function jsxClasses(src: string): Set<string> {
  const out = new Set<string>();
  const words = (text: string) => { for (const w of text.split(/\s+/)) if (/^-?[_a-zA-Z][\w-]*$/.test(w)) out.add(w); };
  for (const m of src.matchAll(/\bclass=/g)) {
    let i = m.index! + m[0].length;
    if (src[i] === '"') { words(src.slice(i + 1, src.indexOf('"', i + 1))); continue; }
    if (src[i] !== '{') continue;
    let depth = 0;
    const start = i;
    for (; i < src.length; i++) {
      if (src[i] === '{') depth += 1;
      else if (src[i] === '}' && --depth === 0) break;
    }
    const expr = src.slice(start + 1, i);
    for (const q of expr.matchAll(/'([^']*)'|"([^"]*)"/g)) words(q[1] ?? q[2]);
    for (const t of expr.matchAll(/`([^`]*)`/g)) {
      let text = t[1];
      while (/\$\{[^{}]*\}/.test(text)) text = text.replace(/\$\{[^{}]*\}/g, ' ');
      words(text);
    }
  }
  return out;
}

/** Every class name in a stylesheet's selectors, but a skin's own shell class leading a selector
 *  (legend.css styles each skin's legend chips under it). */
function cssClasses(text: string, shells: Set<string>): Set<string> {
  const out = new Set<string>();
  for (const sel of rules(text).keys()) {
    for (const part of split(sel, /,/)) {
      for (const [k, m] of [...part.matchAll(/\.(-?[_a-zA-Z][\w-]*)/g)].entries()) {
        if (k === 0 && part.startsWith(`.${m[1]}`) && shells.has(m[1])) continue;
        out.add(m[1]);
      }
    }
  }
  return out;
}

describe('the skins', () => {
  it('each have their own CSS file, named after the id, and a menu name that fits under SKIN', () => {
    for (const [id, d] of Object.entries(SKIN_BY_ID)) expect(d.id, id).toBe(id);
    expect(new Set(SKINS.map((d) => d.id)).size).toBe(SKINS.length);
    expect(new Set(SKINS.map((d) => d.shell)).size).toBe(SKINS.length);
    expect(new Set(SKINS.map((d) => d.tile)).size).toBe(SKINS.length);
    expect(Object.keys(SKIN_CSS).sort()).toEqual(SKINS.map((d) => d.id).sort());
    for (const d of SKINS) expect(d.short.length, d.id).toBeLessThanOrEqual(9);
  });

  it('use shell and tile classes that no shared markup or stylesheet uses', () => {
    const shells = new Set(SKINS.map((d) => d.shell));
    const shared = new Set([
      ...cssClasses(css, shells), ...cssClasses(legendCss, shells),
      ...jsxClasses(stripTsx), ...jsxClasses(panelTsx), ...jsxClasses(sharedTsx),
    ]);
    expect(legendCss, 'legend.css read as text').toContain('.tag-legend');
    // The readers find what they should: the menu's group heading, the tile's open button, a tag.
    for (const c of ['mh', 'hit', 'tag', 'skin-menu', 'strip', 'shell']) expect(shared, c).toContain(c);
    for (const d of SKINS) {
      for (const c of [d.shell, d.tile]) expect(shared.has(c), `${d.id}: .${c} is a shared class`).toBe(false);
    }
  });

  it('keep their rules to their own classes, so no skin touches another or the shared rules', () => {
    for (const d of SKINS) {
      const own = new RegExp(`\\.(${d.shell}|${d.tile})(?![\\w-])`);
      for (const sel of rules(SKIN_CSS[d.id]).keys()) {
        if (/^(from|to|[\d.%,\s]+)$/.test(sel)) continue; // a keyframe step
        for (const part of split(sel, /,/)) expect(part, `${d.id}.css`).toMatch(own);
      }
    }
  });

  it('name their shell class only on the .shell element itself, never below it', () => {
    // The shell class sits on .shell (Panel), so `.shell .dj x` matches nothing: it's `.shell.dj x`.
    for (const d of SKINS) {
      for (const sel of rules(SKIN_CSS[d.id]).keys()) {
        for (const part of split(sel, /,/)) {
          const cs = compounds(part);
          const at = cs.findIndex((c) => /\.shell(?![\w-])/.test(c));
          const below = at < 0 ? [] : cs.slice(at + 1);
          expect(below.filter((c) => new RegExp(`\\.${d.shell}(?![\\w-])`).test(c)), `${d.id}.css: ${part}`).toEqual([]);
        }
      }
    }
  });

  it('set their accent and muted colours and draw their own background', () => {
    for (const d of SKINS) {
      const k = CSS.get(`.${d.shell}`) ?? {};
      expect(k['--hi'], d.id).toBeTruthy();
      expect(k['--muted'], d.id).toBeTruthy();
      expect(k.background ?? k['background-color'], d.id).toBeTruthy();
    }
  });

  it('run no CSS animation: every loop is a track on the shared effect layer, stepping opacity or transform', () => {
    for (const [file, text] of [['panel.css', css], ['legend.css', legendCss], ...Object.entries(SKIN_CSS)]) {
      const plain = text.replace(/\/\*[\s\S]*?\*\//g, '');
      expect(keyframes(text), file).toEqual([]);
      // The only animation rule left is the still mode's `none`.
      expect(plain.match(/animation[\w-]*\s*:[^;}]*/g) ?? [], file)
        .toEqual(file === 'panel.css' ? ['animation: none !important'] : []);
    }
    for (const d of SKINS) {
      for (const n of skinTracks(d)) {
        const t = trackOf(n.fx!);
        expect(t, `${d.id}: ${n.fx}`).toBeDefined();
        for (const v of t!.values) {
          if (t!.prop === 'opacity') expect(Number(v), `${d.id}: ${n.fx}`).toSatisfy((x: number) => x >= 0 && x <= 1);
          else expect(v, `${d.id}: ${n.fx}`).toMatch(/^(rotate|scaleY)\(-?[\d.]+(deg)?\)$/);
        }
      }
    }
    expect(decl('.still *, .still *::before, .still *::after', 'transition')).toBe('none !important');
  });

  it('give no stepped element a transition on the property it steps (it would animate every step)', () => {
    // A rule reaches a node when its selector's last compound names only the node's tag and classes
    // (attributes and pseudo-classes aside); one naming neither (`*`, `[x]`, `:where(...)`) reaches
    // every node. Broad on purpose: a rule from another skin counts too.
    const reaches = (compound: string, n: { tag: string; cls: string }) => {
      const bare = compound.replace(/\[[^\]]*\]|::?[\w-]+(\((?:[^()]|\([^()]*\))*\))?/g, '');
      const tag = bare.match(/^[a-z][\w-]*/)?.[0];
      const classes = [...bare.matchAll(/\.([\w-]+)/g)].map((m) => m[1]);
      return (!tag || tag === n.tag) && classes.every((c) => n.cls.split(' ').includes(c));
    };
    // The properties a rule transitions: transition-property, else each shorthand item's property
    // (none named, or only a duration set, is `all`).
    const timing = /^(-?[\d.]+m?s|ease(-in|-out|-in-out)?|linear(\(.*\))?|step-(start|end)|steps\(.*\)|cubic-bezier\(.*\)|allow-discrete|normal)$/;
    const transitioned = (decls: Record<string, string>): string[] => {
      if (decls['transition-property']) return split(decls['transition-property'], /,/).map((p) => p.trim());
      if (decls.transition) {
        return split(decls.transition, /,/).map((item) => split(item.trim(), /\s+/).find((w) => !timing.test(w)) ?? 'all');
      }
      return decls['transition-duration'] ? ['all'] : [];
    };
    // The matcher itself.
    expect(reaches(compounds('.cyt .neon[data-fx]').pop()!, { tag: 'div', cls: 'l neon' })).toBe(true);
    expect(reaches(compounds('.chase i').pop()!, { tag: 'i', cls: '' })).toBe(true);
    expect(reaches(compounds('.cyt:hover > .tube').pop()!, { tag: 'div', cls: 'l neon' })).toBe(false);
    expect(reaches(compounds('.st > *').pop()!, { tag: 'i', cls: '' })).toBe(true);
    expect(reaches(compounds('.a :where(.b .c)').pop()!, { tag: 'i', cls: '' })).toBe(true);
    expect(transitioned({ transition: 'transform .12s ease-out, opacity .15s' })).toEqual(['transform', 'opacity']);
    expect(transitioned({ transition: '.15s ease-out' })).toEqual(['all']);
    expect(transitioned({ 'transition-duration': '.2s' })).toEqual(['all']);
    expect(transitioned({ transition: 'none !important' })).toEqual(['none']);
    for (const d of SKINS) {
      for (const n of skinTracks(d)) {
        const prop = trackOf(n.fx!)!.prop;
        for (const [sel, decls] of CSS) {
          const props = transitioned(decls).filter((p) => p === prop || p === 'all');
          if (props.length === 0) continue;
          for (const part of split(sel, /,/)) {
            expect(reaches(compounds(part).pop()!, n), `${d.id}: ${part.trim()} transitions ${props} on a ${prop} track`).toBe(false);
          }
        }
      }
    }
  });

  it('change the page at most 12.5 times a second, every effect on screen at once', () => {
    for (const d of SKINS) {
      const els = skinTracks(d).map((n) => ({ t: trackOf(n.fx!)!, k: n.k }));
      // Every moment in a minute at which some effect changes value.
      const at = new Set<number>();
      for (const { t, k } of els) {
        for (let now = nextChange(t, 0, k); now < 60_000; now = nextChange(t, now, k)) at.add(now);
      }
      expect(at.size / 60, d.id).toBeLessThanOrEqual(12.5);
      if (d.id !== 'classic') expect(at.size, `${d.id} has effects`).toBeGreaterThan(0);
    }
  });

  it('fall back to the first skin for an id this build doesn’t know', () => {
    expect(skinDef('starship').id).toBe('starship');
    expect(skinDef('no_such_skin' as Settings['skin'])).toBe(SKINS[0]);
  });
});
