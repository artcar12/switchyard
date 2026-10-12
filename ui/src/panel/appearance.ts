// The panel's appearance settings beyond the skin (SY-27..29), and how they reach the skins: as
// attributes and CSS variables on the shell, the contract in panel.css ("Skin contract") that
// every skin follows. Stored by the backend with the other settings; the defaults change nothing.
import type { Settings, TileSize } from '../api';

/** The settings that shape the panel's look. */
export type Look = Pick<Settings, 'skin' | 'tile_size'>;

export const DEFAULT_LOOK: Look = { skin: 'dj_deck', tile_size: 'medium' };

/** Tile sizes: medium is each skin's own grid; small and large scale it (session-tiles'
 *  GridMetrics: tile width, minimum height, gap and padding). Text keeps its size. */
export const TILE_SIZES: { id: TileSize; short: string; name: string; scale: number }[] = [
  { id: 'small', short: 'S', name: 'Small', scale: 0.8 },
  { id: 'medium', short: 'M', name: 'Medium', scale: 1 },
  { id: 'large', short: 'L', name: 'Large', scale: 1.25 },
];

export const tileScale = (t: TileSize | undefined): number => TILE_SIZES.find((s) => s.id === t)?.scale ?? 1;

/** The look as shown: the stored settings, or the defaults until the backend answers. */
export function lookOf(s: Settings | null): Look {
  return {
    skin: s?.skin ?? DEFAULT_LOOK.skin,
    tile_size: TILE_SIZES.some((t) => t.id === s?.tile_size) ? s!.tile_size : DEFAULT_LOOK.tile_size,
  };
}

/** The shell's attributes and CSS variables for a look (the skin contract in panel.css). */
export function shellProps(look: Look): { 'data-tile-size': TileSize; style: Record<string, string> } {
  return {
    'data-tile-size': look.tile_size,
    style: { '--tile-scale': String(tileScale(look.tile_size)) },
  };
}
