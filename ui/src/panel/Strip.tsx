// The bottom control strip (session-tiles Controls.swift ControlDeck; drawn per skin as in the S3
// spike's strip.css): SHOW ALL, PINNED and DORMANT switches, the STATUS knob, the STANDBY slider,
// Switchyard's ANIM switch and the SKIN button with its menu (skin, tile size, text size and font).
//
// The skin menu is HTML, not a native popup. S3 found that a native GTK popup opened from inside a
// WebKit signal handler never returns (nested main loop) and lands about 26 x 60 px off on GNOME's
// decorated windows; an HTML menu has neither problem, needs no IPC or menu permission, opens in the
// same place on macOS and Linux, and works in the non-activating Mac panel without it becoming key.
import type { ComponentChildren } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import type { Settings } from '../api';
import { FONTS, TEXT_SIZES, TILE_SIZES, type Look } from './appearance';
import {
  clampStop, clickKnob, KNOB, KNOB_LABEL, STANDBY_STOPS, standbyLabel, standbyLive, TAG_COLOURS_NOTE, TAG_COUNTED, tagKinds, turnKnob,
  type Filter, type LegendEntry,
} from './model';
import { SKINS } from './skins';

interface Props {
  filter: Filter;
  setFilter: (p: Partial<Filter>) => void;
  hidden: number;
  dormant: number;
  look: Look;
  /** Saves a change to the look (skin, tile size, text size, font); it shows at once. */
  setLook: (patch: Partial<Settings>) => void;
  animations: boolean;
  setAnimations: (on: boolean) => void;
  /** Every tag the panel gives out, marked by whether a tile shows it (model.ts tagLegend), and
   *  the skin's colours they index. */
  legend: LegendEntry[];
  palette: string[];
}

function Control({ caption, value, dim, wide, children }: {
  caption: string; value: string; dim?: boolean; wide?: boolean; children: ComponentChildren;
}) {
  return (
    <div class={`c${dim ? ' dim' : ''}${wide ? ' wide' : ''}`}>
      <div class="w">{children}</div>
      <span class="lab">{caption}</span>
      <span class="val">{value}</span>
    </div>
  );
}

function Sw({ on, label, onToggle }: { on: boolean; label: string; onToggle: () => void }) {
  return <button class={`sw${on ? ' on' : ''}`} role="switch" aria-checked={on} aria-label={label} onClick={onToggle} />;
}

/** Whole steps from wheel motion (session-tiles PointerSurface). A mouse notch (lines, or a big
 *  pixel jump) is one step; trackpad pixels add up, 16 px a step.
 *
 *  Direction. macOS: +1 for finger or wheel up whatever the natural-scrolling setting, as in
 *  session-tiles; WebKit reports that setting as `webkitDirectionInvertedFromDevice` (AppKit's
 *  isDirectionInvertedFromDevice). Linux (WebKitGTK) has no such property and neither GTK nor the
 *  page can read the setting, so there the knob and slider go the way a list would scroll: wheel up
 *  turns them up; with natural scrolling on (GNOME's touchpad default) a finger moving down does. */
function useWheelSteps(step: (n: number) => void) {
  const acc = useRef(0);
  return (e: WheelEvent) => {
    e.preventDefault();
    let d = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? -e.deltaY : e.deltaX;
    if ((e as WheelEvent & { webkitDirectionInvertedFromDevice?: boolean }).webkitDirectionInvertedFromDevice) d = -d;
    acc.current += e.deltaMode !== 0 || Math.abs(d) >= 40 ? Math.sign(d) : d / 16;
    let n = 0;
    while (acc.current >= 1) { acc.current -= 1; n += 1; }
    while (acc.current <= -1) { acc.current += 1; n -= 1; }
    if (n) step(n);
  };
}

/** Rotary knob, four detents over 270°: click turns one detent (Alt/Option back), scroll or drag
 *  up/right turns clockwise. */
