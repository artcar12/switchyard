// Reactor Control Room, ported from session-tiles (Skins/ReactorSkin.swift and the lamp blink and
// swinging needle of LayerEffects.swift): a 1970s control room. Pale green enamel panel, instrument
// modules with black engraved label plates, incandescent lamps and analog dials. Waiting = flashing
// red SCRAM lamp with the needle trembling in the red, busy = green RUN lamp with a hunting needle,
// idle = amber standby lamp. Its CSS is reactor.css.
import type { ComponentChildren } from 'preact';
import { defineTrack, fx, keyframes, sampled } from '../effects';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { blink, linked, Links, Tags, upper, type SkinDef } from './shared';

// Lamp colours, as "r g b". Error is Switchyard's (session-tiles had no error status): a magenta
// lamp, as in the other skins, apart from SCRAM's red and the pinned-idle blue lamp.
// Held (SY-42) is Switchyard's too: a cyan HOLD lamp, apart from the pinned-idle blue.
export const RX_LAMP: Record<TileStatus, string> = {
  waiting: '255 59 42', idle: '255 170 34', held: '40 220 225', busy: '75 224 101', error: '255 69 208',
  unknown: '244 241 224', dormant: '110 122 134', offline: '60 63 56',
};
export const RX_PINNED_IDLE = '79 168 255';
/** Source tag plates, painted like equipment labels. */
export const RX_TAGS = ['31 94 107', '122 35 80', '47 95 42', '58 63 140', '22 24 26'];

const INK = '30 34 25';
/** Stamp text and colour, a printed status box beside the lamp. Error is FAULT in a dark magenta,
 *  readable on the cream face like the others. */
export function rxStamp(t: Tile): { text: string; color: string } {
  switch (t.status) {
    case 'waiting': return { text: 'SCRAM', color: 'rgb(200 40 30)' };
    case 'busy': return { text: 'RUN', color: 'rgb(46 125 58)' };
    case 'idle': return { text: 'STBY', color: t.pinned ? 'rgb(42 111 176)' : 'rgb(154 101 16)' };
    case 'held': return { text: 'HOLD', color: 'rgb(18 118 122)' };
    case 'error': return { text: 'FAULT', color: 'rgb(163 36 138)' };
    // session-tiles stamped the raw status word; Switchyard's tiles don't carry it.
    case 'unknown': return { text: 'UNKNOWN', color: `rgb(${INK})` };
    case 'dormant': return { text: 'COLD', color: 'rgb(61 90 117)' };
    case 'offline': return { text: 'OFF', color: `rgb(${INK} / .5)` };
  }
}

/** A stable channel number from the session id (session-tiles: h = 7, h = h * 31 + scalar, in
 *  wrapping UInt32 arithmetic over the id's Unicode scalars). */
export function channel(id: string): string {
  let h = 7;
  for (const ch of id) h = (Math.imul(h, 31) + ch.codePointAt(0)!) >>> 0;
  return `CH-${String(h % 100).padStart(2, '0')}`;
}

/** The line under the instruments: what a waiting session wants, what a held one waits on, or
 *  channel and project. */
export function rxLine(t: Tile): { text: string; alarm: boolean } {
  if (t.status === 'waiting') return { text: upper(t.waitingFor || 'operator required'), alarm: true };
  if (t.status === 'error') return { text: upper(t.errorKind || 'system fault'), alarm: true };
  if (t.status === 'held' && t.holdNote) return { text: upper(t.holdNote), alarm: false };
  const ch = channel(t.id);
  return { text: t.project ? `${ch} · ${t.project}` : ch, alarm: false };
}

/** Needle angle at rest, in degrees from vertical (scale -60..60); waiting and busy swing from it
 *  (RX_SWING). Error, Switchyard's, sits hard against the top stop. */
export const RX_NEEDLE: Record<TileStatus, number> = {
  waiting: 55, busy: -25, idle: -48, held: -36, error: 60, unknown: 0, dormant: -60, offline: -60,
};

/** The reactor's effects step on one 150 ms grid, so they change together: at most 6.7 times a
 *  second. session-tiles' timings are close to it: the SCRAM lamps blink every 0.45 s; the waiting
 *  needle trembles in the red through 55 59 53 58 54 (0.6 s there, each held 150 ms here, 0.75 s);
 *  the busy needle hunts through -25 20 -5 38 5 30 -15 (3.2 s, eased; sampled every 150 ms over
 *  3.15 s). */
export const RX_STEP = 150;
const rotate = (deg: number) => `rotate(${Math.round(deg * 10) / 10}deg)`;
/** Which needles swing, and their tracks; each starts at the status's rest angle. */
export const RX_SWING: Partial<Record<TileStatus, string>> = {
  waiting: defineTrack('rx-needle-wait', { prop: 'transform', step: RX_STEP, values: [55, 59, 53, 58, 54].map(rotate) }),
  busy: defineTrack('rx-needle-run', {
    prop: 'transform', step: RX_STEP, values: sampled(21 * RX_STEP, RX_STEP, keyframes([-25, 20, -5, 38, 5, 30, -15])).map(rotate),
  }),
};

