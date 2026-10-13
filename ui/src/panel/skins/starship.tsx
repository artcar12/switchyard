// Starship, ported from session-tiles (Skins/StarshipSkin.swift) by spike S1 (spikes/s1-mac-overlay/ui)
// and fed by real tiles here. Its CSS is starship.css.
import type { ComponentChildren } from 'preact';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { blink, holdText, Tags, tileColor, upper, type SkinDef } from './shared';

// Error is Switchyard's (session-tiles had no error status): magenta, apart from waiting's red,
// idle's amber and the pinned-idle violet. Held (SY-42) is Switchyard's too: a docking green.
const SS: Record<TileStatus, string> = {
  waiting: '255 59 48', idle: '255 176 0', held: '120 230 120', busy: '57 197 255', error: '255 64 200',
  unknown: '143 163 173', dormant: '90 122 140', offline: '74 90 100',
};
const SS_PINNED_IDLE = '199 125 255';
const SS_TAGS = ['95 227 255', '255 106 213', '107 240 154', '255 224 102', '255 255 255'];

/** The status line's words (the busy chase and the waiting blink are drawn around them). */
export function ssLabel(t: Tile): string {
  switch (t.status) {
    case 'waiting': return `⚠ ${upper(t.waitingFor || 'awaiting orders')}`;
    case 'busy': return 'ENGAGED';
    case 'idle': return 'STANDBY';
    case 'held': return holdText(t, '⏸ HOLD', ' · ', upper);
    case 'error': return `✖ FAULT${t.errorKind ? ` · ${upper(t.errorKind)}` : ''}`;
    case 'unknown': return 'STATUS UNKNOWN';
    case 'dormant': return '❄ CRYOSLEEP';
    case 'offline': return '◌ SIGNAL LOST';
  }
}

function ssStatus(t: Tile) {
  const text = ssLabel(t);
  switch (t.status) {
    case 'waiting': {
      const b = blink(true, 25, .5);
      return <span class={`status${b.cls}`} style={b.style}>{text}</span>;
    }
    case 'busy':
      return (
        <span class="eng">
          <span class="status">{text}</span>
          <span class="chase">{Array.from({ length: 10 }, (_, k) => <i key={k} style={{ animationDelay: `${k * .1}s` }} />)}</span>
        </span>
      );
    case 'idle': return <span class="status dim">{text}</span>;
    default: return <span class="status">{text}</span>;
  }
}

function SsHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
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

function SsStation({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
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

export const starship: SkinDef = {
  id: 'starship', name: 'Starship', short: 'STARSHIP', shell: 'ss', tile: 'st',
  Header: SsHeader,
  Tile: SsStation,
  tags: SS_TAGS,
  style: (t) => ({ '--c': tileColor(t, SS, SS_PINNED_IDLE) }),
  // GridMetrics(minTileWidth: 165, spacing: 7); the station's frame is 62 high with padding 7 x 9.
  metrics: { minWidth: 165, minHeight: 62, gap: 7, padding: [7, 9] },
  numerals: ['.ss .hdr .hrow', '.st .tplus'],
};