function KnobControl({ filter, setFilter, disabled }: Pick<Props, 'filter' | 'setFilter'> & { disabled: boolean }) {
  const i = KNOB.indexOf(filter.status);
  const angle = (k: number) => -135 + (270 * k) / (KNOB.length - 1);
  const drag = useRef<{ x: number; y: number; start: number; moved: boolean } | null>(null);
  // Disabled (SHOW ALL decides): the button takes no focus or clicks; this covers the rest.
  const turn = (p: Partial<Filter>) => { if (!disabled) setFilter(p); };
  const wheel = useWheelSteps((n) => turn({ status: turnKnob(filter.status, n) }));
  return (
    <button
      class="knob" role="slider" aria-label="Status filter" disabled={disabled} aria-valuemin={0} aria-valuemax={KNOB.length - 1}
      aria-valuenow={i} aria-valuetext={KNOB_LABEL[filter.status]}
      onPointerDown={(e) => {
        drag.current = { x: e.clientX, y: e.clientY, start: i, moved: false };
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (!d) return;
        const dx = e.clientX - d.x, dy = e.clientY - d.y;
        if (!d.moved && Math.hypot(dx, dy) < 3) return;
        d.moved = true;
        const steps = Math.trunc((dx - dy) / 14);
        const next = KNOB[Math.min(Math.max(d.start + steps, 0), KNOB.length - 1)];
        if (next !== filter.status) turn({ status: next });
      }}
      onPointerUp={(e) => {
        const d = drag.current;
        drag.current = null;
        if (d && !d.moved) turn({ status: clickKnob(filter.status, e.altKey) });
      }}
      onPointerCancel={() => { drag.current = null; }}
      onKeyDown={(e) => {
        const n = e.key === 'ArrowUp' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowDown' || e.key === 'ArrowLeft' ? -1 : 0;
        if (n) { e.preventDefault(); turn({ status: turnKnob(filter.status, n) }); }
      }}
      onWheel={wheel}
    >
      {KNOB.map((_, k) => <i key={k} class={k === i ? 'on' : ''} style={{ transform: `rotate(${angle(k)}deg)` }} />)}
      <span class="cap" />
      <span class="ptr" style={{ transform: `rotate(${angle(i)}deg)` }} />
    </button>
  );
}

/** Horizontal fader snapping to the standby stops. */
function Fader({ filter, setFilter, disabled }: Pick<Props, 'filter' | 'setFilter'> & { disabled: boolean }) {
  const n = STANDBY_STOPS.length;
  const i = clampStop(filter.standbyStop);
  const pct = (k: number) => (100 * k) / (n - 1);
  const set = (k: number) => { if (!disabled && k !== filter.standbyStop) setFilter({ standbyStop: clampStop(k) }); };
  const at = (e: PointerEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const inset = 5, span = Math.max(r.width - 2 * inset, 1);
    set(Math.round(((e.clientX - r.left - inset) / span) * (n - 1)));
  };
  const dragging = useRef(false);
  const wheel = useWheelSteps((s) => set(clampStop(i + s)));
  return (
    <div
      class="sl" role="slider" tabIndex={disabled ? -1 : 0} aria-disabled={disabled} aria-label="Show idle and dormant sessions for"
      aria-valuemin={0} aria-valuemax={n - 1} aria-valuenow={i} aria-valuetext={standbyLabel(i)}
      onPointerDown={(e) => {
        if (disabled) return;
        dragging.current = true; (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); at(e); }}
      onPointerMove={(e) => { if (dragging.current) at(e); }}
      onPointerUp={() => { dragging.current = false; }}
      onPointerCancel={() => { dragging.current = false; }}
      onKeyDown={(e) => {
        const s = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -1 : 0;
        if (s) { e.preventDefault(); set(clampStop(i + s)); }
      }}
      onWheel={(e) => { if (!disabled) wheel(e); }}
    >
      <span class="tr" />
      <span class="fi" style={{ width: `calc((100% - 10px) * ${pct(i) / 100})` }} />
      <span class="th" style={{ left: `calc((100% - 10px) * ${pct(i) / 100})` }} />
      <span class="tk">{STANDBY_STOPS.map((_, k) => <i key={k} class={k <= i ? 'on' : ''} style={{ left: `calc(5px + (100% - 10px) * ${pct(k) / 100})` }} />)}</span>
    </div>
  );
}

