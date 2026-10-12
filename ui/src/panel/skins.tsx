// The two skins, ported from session-tiles (Skins/DJDeckSkin.swift, StarshipSkin.swift) by spike S1
// (spikes/s1-mac-overlay/ui) and fed by real tiles here. A skin draws the header and the tiles;
// clicks, pins and archive are shared (TileShell). Colours are "r g b" triplets for the CSS.
import type { ComponentChildren } from 'preact';
import type { Skin } from '../api';
import { clock, summary, type SourceTag, type Tile, type TileStatus } from './model';

// A new skin is one entry here, its header and tile components below, and one class in panel.css.
// It must follow the skin contract at the top of panel.css, so the tile size, text size and font
// settings (SY-27..29) work in it: grid metrics times --tile-scale, font sizes times --text-scale,
// font families only through var(--font) and var(--font-mono), with its own as --skin-font.
export const SKINS: { id: Skin; name: string; short: string }[] = [
  { id: 'dj_deck', name: 'DJ Deck', short: 'DJ DECK' },
  { id: 'starship', name: 'Starship', short: 'STARSHIP' },
];

// Error is Switchyard's (session-tiles had no error status): magenta in both skins, apart from
// waiting's red, idle's amber and the pinned-idle violet.
const DJ: Record<TileStatus, string> = {
  waiting: '255 45 85', idle: '255 164 27', busy: '30 167 255', error: '255 0 200',
  unknown: '154 154 165', dormant: '62 74 99', offline: '74 74 85',
};
const DJ_PINNED_IDLE = '180 92 255';
const DJ_LEVEL: Record<TileStatus, number> = { waiting: .95, busy: .85, idle: .72, error: .85, unknown: .4, dormant: .3, offline: .3 };
const DJ_TAGS = ['79 240 224', '255 111 207', '168 255 96', '255 228 92', '255 255 255'];

const SS: Record<TileStatus, string> = {
  waiting: '255 59 48', idle: '255 176 0', busy: '57 197 255', error: '255 64 200',
  unknown: '143 163 173', dormant: '90 122 140', offline: '74 90 100',
};
const SS_PINNED_IDLE = '199 125 255';
const SS_TAGS = ['95 227 255', '255 106 213', '107 240 154', '255 224 102', '255 255 255'];

/** Level meter bars: rest scale and period (session-tiles LevelMeter). */
const LM: [number, number][] = [[.6, .23], [.85, .31], [.5, .19], [.7, .27]];

const tileColor = (t: Tile, map: Record<TileStatus, string>, pinnedIdle: string) =>
  t.pinned && t.status === 'idle' ? pinnedIdle : map[t.status];

const upper = (s: string) => s.replace(/_/g, ' ').toUpperCase();
const hhmm = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

/** The tile's tooltip (session-tiles TileButton.help). */
export function tooltip(t: Tile): string {
  const status = t.status === 'waiting' && t.waitingFor ? `waiting (${t.waitingFor})`
    : t.status === 'error' ? `error${t.errorKind ? ` (${t.errorKind.replace(/_/g, ' ')})` : ''}${t.resetsAt ? `, resets ${hhmm(t.resetsAt)}` : ''}`
    : t.status;
  const extra = [t.pinned && 'pinned', t.archived && 'archived', t.stale && 'stale', ...t.tags.map((g) => g.text)].filter(Boolean);
  const action = t.kind === 'cli' ? 'Click to resume in a terminal' : 'Click to open in Claude';
  return `${t.title}\n${t.project ? `${t.project} · ` : ''}${status}${extra.map((x) => ` · ${x}`).join('')}\n${action}`;
}

/** A blinking layer's class and period (LayerEffects blink: opacity 1 → low, autoreverse). */
const blink = (on: boolean, low: number, period: number) =>
  on ? { cls: ` blink b${low}`, style: { '--p': `${period}s` } } : { cls: '', style: {} };

function Tags({ tags, palette }: { tags: SourceTag[]; palette: string[] }) {
  return <>{tags.map((g) => <span key={g.text} class="tag" style={{ '--tc': palette[g.slot % palette.length] }}>{g.text}</span>)}</>;
}

/** A skin's tag colours, for the tag legend (SY-23). */
export const tagPalette = (skin: Skin) => (skin === 'starship' ? SS_TAGS : DJ_TAGS);

