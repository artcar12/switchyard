// Medieval Hall, ported from session-tiles (Skins/MedievalSkin.swift): heraldic banners hung from
// iron rods on a stone wall. A summoning (waiting) banner is lit by a flickering torch, busy ones
// are at work, idle ones hang dim. Serif type, gold trim. Its CSS is medieval_hall.css; the wall is
// medieval_hall_wall.svg.
import type { ComponentChildren, JSX } from 'preact';
import { defineTrack, fx } from '../effects';
import { summary, type Tile, type TileStatus } from '../model';
import { shortDuration } from './classic';
import { holdText, Links, Tags, tileColor, type SkinDef } from './shared';

// Heraldic tinctures: gules for a summons, azure at work, ochre at rest, purpure for a pinned rest.
// Error is Switchyard's (session-tiles had no error status): murrey, heraldry's mulberry, the
// skin's take on the magenta the other skins use, apart from the gules summons and the purpure pin.
// Held (SY-42) is Switchyard's too: vert, a banner kept furled until its lord returns.
const MH: Record<TileStatus, string> = {
  waiting: '163 32 30', idle: '138 106 34', held: '30 110 64', busy: '36 80 143', error: '142 31 92',
  unknown: '79 79 85', dormant: '62 74 58', offline: '58 54 51',
};
const MH_PINNED_IDLE = '91 42 134';
/** Source tags: gold, silver, verdigris, rose, copper. */
const MH_TAGS = ['232 196 90', '216 221 228', '127 209 180', '242 160 180', '224 145 95'];

/** Flicker.torch on a summoning banner's glow and charge: its 10 keyframes (1.4 s, linear), each held
 *  for 140 ms. */
export const MH_TORCH = defineTrack('mh-torch', {
  prop: 'opacity', step: 140, values: ['1', '0.72', '0.95', '0.6', '0.88', '0.78', '1', '0.66', '0.9', '0.82'],
});

/** Idle (unpinned), dormant and offline banners hang dim: the cloth at 55%, the trim at 45%. */
export const mhDim = (t: Tile) => (t.status === 'idle' && !t.pinned) || t.status === 'dormant' || t.status === 'offline';

const spaced = (s: string) => s.replace(/_/g, ' ');

/** The status line (small caps), and its class for the colour. */
export function mhLabel(t: Tile): { text: string; cls: string } {
  switch (t.status) {
    case 'waiting': return { text: `Summons: ${t.waitingFor ? spaced(t.waitingFor) : 'thy presence'}`, cls: 'summons' };
    case 'busy': return { text: 'At work', cls: 'work' };
    case 'idle': return { text: 'At rest', cls: 'rest' };
    case 'held': return { text: holdText(t, 'Abiding'), cls: 'abide' };
    case 'error': return { text: t.errorKind ? `Stricken: ${spaced(t.errorKind)}` : 'Stricken', cls: 'stricken' };
    // session-tiles showed the raw status string here; Switchyard has none.
    case 'unknown': return { text: 'Fate unknown', cls: 'unknown' };
    case 'dormant': return { text: 'Slumbering', cls: 'slumber' };
    case 'offline': return { text: 'Departed', cls: 'gone' };
  }
}