const PALETTE = 'M12 3a9 9 0 0 0 0 18c1.1 0 1.8-.8 1.8-1.7 0-.5-.2-.8-.5-1.2-.3-.3-.5-.7-.5-1.2 0-1 .8-1.7 1.8-1.7H17a4 4 0 0 0 4-4C21 6.6 17 3 12 3zM6 12a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0zM8.5 7.5a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0zM13 7.5a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0zM15.5 11a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0z';

/** Where the look menu goes: up from the button's top edge (`gap` above it), scrolling inside a
 *  `maxHeight` that keeps its top `margin` inside the window. When there's less than `min` above the
 *  button (a short window, a strip wrapped to several rows by large text), it moves down over the
 *  button to get that much, still never past the top. Lengths in px; `bottom` from the window's bottom. */
export function menuPlacement(viewH: number, btnTop: number, { gap = 4, margin = 4, min = 120 } = {}) {
  let bottom = viewH - btnTop + gap;
  let maxHeight = viewH - bottom - margin;
  if (maxHeight < min) {
    maxHeight = Math.max(0, Math.min(min, viewH - 2 * margin));
    bottom = Math.max(margin, viewH - margin - maxHeight);
    maxHeight = Math.min(maxHeight, viewH - bottom - margin);
  }
  return { bottom, maxHeight };
}

/** The look menu's `right` (from the window's right edge): right edges aligned with the button, then
 *  moved so the whole menu, `menuW` wide, is at least `margin` inside both edges (SKIN can wrap to
 *  the strip's left in a narrow panel). `maxWidth` keeps a menu wider than the window inside it. */
export function menuHorizontal(viewW: number, btnRight: number, menuW: number, margin = 4) {
  const maxWidth = Math.max(0, viewW - 2 * margin);
  const w = Math.min(menuW, maxWidth);
  const right = Math.min(Math.max(margin, viewW - btnRight), viewW - margin - w);
  return { right: Math.max(margin, right), maxWidth };
}

/** The width a vertical scrollbar takes from the menu's content (classic scrollbars, as on Linux; 0
 *  for overlay ones): offsetWidth less clientWidth, the menu having no border. WebKit snaps
 *  offsetWidth to the fractional position and rounds clientWidth, so 2 px or less is no scrollbar. */
export function scrollbarGutter(offsetWidth: number, clientWidth: number): number {
  const d = Math.round(offsetWidth - clientWidth);
  return d <= 2 ? 0 : d;
}

/** How much the menu widens for its scrollbar, so the scrollbar doesn't narrow (and with overflow-x
 *  hidden, clip) the content: the scrollbar's width, but only as far as `maxWidth` allows. `natural`
 *  is the menu's own width with neither the widening nor the cap applied, so the answer depends on
 *  neither. The menu gets it as a min-width of natural + gutter. */
export const menuGutter = (natural: number, scrollbar: number, maxWidth: number) =>
  Math.max(0, Math.min(scrollbar, Math.floor(maxWidth - natural)));

/** The menu's width as it would be laid out with no inline min-width or max-width (max-content,
 *  panel.css' min-width), whatever was applied last; read with those two cleared for the moment. */
function naturalWidth(m: HTMLElement): number {
  const { minWidth, maxWidth } = m.style;
  m.style.minWidth = '';
  m.style.maxWidth = 'none';
  const w = m.getBoundingClientRect().width;
  m.style.minWidth = minWidth;
  m.style.maxWidth = maxWidth;
  return w;
}

