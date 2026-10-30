// Classic, session-tiles' original look (Skins/ClassicSkin.swift): flat rounded tiles in the status
// colour with white text, a quiet header and system controls, light or dark. It has no looping
// effects. session-tiles drew it over the window's system blur; this panel's window is opaque, so
// classic.css paints a flat background in the HUD material's tone instead.
import type { ComponentChildren } from 'preact';
import { summary, type Tile, type TileStatus } from '../model';
import { holdText, Links, Tags, tileColor, type SkinDef } from './shared';

// The colours are CSS variables (classic.css), since they follow light and dark mode. Error is
// Switchyard's (session-tiles had no error status): magenta, as in the other skins, apart from
// waiting's red and the pinned-idle violet. Held (SY-42) is Switchyard's too: teal.
const CL: Record<TileStatus, string> = {
  waiting: 'var(--cl-waiting)', idle: 'var(--cl-idle)', held: 'var(--cl-held)', busy: 'var(--cl-busy)', error: 'var(--cl-error)',
  unknown: 'var(--cl-unknown)', dormant: 'var(--cl-dormant)', offline: 'var(--cl-offline)',
};
const CL_PINNED_IDLE = 'var(--cl-pinned)';
const CL_TAGS = ['15 143 128', '181 54 127', '60 127 30', '74 79 184', '122 82 48'];

/** "0m", "12m", "3h 05m": time in the current status (session-tiles TileModel.shortDuration). */
export function shortDuration(since: number, now: number): string {
  const m = Math.floor(Math.max(0, now - since) / 60_000);
  return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`;
}

const spaced = (s: string) => s.replace(/_/g, ' ');

/** The status line under the project row: none for busy and idle, whose colours say it. */
export function classicLabel(t: Tile): { text: string; plain: boolean } | null {
  switch (t.status) {
    case 'waiting': return { text: t.waitingFor ? `Waiting: ${spaced(t.waitingFor)}` : 'Waiting', plain: false };
    case 'error': return { text: t.errorKind ? `Error: ${spaced(t.errorKind)}` : 'Error', plain: false };
    case 'held': return { text: holdText(t, 'Held'), plain: false };
    case 'unknown': return { text: 'Status: unknown', plain: true };
    case 'dormant': return { text: 'Not running', plain: false };
    case 'offline': return { text: 'Offline', plain: false };
    default: return null;
  }
}

function ClassicHeader({ tiles, close }: { tiles: Tile[]; close: ComponentChildren }) {
  const s = summary(tiles);
  return (
    <div class="hdr" data-tauri-drag-region="deep">
      <span class="title">Sessions</span>
      <span class="sp" />
      {s.waiting > 0 && <span class="wait">{s.waiting} waiting</span>}
      <span>{tiles.length} shown</span>
      {close}
    </div>
  );
}

function ClassicTile({ t, now, badges }: { t: Tile; now: number; badges: ComponentChildren }) {
  const label = classicLabel(t);
  return (
    <>
      <div class="bg" />
      <div class="t name">{t.title}</div>
      <div class="t row">
        <span class="proj">{t.project}</span>
        <span class="sp" />
        <Links t={t} />
        <Tags tags={t.tags} palette={CL_TAGS} />
        {t.since !== null && <span class="dur">{shortDuration(t.since, now)}</span>}
      </div>
      {label && <div class={`t why${label.plain ? ' plain' : ''}`}>{label.text}</div>}
      {badges}
    </>
  );
}

export const classic: SkinDef = {
  id: 'classic', name: 'Classic', short: 'CLASSIC', shell: 'classic', tile: 'ctile',
  Header: ClassicHeader,
  Tile: ClassicTile,
  tags: CL_TAGS,
  style: (t) => ({ '--c': tileColor(t, CL, CL_PINNED_IDLE) }),
  // GridMetrics(minTileWidth: 160, spacing: 6); the tile's frame is 50 high with padding 6 x 8.
  metrics: { minWidth: 160, minHeight: 50, gap: 6, padding: [6, 8] },
  numerals: ['.classic .hdr', '.ctile .dur'],
};
