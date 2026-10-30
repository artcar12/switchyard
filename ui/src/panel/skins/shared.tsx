// What every skin shares: the shape of a skin (SkinDef), the tile tooltip, the blink helper and
// source tags. A skin draws the header and the inside of each tile; the tile itself (its classes,
// the open button, pin and archive badges, the "Opening…" tag) is drawn around it by Panel.tsx
// (TileView), so clicks, pins and archive work the same in every skin. Colours are "r g b"
// triplets for the CSS. Looping effects are tracks on the shared effect layer (../effects.ts).
import type { ComponentChildren, JSX } from 'preact';
import type { Skin } from '../../api';
import { blinkTrack, fx } from '../effects';
import { childText, type SourceTag, type Tile, type TileStatus } from '../model';
import { appName } from '../../registry';

/** One skin: its menu entry, its classes, its components and the metrics the contract test checks.
 *  The tile element gets `<tile> s-<status>` plus `pinned`, `held`, `archived`, `stale` and
 *  `opening` when they apply, and the inline style from `style`. A skin names the held status
 *  (SY-42) in its own idiom, with the hold's note when there is one (`holdText`). */
export interface SkinDef {
  id: Skin;
  /** In the skin menu and the dashboard's Appearance settings. */
  name: string;
  /** Under the strip's SKIN control (fits about 8 characters). */
  short: string;
  /** The skin's class on .shell. Every rule in the skin's CSS is scoped by it or by `tile`. */
  shell: string;
  /** The class on each tile. */
  tile: string;
  /** The header: the window's drag strip. `close` is the panel's close button, to place in it. */
  Header: (p: { tiles: Tile[]; close: ComponentChildren }) => JSX.Element;
  /** The inside of one tile. `badges` (pin, archive) go last, so they sit above the text. */
  Tile: (p: { t: Tile; now: number; badges: ComponentChildren }) => JSX.Element;
  /** Source tag colours ("r g b"), indexed by a tag's slot modulo their count: the tiles' Tags and
   *  the tag legend (SY-23) both use them. */
  tags: string[];
  /** Inline CSS variables for one tile (its status colour, usually as --c). */
  style: (t: Tile) => Record<string, string | number>;
  /** The skin's grid at the medium tile size, as its CSS writes it (session-tiles' GridMetrics and
   *  tile frame): column min width, tile min height, grid gap and tile padding (one or two values).
   *  appearance.test.ts checks the CSS against these at every tile size. */
  metrics: { minWidth: number; minHeight: number; gap: number; padding: number[] };
  /** Selectors of the skin's number readouts (clocks, counters), which must use tabular digits. */
  numerals: string[];
}

export const tileColor = (t: Tile, map: Record<TileStatus, string>, pinnedIdle: string) =>
  t.pinned && t.status === 'idle' ? pinnedIdle : map[t.status];

export const upper = (s: string) => s.replace(/_/g, ' ').toUpperCase();

/** A held tile's status words: `word`, then the hold's note after `sep` when it has one. */
export const holdText = (t: Tile, word: string, sep = ': ', note: (n: string) => string = (n) => n) =>
  t.holdNote ? `${word}${sep}${note(t.holdNote)}` : word;
const hhmm = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

/** The tile's tooltip (session-tiles TileButton.help). */
export function tooltip(t: Tile): string {
  const status = t.status === 'waiting' && t.waitingFor ? `waiting (${t.waitingFor})`
    : t.status === 'error' ? `error${t.errorKind ? ` (${t.errorKind.replace(/_/g, ' ')})` : ''}${t.resetsAt ? `, resets ${hhmm(t.resetsAt)}` : ''}`
    : t.status === 'held' && t.holdNote ? `held (${t.holdNote})`
    : t.status;
  // Source tags aren't listed here: Panel.tsx adds a line naming each (model.ts withTagLine). A
  // held session that is still busy says so after its status.
  const pending = t.held && t.status !== 'held' ? `held${t.holdNote ? ` (${t.holdNote})` : ''}` : null;
  const extra = [t.pinned && 'pinned', pending, t.archived && 'archived', t.stale && 'stale'].filter(Boolean);
  const action = t.openVia === 'terminal' ? 'Click to resume in a terminal'
    : t.openVia === 'native' ? `Click to open in ${appName(t.provider) ?? 'its app'}`
    : t.provider ? 'Can’t be opened from here' : 'Can’t be opened: no agent known';
  const kids = childText(t.children);
  const links = [t.parent && `Started from: ${t.parent.title}`, kids && `Sessions it started: ${kids}`].filter(Boolean);
  return `${t.title}\n${t.project ? `${t.project} · ` : ''}${status}${extra.map((x) => ` · ${x}`).join('')}\n${links.map((l) => `${l}\n`).join('')}${action}`;
}

/** Linked sessions (SY-45), as every skin shows them in its tag row: ↳ on a tile grouped under the
 *  session that started it, and on a parent the count of its busy and waiting children. Both take
 *  the row's colour (panel.css). */
export const linked = (t: Tile) => !!t.parent || !!childText(t.children);

export function Links({ t }: { t: Tile }) {
  const kids = childText(t.children);
  return (
    <>
      {t.parent && <span class="lnk" aria-label={`Started from ${t.parent.title}`}>↳</span>}
      {kids && <span class="kids">{kids}</span>}
    </>
  );
}

/** A blinking element's attributes: the shared effect layer's on/off blink (effects.ts), full for
 *  `period` ms then at `low` opacity for as long; nothing when it doesn't blink. */
export const blink = (on: boolean, low: number, period: number): Record<string, string> =>
  on ? fx(blinkTrack(low, period)) : {};

/** Source tags, each a `.tag` span with its palette colour as --tc. */
export function Tags({ tags, palette }: { tags: SourceTag[]; palette: string[] }) {
  return <>{tags.map((g) => <span key={g.text} class="tag" style={{ '--tc': palette[g.slot % palette.length] }}>{g.text}</span>)}</>;
}
