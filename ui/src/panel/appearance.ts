// The panel's appearance settings beyond the skin (SY-27..29), and how they reach the skins: as
// attributes and CSS variables on the shell, the contract in panel.css ("Skin contract") that
// every skin follows. Stored by the backend with the other settings; the defaults change nothing.
import type { PanelFont, Settings, TileSize } from '../api';

/** The settings that shape the panel's look. */
export type Look = Pick<Settings, 'skin' | 'tile_size' | 'text_size' | 'font'>;

export const DEFAULT_LOOK: Look = { skin: 'dj_deck', tile_size: 'medium', text_size: 100, font: 'skin' };

/** Tile sizes: medium is each skin's own grid; small and large scale it (session-tiles'
 *  GridMetrics: tile width, minimum height, gap and padding). Text keeps its size. */
export const TILE_SIZES: { id: TileSize; short: string; name: string; scale: number }[] = [
  { id: 'small', short: 'S', name: 'Small', scale: 0.8 },
  { id: 'medium', short: 'M', name: 'Medium', scale: 1 },
  { id: 'large', short: 'L', name: 'Large', scale: 1.25 },
];

export const tileScale = (t: TileSize | undefined): number => TILE_SIZES.find((s) => s.id === t)?.scale ?? 1;

/** Text sizes in percent of each skin's own (SY-28), tiles and control strip; the backend accepts
 *  100 to 150 (TEXT_SIZE in the core). */
export const TEXT_SIZES = [100, 115, 130, 150] as const;
const TEXT_MIN = 100, TEXT_MAX = 150;

const textSizeOf = (v: unknown): number =>
  typeof v === 'number' && Number.isFinite(v) && v >= TEXT_MIN && v <= TEXT_MAX ? v : DEFAULT_LOOK.text_size;

/** Fonts (SY-29). `family` is a CSS family list put in front of the skin's own fonts, so one that
 *  is missing on this machine falls back to the skin's. Geist and Geist Mono are bundled (panel
 *  main.tsx loads them, only when used); the others are the platform's own families: San Francisco,
 *  New York and SF Mono on macOS, the desktop's UI, serif and monospace fonts on Linux. */
export const FONTS: { id: PanelFont; name: string; family: string | null }[] = [
  { id: 'skin', name: 'Skin default', family: null },
  { id: 'geist', name: 'Geist', family: "'Geist Variable'" },
  { id: 'geist_mono', name: 'Geist Mono', family: "'Geist Mono Variable'" },
  { id: 'system', name: 'System', family: 'system-ui' },
  { id: 'serif', name: 'Serif', family: 'ui-serif, Georgia, serif' },
  { id: 'mono', name: 'Monospace', family: 'ui-monospace, Menlo, monospace' },
];

const fontOf = (f: unknown): PanelFont => FONTS.find((x) => x.id === f)?.id ?? DEFAULT_LOOK.font;

/** The look as shown: the stored settings, or the defaults until the backend answers. */
export function lookOf(s: Settings | null): Look {
  return {
    skin: s?.skin ?? DEFAULT_LOOK.skin,
    tile_size: TILE_SIZES.some((t) => t.id === s?.tile_size) ? s!.tile_size : DEFAULT_LOOK.tile_size,
    text_size: textSizeOf(s?.text_size),
    font: fontOf(s?.font),
  };
}

/** The shell's attributes and CSS variables for a look (the skin contract in panel.css). */
export function shellProps(look: Look): { 'data-tile-size': TileSize; 'data-font'?: PanelFont; style: Record<string, string> } {
  const family = FONTS.find((f) => f.id === look.font)?.family ?? null;
  const style: Record<string, string> = {
    '--tile-scale': String(tileScale(look.tile_size)),
    '--text-scale': String(textSizeOf(look.text_size) / 100),
  };
  if (family) style['--panel-font'] = family;
  return { 'data-tile-size': look.tile_size, ...(family ? { 'data-font': look.font } : {}), style };
}
