// Retro Arcade, ported from session-tiles (Skins/ArcadeSkin.swift): an 80s cabinet's CRT with
// scanlines and a pixel starfield, tiles with stepped pixel-art corners and 8x8 sprites. Waiting
// tiles blink INSERT COIN, idle ones say PRESS START, busy ones are NOW PLAYING, and an ended pinned
// session is GAME OVER. Its CSS is retro_arcade.css.
import type { ComponentChildren } from 'preact';
import { chaseTrack, defineTrack, fx } from '../effects';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { Links, Tags, tileColor, upper, type SkinDef } from './shared';

// ArcadeSkin.color. Error is Switchyard's (session-tiles had no error status): arcade orange (the
// fourth ghost's), apart from waiting's pink-red, idle's yellow, unknown's purple and the pinned-idle
// green.
// Held (SY-42) is Switchyard's too: PAUSED in white, the pause screen's colour.
export const RA: Record<TileStatus, string> = {
  waiting: '255 45 111', idle: '255 225 77', held: '235 235 245', busy: '61 224 255', error: '255 138 31',
  unknown: '176 124 255', dormant: '106 122 176', offline: '85 85 106',
};
export const RA_PINNED_IDLE = '92 255 92';
const RA_TAGS = ['59 232 255', '255 95 176', '107 255 95', '255 225 77', '255 255 255'];

/** The busy chase: 6 segments (3 with source tags on the line), one step every 120 ms (LEDChase). */
export const RA_CHASE = { 6: chaseTrack(6, 120), 3: chaseTrack(3, 120) };
/** Flicker.attract, 1UP and INSERT COIN: hard on and off, 480 ms each (session-tiles' 0.5 s, put on
 *  the chase's 120 ms grid so the two change together: at most 8.3 changes a second). */
export const RA_ATTRACT = defineTrack('arcade-attract', { prop: 'opacity', step: 480, values: ['1', '0'] });

/** 8x8 sprites from rows of "#" and "." (PixelSprite). Error's ghost is Switchyard's. */
export const SPRITES: Record<TileStatus, string[]> = {
  waiting: ['..####..', '.##..##.', '##.##.##', '##.##.##', '##.##.##', '##.##.##', '.##..##.', '..####..'], // coin
  busy: ['...##...', '...##...', '..####..', '.##..##.', '########', '##.##.##', '#..##..#', '...##...'], // ship
  idle: ['########', '.#....#.', '..#..#..', '...##...', '...##...', '..#..#..', '.#.##.#.', '########'], // hourglass
  held: ['........', '.##..##.', '.##..##.', '.##..##.', '.##..##.', '.##..##.', '.##..##.', '........'], // pause
  error: ['..####..', '.######.', '##.##.##', '##.##.##', '########', '########', '########', '#..##..#'], // ghost
  unknown: ['..####..', '.##..##.', '.....##.', '....##..', '...##...', '...##...', '........', '...##...'], // question
  dormant: ['..####..', '.###....', '###.....', '###.....', '###.....', '###.....', '.###....', '..####..'], // moon
  offline: ['.######.', '########', '#..##..#', '#..##..#', '########', '.##..##.', '.#.##.#.', '.######.'], // skull
};

const spritePath = (rows: string[]) =>
  rows.flatMap((row, y) => [...row].flatMap((ch, x) => (ch === '#' ? [`M${x} ${y}h1v1h-1z`] : []))).join('');

function Sprite({ status }: { status: TileStatus }) {
  return (
    <svg class="spr" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true">
      <path d={spritePath(SPRITES[status])} />
    </svg>
  );
}

/** The status line's words (ArcadeTile.statusLine) and the detail after them. session-tiles showed
 *  an unknown status's raw name; a tile here doesn't carry one, so it says UNKNOWN. */
export function arcadeLabel(t: Tile): { text: string; why: string | null } {
  switch (t.status) {
    case 'waiting': return { text: 'INSERT COIN', why: t.waitingFor ? upper(t.waitingFor) : null };
    case 'busy': return { text: 'NOW PLAYING', why: null };
    case 'idle': return { text: 'PRESS START', why: null };
    case 'held': return { text: 'PAUSED', why: t.holdNote ? upper(t.holdNote) : null };
    case 'error': return { text: 'TILT', why: t.errorKind ? upper(t.errorKind) : null };
    case 'unknown': return { text: 'UNKNOWN', why: null };
    case 'dormant': return { text: 'CONTINUE?', why: null };
    case 'offline': return { text: 'GAME OVER', why: null };
  }
}

function RaHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <span class="up1" {...fx(RA_ATTRACT)}>1UP</span>
      <span class="title">SESSION ARCADE</span>
      <span class="sp" />
      <span class={`coin${s.waiting > 0 ? ' on' : ''}`}>COIN {s.waiting}</span>
      <span class="p1">P1 {s.busy}</span>
      {close}
    </div>
  );
}

function RaCabinet({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const label = arcadeLabel(t);
  // The chase is shorter with source tags on the line, so the label doesn't wrap.
  const n = t.tags.length ? 3 : 6;
  return (
    <>
      <div class="l glow"><div class="edge" /></div>
      <div class="l fill" /><div class="l tint" /><div class="l line" />
      <div class="t r1"><Sprite status={t.status} /><span class="name">{t.title}</span></div>
      <div class="t r2">
        <span class="stage">STAGE {t.project}</span>
        <span class="sp" />
        {t.since !== null && <span class="time">TIME {clock(t.since, now)}</span>}
      </div>
      <div class="t r3">
        <span class="lbl" {...(t.status === 'waiting' ? fx(RA_ATTRACT) : {})}>{label.text}</span>
        {(label.why || t.status === 'busy') && (
          <span class={`stx n${n}`}>
            {label.why && <span class="why">{label.why}</span>}
            {t.status === 'busy' && (
              <span class="chase">{Array.from({ length: n }, (_, k) => <i key={k} {...fx(RA_CHASE[n], k)} />)}</span>
            )}
          </span>
        )}
        <span class="sp" />
        <Links t={t} />
        <Tags tags={t.tags} palette={RA_TAGS} />
      </div>
      {badges}
    </>
  );
}

export const retroArcade: SkinDef = {
  id: 'retro_arcade', name: 'Retro Arcade', short: 'ARCADE', shell: 'arcade', tile: 'cab',
  Header: RaHeader,
  Tile: RaCabinet,
  style: (t) => ({ '--c': tileColor(t, RA, RA_PINNED_IDLE) }),
  // GridMetrics(minTileWidth: 150, spacing: 8); the tile's frame is 66 high with padding 8 x 9.
  metrics: { minWidth: 150, minHeight: 66, gap: 8, padding: [8, 9] },
  numerals: ['.arcade .hdr', '.cab .time'],
  tags: RA_TAGS,
};