// The banner's charge, in place of session-tiles' SF Symbols (flame.fill, hammer.fill, moon.fill,
// questionmark, zzz, shield.slash) which a webview doesn't have; a bolt for Switchyard's error and
// an hourglass for its held.
const stroke = { fill: 'none', stroke: 'currentColor', 'stroke-width': 1.5, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' } as const;
const CHARGE: Record<TileStatus, JSX.Element> = {
  waiting: <path d="M8.6 1c.3 2.6 3.9 4.6 3.9 8.6 0 3.1-2 5.4-4.5 5.4S3.5 12.7 3.5 9.9c0-2.1 1-3.5 2-4.4.1 1.4.7 2.5 1.6 3-.2-2.4.3-5.3 1.5-7.5z" />,
  busy: <path d="M1.3 13.3l7-7 1.4 1.4-7 7a1 1 0 0 1-1.4-1.4zM6.6 4.4l2.8-2.8 5 5-2.8 2.8z" />,
  idle: <path d="M6.2 1.3a6.8 6.8 0 1 0 8.5 8.5 5.6 5.6 0 0 1-8.5-8.5z" />,
  held: <path d="M3 1h10v1.5H11.6c0 2.6-2.2 3.9-2.2 5.5s2.2 2.9 2.2 5.5H13V15H3v-1.5h1.4c0-2.6 2.2-3.9 2.2-5.5S4.4 5.1 4.4 2.5H3z" />,
  error: <path d="M9.6.8 3 9.2h4.4l-1 6 6.6-8.4H8.6z" />,
  unknown: <><path d="M5.3 5.6a2.7 2.7 0 1 1 3.9 2.4c-.8.4-1.2 1-1.2 1.8v.9" {...stroke} stroke-width={1.8} /><circle cx="8" cy="13.6" r="1.1" /></>,
  dormant: <path d="M1.5 9.5H6l-4.5 5H6M7.5 5H11L7.5 9H11M12 1.5h2.5L12 4.5h2.5" {...stroke} stroke-width={1.3} />,
  offline: <path d="M8 1.5l5.5 2v4.2c0 3.4-2.3 5.8-5.5 6.8-3.1-1-5.5-3.4-5.5-6.8V3.5zM2 1.5l12 13" {...stroke} stroke-width={1.3} />,
};

function MhHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      {/* U+FE0E: the fleur-de-lis as text in gold, not as an emoji */}
      <span class="title">{'⚜︎'} The Great Hall</span>
      <span class="sp" />
      <span class="cnt">
        {s.waiting > 0 && <span class="sum">{s.waiting} summons</span>}
        <span>{s.busy} at work</span>
      </span>
      {close}
    </div>
  );
}

function MhBanner({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const burning = t.status === 'waiting';
  const label = mhLabel(t);
  const torch = burning ? fx(MH_TORCH) : {};
  return (
    <>
      {burning && <div class="l glow torch" {...torch} />}
      <div class="l rod" />
      <div class="l cloth"><div class="fab" /></div>
      <div class="l trim" />
      <div class="l hov" />
      <div class={`t charge${burning ? ' torch' : ''}`} aria-hidden="true" {...torch}>
        <svg viewBox="0 0 16 16" fill="currentColor">{CHARGE[t.status]}</svg>
      </div>
      <div class="t name">{t.title}</div>
      {t.project && <div class="t house">House {t.project}</div>}
      <div class="t fill" />
      <div class={`t why ${label.cls}`}>{label.text}</div>
      <div class="t foot">
        {t.since !== null && <span class="dur">{shortDuration(t.since, now)}</span>}
        <Links t={t} />
        <Tags tags={t.tags} palette={MH_TAGS} />
      </div>
      {badges}
    </>
  );
}

export const medievalHall: SkinDef = {
  id: 'medieval_hall', name: 'Medieval Hall', short: 'MEDIEVAL', shell: 'mhall', tile: 'hb',
  Header: MhHeader,
  Tile: MhBanner,
  tags: MH_TAGS,
  style: (t) => ({ '--c': tileColor(t, MH, MH_PINNED_IDLE), ...(mhDim(t) ? { '--a': 0.55, '--g': 0.45 } : {}) }),
  // GridMetrics(minTileWidth: 120, spacing: 10); the banner's frame is 112 high: the 5 px rod and
  // 5 above the charge, 9 at the sides, 15 at the foot (above the 12 px point).
  metrics: { minWidth: 120, minHeight: 112, gap: 10, padding: [10, 9, 15] },
  numerals: ['.mhall .hdr .cnt', '.hb .dur'],
};