/** `minWidth` 0: none set inline (panel.css' 140 px applies). */
type MenuPos = { right: number; maxWidth: number; bottom: number; maxHeight: number; minWidth: number };
const samePos = (a: MenuPos, b: MenuPos) =>
  a.right === b.right && a.maxWidth === b.maxWidth && a.bottom === b.bottom && a.maxHeight === b.maxHeight && a.minWidth === b.minWidth;

/** One radio item in the look menu: a row in a list, or a cell in a row of short choices. */
function Choice({ on, label, name, font, onPick }: { on: boolean; label: string; name?: string; font?: string; onPick: () => void }) {
  return (
    <button role="menuitemradio" aria-checked={on} aria-label={name} title={name} onClick={onPick}
      style={font ? { fontFamily: `${font}, var(--font)` } : undefined}>
      <span class="ck" aria-hidden="true">{on ? '✓' : ''}</span>{label}
    </button>
  );
}

/** A strip button's drop-up (the look menu, the tag legend). It opens upward from the button (the
 *  strip is at the bottom of the panel), right edges aligned, and is placed again after every
 *  render while open, since a pick can move the button (another skin's strip, larger strip text
 *  that wraps it), and whenever it changes size itself (a font finishing loading, a scrollbar
 *  appearing). Escape (focus back to the button), a click elsewhere, the window losing focus or
 *  resizing closes it. */
function useDropUp() {
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<MenuPos>({ right: 8, maxWidth: 400, bottom: 60, maxHeight: 400, minWidth: 0 });

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (!menu.current?.contains(e.target as Node) && !btn.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') { setOpen(false); btn.current?.focus(); } };
    const close = () => setOpen(false);
    document.addEventListener('pointerdown', away, true);
    document.addEventListener('keydown', key);
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    return () => {
      document.removeEventListener('pointerdown', away, true);
      document.removeEventListener('keydown', key);
      window.removeEventListener('blur', close);
      window.removeEventListener('resize', close);
    };
  }, [open]);

  const measure = (): MenuPos => {
    const r = btn.current!.getBoundingClientRect();
    // The menu's own width once it's shown (0 before): it is measured, then placed, before paint.
    const m = menu.current;
    // Its width is max-content (panel.css), so it doesn't depend on where it was placed.
    const natural = m ? naturalWidth(m) : 0;
    const gutter = m ? menuGutter(natural, scrollbarGutter(m.offsetWidth, m.clientWidth), Math.max(0, window.innerWidth - 8)) : 0;
    return {
      ...menuHorizontal(window.innerWidth, r.right, natural + gutter), ...menuPlacement(window.innerHeight, r.top),
      minWidth: gutter ? Math.ceil(natural + gutter) : 0,
    };
  };
  const place = () => {
    if (!btn.current) return;
    const p = measure();
    setPos((old) => (samePos(old, p) ? old : p));
  };
  useLayoutEffect(() => { if (open) place(); });
  useEffect(() => {
    if (!open || !menu.current || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => place());
    ro.observe(menu.current);
    return () => ro.disconnect();
  }, [open]);
  const toggle = () => {
    setPos(measure());
    setOpen((o) => !o);
  };
  const style = {
    right: `${pos.right}px`, bottom: `${pos.bottom}px`, maxWidth: `${pos.maxWidth}px`, maxHeight: `${pos.maxHeight}px`,
    minWidth: pos.minWidth ? `${pos.minWidth}px` : undefined,
  };
  /** Focus moved elsewhere in the page (a screen reader, another control): close. A null target
   *  means the window or nothing took it: the blur and pointerdown handlers cover those. */
  const onFocusOut = (e: FocusEvent) => {
    const to = e.relatedTarget as Node | null;
    if (to && !menu.current?.contains(to) && !btn.current?.contains(to)) setOpen(false);
  };
  return { open, setOpen, btn, menu, toggle, style, onFocusOut };
}

