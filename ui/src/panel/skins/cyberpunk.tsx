// Cyberpunk, ported from session-tiles (Skins/CyberpunkSkin.swift, its loops from LayerEffects.swift):
// neon noir, a rainy black-violet night, tiles outlined in glowing neon tubes with clipped corners,
// condensed caps and kanji status tags. Waiting tiles buzz like a failing neon sign and their titles
// split into pink and cyan; busy tiles run a cyan data chase. Its CSS is cyberpunk.css.
import type { ComponentChildren } from 'preact';
import { chaseTrack, defineTrack, fx } from '../effects';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { holdText, Links, Tags, tileColor, upper, type SkinDef } from './shared';

const PINK = '255 46 136';
const CYAN = '0 240 255';

// session-tiles' colours. Error is Switchyard's (session-tiles had no error status): neon orange, a
// hot sign colour of its own between waiting's pink and idle's yellow, kept apart from the
// pinned-idle green and the cool violets of unknown and the asleep states. Held (SY-42) is
// Switchyard's too: an electric blue, between busy's cyan and the violets.
const CY: Record<TileStatus, string> = {
  waiting: PINK, idle: '255 210 63', held: '64 128 255', busy: CYAN, error: '255 90 31',
  unknown: '167 139 250', dormant: '90 90 138', offline: '74 66 96',
};
const CY_PINNED_IDLE = '124 255 79';
const CY_TAGS = [CYAN, PINK, '182 255 59', '255 229 59', '255 255 255'];

/** The busy data chase: 8 segments, one step every 80 ms (LEDChase). */
export const CY_CHASE = chaseTrack(8, 80);
/** Flicker.neon: 18 values, each held for one step; a buzzing tube that drops out three times. The
 *  step is two chase steps (160 ms, 2.88 s a loop; session-tiles' was 2.6 s), so a waiting and a busy
 *  tile change together: at most 12.5 changes a second. */
export const CY_NEON = defineTrack('cy-neon', {
  prop: 'opacity', step: 160,
  values: ['1', '1', '1', '1', '0.15', '1', '0.35', '1', '1', '1', '1', '1', '1', '0.1', '0.8', '1', '1', '1'],
});

const KANJI: Record<TileStatus, string> = {
  waiting: '警告', idle: '待機', held: '保留', busy: '稼働', error: '故障', unknown: '不明', dormant: '休眠', offline: '切断',
};

/** The tile's kanji tag and status line (CyberTile.tag and statusLine). */
export function cyberLabel(t: Tile): { kanji: string; line: string } {
  const kanji = KANJI[t.status];
  switch (t.status) {
    case 'waiting': return { kanji, line: `!! ${upper(t.waitingFor || 'input required')} !!` };
    case 'busy': return { kanji, line: '▶ JACKED IN' };
    case 'idle': return { kanji, line: '// IDLE' };
    case 'held': return { kanji, line: holdText(t, '// ON HOLD', ' · ', upper) };
    case 'error': return { kanji, line: `!! SYSTEM FAULT${t.errorKind ? ` · ${upper(t.errorKind)}` : ''} !!` };
    case 'unknown': return { kanji, line: '// UNKNOWN' };
    case 'dormant': return { kanji, line: '// SLEEP MODE' };
    case 'offline': return { kanji, line: '// FLATLINED' };
  }
}

function CyHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <span class="title">NEON//SESSIONS</span>
      <span class="kana">セッション</span>
      <span class="sp" />
      {s.waiting > 0 && <span class="ctr alert">■ {s.waiting} ALERT</span>}
      <span class="ctr live">■ {s.busy} LIVE</span>
      {close}
    </div>
  );
}

function CyTile({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const { kanji, line } = cyberLabel(t);
  // Waiting tiles buzz their tube and their status line.
  const buzz = t.status === 'waiting' ? fx(CY_NEON) : {};
  return (
    <>
      <div class="l base" />
      <div class="l tint" />
      {/* The neon tube: a soft halo and a bright core. .tube holds its resting opacity, .neon buzzes. */}
      <div class="l tube"><div class="l neon" {...buzz}><div class="l halo"><i /></div><div class="l core" /></div></div>
      <div class="t r1"><span class="kj">{kanji}</span><span class="name">{t.title}</span></div>
      <div class="t r2">
        <span class="proj">{t.project.toLowerCase()}</span>
        <span class="sep">//</span>
        <span class="sp" />
        <Links t={t} />
        <Tags tags={t.tags} palette={CY_TAGS} />
        {t.since !== null && <span class="clock">{clock(t.since, now)}</span>}
      </div>
      <div class="t r3">
        {t.status === 'busy'
          ? (
            <span class="eng">
              <span class="status">{line}</span>
              <span class="chase">{Array.from({ length: 8 }, (_, k) => <i key={k} {...fx(CY_CHASE, k)} />)}</span>
            </span>
          )
          : <span class="status" {...buzz}>{line}</span>}
      </div>
      {badges}
    </>
  );
}

export const cyberpunk: SkinDef = {
  id: 'cyberpunk', name: 'Cyberpunk', short: 'CYBER', shell: 'cy', tile: 'cyt',
  Header: CyHeader,
  Tile: CyTile,
  tags: CY_TAGS,
  style: (t) => ({ '--c': tileColor(t, CY, CY_PINNED_IDLE) }),
  // GridMetrics(minTileWidth: 150, spacing: 8); the tile's frame is 64 high with padding 7 x 9.
  metrics: { minWidth: 150, minHeight: 64, gap: 8, padding: [7, 9] },
  numerals: ['.cy .hdr .ctr', '.cyt .clock'],
};
