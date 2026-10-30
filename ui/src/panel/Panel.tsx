// The live panel (spec §1, §2 Panel): tiles from the engine snapshot in the chosen skin, the
// control strip, pins, holds, dormant, archive and a close button. Data and actions are in
// data.ts, the rules in model.ts, the skins in skins/ and the strip in Strip.tsx.
//
// Each skin's header is the window's drag strip (data-tauri-drag-region="deep": anywhere in it but
// its buttons): with Overlay on (macOS) the panel has no native title bar, so the page moves it.
//
// Cost: nothing here polls (data.ts asks after a terminal resume only while one waits; the tag
// legend's heartbeat rewrites one localStorage key every 2 minutes, legend.ts). The panel redraws
// when data arrives (`changed`), when a control moves, and when a clock's minute flips or a session
// crosses the standby cutoff (one timer, set to that moment; none at all when no tile shows a
// clock). The skins' effects step on one more timer (effects.ts), set to their next change while
// any is on screen; with animations off it stops and every effect rests.
import type { ComponentChildren } from 'preact';
import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import { HOLD_NOTE_MAX } from '../api';
import { appName } from '../registry';
import { useStore } from '../state';
import {
  dismissNotice, effectiveHolds, effectivePins, filterStore, hidePanel, openTile, panelStore, saveSettings, setArchived,
  setFilter, setHold, startPanelData, togglePin,
} from './data';
import { lookOf, shellProps } from './appearance';
import { useEffectTicker } from './effects';
import { LEGEND_HEARTBEAT_MS, legendReport, publishLegend, touchLegend } from './legend';
import { buildPanel, nextChangeAt, withTagLine, type Tile } from './model';
import { skinDef, tooltip, type SkinDef } from './skins';
import { Strip } from './Strip';

const PIN = 'M16 3l5 5-3 1-4 4 1 5-2 2-4-4-5 5-1-1 5-5-4-4 2-2 5 1 4-4z';
const BOX = 'M3 4h18v4H3zM5 9h14v11H5zM9 12h6v2H9z';
const UNDO = 'M9 5L3 11l6 6v-4h6a4 4 0 0 1 0 8h-3v2h3a6 6 0 0 0 0-12H9z';
const PAUSE = 'M6 4h4v16H6zM14 4h4v16h-4z';

function Icon({ d }: { d: string }) {
  return <svg viewBox="0 0 24 24" aria-hidden="true"><path d={d} /></svg>;
}

/** Pin, hold and archive toggles in a tile's top-right corner (session-tiles PinBadge,
 *  ArchiveBadge; the hold is SY-42's): shown on hover, and always on pinned, held or archived
 *  tiles. Holding asks for an optional note first (`onHold`); unholding is one click. A tile with
 *  no row behind it (`holdable` false) has no hold badge. */
/** The archive badge's hint: archiving goes through the app the session's provider names. */
const archiveHint = (app: string | null) =>
  app ? `Archive this session in ${app} (its sidebar shows it after ${app} restarts)` : 'Archive this session';

function Badges({ t, onHold }: { t: Tile; onHold: () => void }) {
  return (
    <div class="badges">
      {t.holdable && (
        <button class={`bdg hold${t.held ? ' on' : ''}`} onClick={() => (t.held ? setHold(t, false) : onHold())}
          aria-label={t.held ? 'Unhold' : 'Hold'}
          title={t.held
            ? `Unhold${t.holdNote ? ` (held: ${t.holdNote})` : ''}: back to its own status`
            : 'Hold: waiting on something Switchyard can’t see (clears itself when the session gets its next prompt)'}>
          <Icon d={PAUSE} />
        </button>
      )}
      {t.archivable && (
        <button class={`bdg arch${t.archived ? ' on' : ''}`} onClick={() => setArchived(t, !t.archived)}
          aria-label={t.archived ? 'Unarchive' : 'Archive'}
          title={t.archived ? 'Unarchive this session' : archiveHint(appName(t.provider))}>
          <Icon d={t.archived ? UNDO : BOX} />
        </button>
      )}
      <button class={`bdg pin${t.pinned ? ' on' : ''}`} onClick={() => togglePin(t)}
        aria-label={t.pinned ? 'Unpin' : 'Pin'}
        title={t.pinned ? 'Unpin: let the filters hide this tile again' : 'Pin: keep this tile on the panel'}>
        <Icon d={PIN} />
      </button>
    </div>
  );
}

