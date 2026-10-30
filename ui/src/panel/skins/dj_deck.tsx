// DJ Deck, ported from session-tiles (Skins/DJDeckSkin.swift) by spike S1 (spikes/s1-mac-overlay/ui)
// and fed by real tiles here. Its CSS is dj_deck.css.
import type { ComponentChildren } from 'preact';
import { defineTrack, fx, keyframes, sampled } from '../effects';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { blink, holdText, Links, Tags, tileColor, upper, type SkinDef } from './shared';

// Error is Switchyard's (session-tiles had no error status): magenta, apart from waiting's red,
// idle's amber and the pinned-idle violet. Held (SY-42), a paused deck, is Switchyard's too: lime.
const DJ: Record<TileStatus, string> = {
  waiting: '255 45 85', idle: '255 164 27', held: '150 230 60', busy: '30 167 255', error: '255 0 200',
  unknown: '154 154 165', dormant: '62 74 99', offline: '74 74 85',
};
const DJ_PINNED_IDLE = '180 92 255';
const DJ_LEVEL: Record<TileStatus, number> = { waiting: .95, busy: .85, idle: .72, held: .6, error: .85, unknown: .4, dormant: .3, offline: .3 };
const DJ_TAGS = ['79 240 224', '255 111 207', '168 255 96', '255 228 92', '255 255 255'];

/** Level meter bars: rest scale and period in ms (session-tiles LevelMeter: scaleY .25 <-> 1 over the
 *  period, eased, autoreverse). Stepped, every bar takes a new level 5 times a second, sampled from
 *  that loop, so each keeps its own rhythm. */
const LM: [number, number][] = [[.6, 230], [.85, 310], [.5, 190], [.7, 270]];
export const DJ_METER_STEP = 200;
export const DJ_METER = LM.map(([, p], k) => defineTrack(`dj-meter-${k}`, {
  prop: 'transform', step: DJ_METER_STEP,
  values: sampled(2 * p, DJ_METER_STEP, keyframes([.25, 1])).map((v) => `scaleY(${Math.round(v * 100) / 100})`),
}));

export function djLabel(t: Tile): string | null {
  switch (t.status) {
    case 'waiting': return upper(t.waitingFor || 'waiting');
    case 'held': return holdText(t, '⏸ PAUSE', ' · ', upper);
    case 'error': return t.errorKind ? `ERROR · ${upper(t.errorKind)}` : 'ERROR';
    case 'unknown': case 'dormant': case 'offline': return t.status.toUpperCase();
    default: return null;
  }
}

function DjHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  const ctr = (label: string, count: number, c: string, strobe = false) => {
    return <div class={`ctr${count ? ' on' : ''}`} style={{ '--c': c }}><span class="led" {...blink(strobe && count > 0, .25, 400)} />{label} {count}</div>;
  };
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <span class="title">SESSION DECK</span>
      <span class="sp" />
      {ctr('CUE', s.waiting, DJ.waiting, true)}{ctr('IDLE', s.idle, DJ.idle)}{ctr('LIVE', s.busy, DJ.busy)}
      {close}
    </div>
  );
}

function DjPad({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const label = djLabel(t);
  return (
    <>
      <div class="l glow" />
      <div class="l back" {...blink(t.status === 'waiting', .55, 500)} />
      <div class="l hot" /><div class="l rim" />
      <div class="t name">{t.title}</div>
      <div class="t fill" />
      {label && <div class={`t why${t.status === 'waiting' ? '' : ' plain'}`}>{label}</div>}
      <div class="t foot">
        <span class="proj">{t.project.toUpperCase()}</span>
        <Links t={t} />
        <Tags tags={t.tags} palette={DJ_TAGS} />
        <span class="sp" />
        {t.status === 'busy' && <span class="lm">{LM.map(([rest], k) => <i key={k} style={{ '--rest': rest }} {...fx(DJ_METER[k])} />)}</span>}
        {t.since !== null && <span class="clock">{clock(t.since, now)}</span>}
      </div>
      {badges}
    </>
  );
}

export const djDeck: SkinDef = {
  id: 'dj_deck', name: 'DJ Deck', short: 'DJ DECK', shell: 'dj', tile: 'pad',
  Header: DjHeader,
  Tile: DjPad,
  tags: DJ_TAGS,
  style: (t) => ({ '--c': tileColor(t, DJ, DJ_PINNED_IDLE), '--lv0': DJ_LEVEL[t.status] }),
  // GridMetrics(minTileWidth: 112, spacing: 8); the pad's frame is 84 high with padding 7.
  metrics: { minWidth: 112, minHeight: 84, gap: 8, padding: [7] },
  numerals: ['.dj .hdr .ctr', '.pad .clock'],
};