const asleep = (s: TileStatus) => s === 'dormant' || s === 'offline';

// The dial's scale, drawn once: 46 x 28 with the pivot at (23, 25) and a radius of 19. Ticks every
// 10 degrees from -60 to 60, long ones every 30; 40 and up in red, plus a red arc over that zone.
const DIAL = (() => {
  const cx = 23, cy = 25, r = 19;
  const at = (deg: number, rad: number) => {
    const a = ((deg - 90) * Math.PI) / 180;
    return `${(cx + Math.cos(a) * rad).toFixed(2)} ${(cy + Math.sin(a) * rad).toFixed(2)}`;
  };
  const d = { inkLong: '', inkShort: '', redLong: '', redShort: '' };
  for (let i = 0; i <= 12; i++) {
    const deg = -60 + i * 10, long = i % 3 === 0;
    const k = `${deg >= 40 ? 'red' : 'ink'}${long ? 'Long' : 'Short'}` as keyof typeof d;
    d[k] += `M${at(deg, r - (long ? 5 : 3))}L${at(deg, r)}`;
  }
  return { ...d, arc: `M${at(40, r - 1)}A${r - 1} ${r - 1} 0 0 1 ${at(60, r - 1)}` };
})();

function Dial({ status }: { status: TileStatus }) {
  const swing = RX_SWING[status];
  return (
    <span class="dial" aria-hidden="true">
      <svg viewBox="0 0 46 28" width="46" height="28">
        <path d={DIAL.inkLong} stroke="rgb(0 0 0 / .8)" stroke-width="1.2" />
        <path d={DIAL.inkShort} stroke="rgb(0 0 0 / .8)" stroke-width=".7" />
        <path d={DIAL.redLong} stroke="#c8281e" stroke-width="1.2" />
        <path d={DIAL.redShort} stroke="#c8281e" stroke-width=".7" />
        <path d={DIAL.arc} stroke="#c8281e" stroke-width="2" fill="none" />
      </svg>
      <i class="ndl" style={{ '--a': `${RX_NEEDLE[status]}deg` }} {...(swing ? fx(swing) : {})} />
      <i class="hub" />
    </span>
  );
}

/** Round incandescent lamp in a black bezel: the fill (which blinks) carries the glow, the glass
 *  highlight over it stays still. Unlit (no glow, a dim highlight) for sleeping sessions. */
function Lamp({ c, lit, flashing }: { c?: string; lit: boolean; flashing: boolean }) {
  return (
    <span class={`lamp${lit ? '' : ' off'}`} style={c ? { '--c': c } : undefined}>
      <i class="fill" {...blink(flashing, .15, 3 * RX_STEP)} />
    </span>
  );
}

function RxHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  const lamp = (label: string, count: number, status: TileStatus) => (
    <span class="hl">
      <Lamp c={RX_LAMP[count > 0 ? status : 'offline']} lit={count > 0} flashing={status === 'waiting' && count > 0} />
      {label} {count}
    </span>
  );
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <span class="title">REACTOR<span class="w2"> CONTROL</span></span>
      <span class="sp" />
      {lamp('SCRAM', s.waiting, 'waiting')}{lamp('STBY', s.idle, 'idle')}{lamp('RUN', s.busy, 'busy')}
      {close}
    </div>
  );
}

function RxModule({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const stamp = rxStamp(t), line = rxLine(t);
  return (
    <>
      <div class="l hov" />
      <div class="t plate"><span class="name">{t.title}</span></div>
      <div class="t body">
        <div class="row">
          <span class="id">
            <Lamp lit={!asleep(t.status)} flashing={t.status === 'waiting'} />
            <span class="stamp">{stamp.text}</span>
          </span>
          {/* Right to left (reactor.css): what doesn't fit drops from the clock end. */}
          <span class="inst">
            <Dial status={t.status} />
            {(t.tags.length > 0 || linked(t)) && <span class="tags"><Links t={t} /><Tags tags={t.tags} palette={RX_TAGS} /></span>}
            {t.since !== null && <span class="clk">{clock(t.since, now)}</span>}
          </span>
        </div>
        <div class={`line${line.alarm ? ' alarm' : ''}`}>{line.text}</div>
      </div>
      <div class="l rim" />
      {badges}
    </>
  );
}

export const reactor: SkinDef = {
  id: 'reactor', name: 'Reactor Control Room', short: 'REACTOR', shell: 'rx', tile: 'rxm',
  Header: RxHeader,
  Tile: RxModule,
  tags: RX_TAGS,
  style: (t) => ({
    '--c': t.pinned && t.status === 'idle' ? RX_PINNED_IDLE : RX_LAMP[t.status],
    '--sc': rxStamp(t).color,
  }),
  // GridMetrics(minTileWidth: 160, spacing: 8); the module's frame is 70 high. It has no padding of
  // its own: the label plate (4 x 6) and the instrument area under it (6 x 7) carry their own.
  metrics: { minWidth: 160, minHeight: 70, gap: 8, padding: [0] },
  numerals: ['.rx .hdr .hl', '.rxm .clk'],
};