/** The palette button and its drop-up menu: the skin, the tile size (SY-27), the text size (SY-28)
 *  and the font (SY-29), each font's name drawn in it. A pick applies at once and the menu stays
 *  open, so the next choice can be tried against the tiles; Escape, a click elsewhere or Tab closes
 *  it. */
function LookButton({ look, setLook }: Pick<Props, 'look' | 'setLook'>) {
  const { open, setOpen, btn, menu, toggle, style, onFocusOut } = useDropUp();
  useEffect(() => {
    if (open) menu.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
  }, [open]);
  const pick = (patch: Partial<Settings>) => {
    const k = Object.keys(patch) as (keyof Settings)[];
    if (k.some((key) => patch[key] !== (look as Partial<Settings>)[key])) setLook(patch);
  };

  return (
    <>
      <button ref={btn} class="skin" aria-label="Panel look" aria-haspopup="menu" aria-expanded={open}
        title="Change the panel's skin, tile size, text size and font" onClick={toggle}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path fill-rule="evenodd" d={PALETTE} /></svg>
      </button>
      {open && (
        <div ref={menu} class="skin-menu" role="menu" aria-label="Panel look" style={style}
          // overflow-x is hidden, but focus() on a clipped item can still scroll it sideways.
          onScroll={(e) => { const m = e.currentTarget as HTMLElement; if (m.scrollLeft) m.scrollLeft = 0; }}
          onKeyDown={(e) => {
            // Tab leaves the menu (menu button pattern): it closes and focus moves on as usual.
            if (e.key === 'Tab') { setOpen(false); return; }
            const items = [...(menu.current?.querySelectorAll<HTMLElement>('[role=menuitemradio]') ?? [])];
            const k = items.indexOf(document.activeElement as HTMLElement);
            const d = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1 : 0;
            if (d && items.length) { e.preventDefault(); items[(k + d + items.length) % items.length].focus(); }
          }}
          onFocusOut={onFocusOut}
        >
          <div role="group" aria-label="Skin" class="mg">
            <span class="mh" aria-hidden="true">Skin</span>
            {SKINS.map((s) => <Choice key={s.id} on={s.id === look.skin} label={s.name} onPick={() => pick({ skin: s.id })} />)}
          </div>
          <div role="group" aria-label="Tile size" class="mg">
            <span class="mh" aria-hidden="true">Tile size</span>
            <div class="row">
              {TILE_SIZES.map((t) => (
                <Choice key={t.id} on={t.id === look.tile_size} label={t.short} name={`${t.name} tiles`} onPick={() => pick({ tile_size: t.id })} />
              ))}
            </div>
          </div>
          <div role="group" aria-label="Text size" class="mg">
            <span class="mh" aria-hidden="true">Text size</span>
            <div class="row">
              {TEXT_SIZES.map((n) => (
                <Choice key={n} on={n === look.text_size} label={`${n}%`} name={`Text ${n}%`} onPick={() => pick({ text_size: n })} />
              ))}
            </div>
          </div>
          <div role="group" aria-label="Font" class="mg">
            <span class="mh" aria-hidden="true">Font</span>
            {FONTS.map((f) => (
              <Choice key={f.id} on={f.id === look.font} label={f.name} font={f.family ?? 'var(--skin-font)'} onPick={() => pick({ font: f.id })} />
            ))}
          </div>
        </div>
      )}
    </>
  );
}

const TAG = 'M3 3h8.6l9.4 9.4-8.6 8.6L3 11.6zM7.5 6a1.5 1.5 0 1 0 0 3a1.5 1.5 0 1 0 0-3z';

/** The tag button and its legend (SY-23): every source tag the panel gives out, drawn as the tiles
 *  draw it, with what it stands for, those on no tile right now marked so; under them what each
 *  kind of tag means and when it shows. The strip has the button only while there are tags. */