/** The hold's note, asked over the tile: Enter or Hold holds, Escape or a click away cancels (a
 *  capture `pointerdown` outside the form, as the strip's drop-up: WebKit buttons on macOS don't
 *  take focus, so a focusout would cancel the Hold click itself). Focus moving to another control
 *  in the page cancels too. */
function HoldForm({ t, done }: { t: Tile; done: () => void }) {
  const [note, setNote] = useState('');
  const form = useRef<HTMLFormElement>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    const away = (e: PointerEvent) => { if (!form.current?.contains(e.target as Node)) done(); };
    document.addEventListener('pointerdown', away, true);
    window.addEventListener('blur', done);
    return () => {
      document.removeEventListener('pointerdown', away, true);
      window.removeEventListener('blur', done);
    };
  }, []);
  const hold = (e: Event) => {
    e.preventDefault();
    setHold(t, true, note);
    done();
  };
  return (
    <form ref={form} class="hold-form" onSubmit={hold}
      onKeyDown={(e) => { if (e.key === 'Escape') { e.preventDefault(); done(); } }}
      onFocusOut={(e) => {
        const to = e.relatedTarget as Node | null;
        if (to && !form.current?.contains(to)) done();
      }}>
      <input ref={input} value={note} maxLength={HOLD_NOTE_MAX} placeholder="Waiting on… (optional)"
        aria-label="What the session waits on" onInput={(e) => setNote((e.target as HTMLInputElement).value)} />
      <button type="submit">Hold</button>
    </form>
  );
}

/** A tile is a list item holding two kinds of control side by side, never one inside the other: a
 *  transparent button over the whole tile that opens the session, and the badges above it. */
function TileView({ t, now, skin, opening, holding, setHolding }: {
  t: Tile; now: number; skin: SkinDef; opening: boolean; holding: boolean; setHolding: (on: boolean) => void;
}) {
  const cls = `${skin.tile} s-${t.status}${t.pinned ? ' pinned' : ''}${t.held ? ' held' : ''}${t.archived ? ' archived' : ''}${t.stale ? ' stale' : ''}${opening ? ' opening' : ''}`;
  const base = withTagLine(tooltip(t), t.tags);
  const tip = opening ? `Opening in a terminal…\n${base}` : base;
  const badges = <Badges t={t} onHold={() => setHolding(true)} />;
  return (
    <div class={cls} style={skin.style(t)} role="listitem" title={tip} aria-busy={opening || undefined}>
      <button class="hit" aria-label={tip.split('\n').join('. ')} onClick={() => openTile(t)} />
      <skin.Tile t={t} now={now} badges={badges} />
      {opening && <span class="opening-tag" aria-hidden="true">Opening…</span>}
      {holding && <HoldForm t={t} done={() => setHolding(false)} />}
    </div>
  );
}

function Banner({ text, onClick, kind }: { text: string; onClick?: () => void; kind: 'err' | 'warn' }) {
  return (
    <div class={`banner ${kind}`} role={kind === 'err' ? 'alert' : 'status'} onClick={onClick} tabIndex={onClick ? 0 : undefined}
      title={onClick ? 'Dismiss' : undefined}
      onKeyDown={onClick && ((e) => { if (e.key === 'Enter' || e.key === ' ' || e.key === 'Escape') { e.preventDefault(); onClick(); } })}>
      {text}
    </div>
  );
}