// ---------- DJ Deck

function djLabel(t: Tile): string | null {
  switch (t.status) {
    case 'waiting': return upper(t.waitingFor || 'waiting');
    case 'error': return t.errorKind ? `ERROR · ${upper(t.errorKind)}` : 'ERROR';
    case 'unknown': case 'dormant': case 'offline': return t.status.toUpperCase();
    default: return null;
  }
}

export function DjHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  const ctr = (label: string, count: number, c: string, strobe = false) => {
    const b = blink(strobe && count > 0, 25, .4);
    return <div class={`ctr${count ? ' on' : ''}`} style={{ '--c': c }}><span class={`led${b.cls}`} style={b.style} />{label} {count}</div>;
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

export function DjPad({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const label = djLabel(t);
  const b = blink(t.status === 'waiting', 55, .5);
  return (
    <>
      <div class="l glow" />
      <div class={`l back${b.cls}`} style={b.style} />
      <div class="l hot" /><div class="l rim" />
      <div class="t name">{t.title}</div>
      <div class="t fill" />
      {label && <div class={`t why${t.status === 'waiting' ? '' : ' plain'}`}>{label}</div>}
      <div class="t foot">
        <span class="proj">{t.project.toUpperCase()}</span>
        <Tags tags={t.tags} palette={DJ_TAGS} />
        <span class="sp" />
        {t.status === 'busy' && <span class="lm">{LM.map(([rest, p], k) => <i key={k} style={{ '--rest': rest, '--p': `${p}s` }} />)}</span>}
        {t.since !== null && <span class="clock">{clock(t.since, now)}</span>}
      </div>
      {badges}
    </>
  );
}

export const djStyle = (t: Tile) => ({ '--c': tileColor(t, DJ, DJ_PINNED_IDLE), '--lv0': DJ_LEVEL[t.status] });

// ---------- Starship

function ssStatus(t: Tile) {
  switch (t.status) {
    case 'waiting': {
      const b = blink(true, 25, .5);
      return <span class={`status${b.cls}`} style={b.style}>⚠ {upper(t.waitingFor || 'awaiting orders')}</span>;
    }
    case 'busy':
      return (
        <span class="eng">
          <span class="status">ENGAGED</span>
          <span class="chase">{Array.from({ length: 10 }, (_, k) => <i key={k} style={{ animationDelay: `${k * .1}s` }} />)}</span>
        </span>
      );
    case 'idle': return <span class="status dim">STANDBY</span>;
    case 'error': return <span class="status">✖ FAULT{t.errorKind ? ` · ${upper(t.errorKind)}` : ''}</span>;
    case 'unknown': return <span class="status">STATUS UNKNOWN</span>;
    case 'dormant': return <span class="status">❄ CRYOSLEEP</span>;
    case 'offline': return <span class="status">◌ SIGNAL LOST</span>;
  }
}

export function SsHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  const b = blink(true, 20, .5);
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <div class="hrow">
        <span class="a">◢ SESSION CONTROL</span>
        <span class="b">// {s.online} ONLINE</span>
        <span class="sp" />
        {s.waiting
          ? <span class={`alert${b.cls}`} style={b.style}>▲ RED ALERT · {s.waiting} WAITING</span>
          : <span class="ok">● ALL SYSTEMS NOMINAL</span>}
        {close}
      </div>
      <div class="ruler" />
    </div>
  );
}

export function SsStation({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const alarm = t.status === 'waiting';
  const ring = blink(alarm, 30, .4), led = blink(alarm, 15, .4);
  return (
    <>
      <div class="l glow"><div class="base" /></div>
      <div class={`l ring${ring.cls}`} style={ring.style} />
      <div class="l inner" />
      <div class="t r1"><span class={`led${led.cls}`} style={led.style} /><span class="name">{t.title}</span></div>
      <div class="t r2">
        <span class="sector">SECTOR {t.project.toUpperCase() || '—'}</span>
        <span class="sp" />
        {t.since !== null && <span class="tplus">T+{clock(t.since, now)}</span>}
      </div>
      <div class="t r3">{ssStatus(t)}<span class="sp" /><Tags tags={t.tags} palette={SS_TAGS} /></div>
      {badges}
    </>
  );
}

export const ssStyle = (t: Tile) => ({ '--c': tileColor(t, SS, SS_PINNED_IDLE) });