function TagsButton({ legend, palette }: Pick<Props, 'legend' | 'palette'>) {
  const { open, btn, menu, toggle, style, onFocusOut } = useDropUp();
  useEffect(() => { if (open) menu.current?.focus(); }, [open]);
  const kinds = new Set(legend.map((e) => e.tag.kind));
  return (
    <>
      <button ref={btn} class="skin tags" aria-label="What the tags mean" aria-haspopup="dialog" aria-expanded={open}
        title="What the tags on the tiles mean" onClick={toggle}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path fill-rule="evenodd" d={TAG} /></svg>
      </button>
      {open && (
        <div ref={menu} class="skin-menu tag-legend" role="dialog" aria-label="Source tags" tabIndex={-1} style={style}
          onFocusOut={onFocusOut}>
          <div class="mg">
            <span class="mh">Source tags</span>
            <ul class="lg">
              {legend.map((e) => (
                <li key={`${e.tag.kind}:${e.tag.provider}:${e.tag.source}`} class={e.onTile ? undefined : 'off'}>
                  <span class="tag" style={{ '--tc': palette[e.tag.slot % palette.length] }}>{e.tag.text}</span>
                  <span class="lt">
                    <b>{e.name}</b><span>{e.detail}</span>
                    {!e.onTile && <i>Not on a tile right now: only hidden or dormant sessions have it.</i>}
                  </span>
                </li>
              ))}
            </ul>
          </div>
          <div class="mg">
            <span class="mh">Kinds of tag</span>
            <dl class="kinds">
              {tagKinds().map((k) => (
                <div key={`${k.kind}:${k.title}`} class={kinds.has(k.kind) ? '' : 'off'}><dt>{k.title}</dt><dd>{k.text}</dd></div>
              ))}
            </dl>
            <p class="note">{TAG_COUNTED} {TAG_COLOURS_NOTE}</p>
          </div>
        </div>
      )}
    </>
  );
}

export function Strip(p: Props) {
  const f = p.filter;
  const skinName = SKINS.find((s) => s.id === p.look.skin)?.short ?? p.look.skin.toUpperCase();
  return (
    <footer class="strip" aria-label="Panel controls">
      <Control caption="SHOW ALL" value={f.showAll ? 'ON' : p.hidden > 0 ? `${p.hidden} HIDDEN` : 'OFF'}>
        <Sw on={f.showAll} label="Show all sessions" onToggle={() => p.setFilter({ showAll: !f.showAll })} />
      </Control>
      <Control caption="PINNED" value={f.showPinned ? 'SHOW' : 'HIDE'}>
        <Sw on={f.showPinned} label="Show pinned tiles" onToggle={() => p.setFilter({ showPinned: !f.showPinned })} />
      </Control>
      <Control caption="DORMANT" value={f.showDormant ? 'ON' : p.dormant > 0 ? `${p.dormant} HIDDEN` : 'OFF'}>
        <Sw on={f.showDormant} label="Show dormant sessions" onToggle={() => p.setFilter({ showDormant: !f.showDormant })} />
      </Control>
      <Control caption="STATUS" value={KNOB_LABEL[f.status]} dim={f.showAll}>
        <KnobControl filter={f} setFilter={p.setFilter} disabled={f.showAll} />
      </Control>
      <Control caption="STANDBY" value={`≤ ${standbyLabel(f.standbyStop)}`} dim={!standbyLive(f)} wide>
        <Fader filter={f} setFilter={p.setFilter} disabled={!standbyLive(f)} />
      </Control>
      <Control caption="ANIM" value={p.animations ? 'ON' : 'OFF'}>
        <Sw on={p.animations} label="Skin animations" onToggle={() => p.setAnimations(!p.animations)} />
      </Control>
      {p.legend.length > 0 && (
        <Control caption="TAGS" value={String(p.legend.length)}>
          <TagsButton legend={p.legend} palette={p.palette} />
        </Control>
      )}
      <Control caption="SKIN" value={skinName}>
        <LookButton look={p.look} setLook={p.setLook} />
      </Control>
    </footer>
  );
}