export function Panel() {
  const d = useStore(panelStore);
  const filter = useStore(filterStore);
  const [, setTick] = useState(0);
  const shell = useRef<HTMLDivElement>(null);
  // The tile whose hold note is being asked for (HoldForm).
  const [holding, setHolding] = useState<string | null>(null);
  useEffect(() => { startPanelData(); }, []);

  const now = Date.now();
  const pins = useMemo(() => effectivePins(d), [d.live, d.pinOverrides]);
  const holds = useMemo(() => effectiveHolds(d), [d.live, d.ended, d.holdOverrides]);
  const live = d.live?.sessions ?? [];
  const result = buildPanel({
    live, ended: d.ended, pins, holds, archived: d.archiveOverrides, pinCache: d.pinCache, filter, now,
  });
  // The note form's tile left the grid (filtered, gone, held from elsewhere): drop it, so the form
  // doesn't come back by itself when the tile does.
  const holdingShown = holding !== null && result.tiles.some((t) => t.ref === holding && t.holdable);
  useEffect(() => { if (holding !== null && !holdingShown) setHolding(null); }, [holding, holdingShown]);

  // Redraw when the next clock minute flips or a session crosses the standby cutoff; never more
  // than once a second, and not while the panel is hidden (it redraws when shown again).
  const next = nextChangeAt(result.tiles, { live, ended: d.ended, filter, now, pins, holds, archived: d.archiveOverrides });
  useEffect(() => {
    if (next === null) return;
    const id = window.setTimeout(() => {
      if (document.visibilityState === 'visible') setTick((n) => n + 1);
    }, Math.max(1000, next - Date.now() + 20));
    return () => window.clearTimeout(id);
  }, [next]);
  useEffect(() => {
    const shown = () => { if (document.visibilityState === 'visible') setTick((n) => n + 1); };
    document.addEventListener('visibilitychange', shown);
    return () => document.removeEventListener('visibilitychange', shown);
  }, []);

  // Animations wait for the stored setting: on Linux the default is off (SY-9), so nothing runs
  // until the backend says otherwise.
  const animations = d.settings?.animations ?? false;
  const look = lookOf(d.settings);
  const skin = look.skin;
  const def = skinDef(skin);
  const legend = result.legend;
  const palette = def.tags;
  // The dashboard's tag guide shows what the panel reports (legend.ts), once there is something to
  // report, with a heartbeat so the dashboard can tell a current report from one left behind.
  useEffect(() => { if (d.live) publishLegend(legendReport(legend, palette, Date.now())); });
  useEffect(() => {
    // A hidden webview may hold its timers back, so the report is also renewed whenever the panel
    // is shown or hidden; a change to the legend is written at once (publishLegend above).
    const beat = () => touchLegend(Date.now());
    const id = window.setInterval(beat, LEGEND_HEARTBEAT_MS);
    document.addEventListener('visibilitychange', beat);
    return () => { window.clearInterval(id); document.removeEventListener('visibilitychange', beat); };
  }, []);

  // The skins' effects (effects.ts): read off the wall clock, so effects with the same step stay in
  // step however late their tile appeared (S1's alignment, LayerClock.alignedBeginTime).
  const stepping = useEffectTicker(shell, animations);

  const close: ComponentChildren = (
    <button class="close" aria-label="Close panel" title="Close (the tray's Show panel brings it back)" onClick={() => hidePanel()}>
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7" /></svg>
    </button>
  );
  const stale = live.some((r) => r.stale);
  const empty = result.tiles.length === 0;

  return (
    <div ref={shell} class={`shell ${def.shell}${animations ? '' : ' still'}`} data-skin={skin} data-anim={animations ? 'on' : 'off'} data-steps={stepping ? 'on' : 'off'}
      {...shellProps(look)}>
      <section class="panel" data-tauri-drag-region>
        <def.Header tiles={result.tiles} close={close} />
        {d.error && <Banner kind="err" text={`Can't read live sessions: ${d.error}`} />}
        {!d.error && stale && <Banner kind="warn" text="Live data is stale: the engine hasn't refreshed recently." />}
        {d.notice && <Banner kind="err" text={d.notice.text} onClick={() => dismissNotice()} />}
        {empty ? (
          <div class="empty" data-tauri-drag-region>
            {!d.live && !d.error ? 'Loading…' : result.hidden > 0 ? `${result.hidden} hidden by filters` : 'No active sessions'}
          </div>
        ) : (
          <div class="grid" role="list" aria-label="Live sessions">
            {result.tiles.map((t) => (
              <TileView key={t.ref} t={t} now={now} skin={def} opening={d.opening.has(t.ref)}
                holding={holding === t.ref} setHolding={(on) => setHolding(on ? t.ref : null)} />
            ))}
          </div>
        )}
      </section>
      <Strip
        filter={filter} setFilter={setFilter} hidden={result.hidden} dormant={result.dormant}
        look={look} setLook={saveSettings}
        animations={animations} setAnimations={(on) => saveSettings({ animations: on })}
        legend={legend} palette={palette}
      />
    </div>
  );
}
