// Starship, ported from session-tiles (Skins/StarshipSkin.swift) by spike S1 (spikes/s1-mac-overlay/ui)
// and fed by real tiles here. Its CSS is starship.css.
import type { ComponentChildren } from 'preact';
import { clock, summary, type Tile, type TileStatus } from '../model';
import { blink, Tags, tileColor, upper, type SkinDef } from './shared';

// Error is Switchyard's (session-tiles had no error status): magenta, apart from waiting's red,
// idle's amber and the pinned-idle violet.
const SS: Record<TileStatus, string> = {
  waiting: '255 59 48', idle: '255 176 0', busy: '57 197 255', error: '255 64 200',
  unknown: '143 163 173', dormant: '90 122 140', offline: '74 90 100',
};
const SS_PINNED_IDLE = '199 125 255';
const SS_TAGS = ['95 227 255', '255 106 213', '107 240 154', '255 224 102', '255 255 255'];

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
