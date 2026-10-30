// The panel's tag legend as it hands it to the dashboard (SY-23). The panel works out its tags from
// data the dashboard doesn't load (dormant and pinned sessions under the panel's own filters), and a
// tag's colour depends on every value counted, so the dashboard's guide reads what the panel last
// reported rather than working it out again. Both windows are pages of the same origin and share
// localStorage, as the theme and the strip's filters do; the dashboard follows changes through the
// `storage` event.
//
// The report carries when it was made. The panel writes it when the legend changes and again every
// LEGEND_HEARTBEAT_MS while it runs (one small localStorage write, nothing fetched), so a report
// older than LEGEND_STALE_MS means the panel isn't running or stopped updating: the dashboard says
// so. Nothing here can tell this app launch from an earlier one; a report from an earlier run is
// older than the cutoff unless the app restarted within it, and then the new panel replaces it on
// its first render with data.
import { describeTag, sourceTags, tagLegend, type LegendEntry, type SourceTag, type TagKind } from './model';

export const LEGEND_KEY = 'switchyard.panel.legend';
export const LEGEND_HEARTBEAT_MS = 2 * 60_000;
export const LEGEND_STALE_MS = 10 * 60_000;

/** What the panel reports: when (epoch ms), the skin's colours ("r g b") the tags' slots index,
 *  and every tag it counts, marked by whether a tile shows it. */
export interface PublishedLegend {
  at: number;
  palette: string[];
  entries: { tag: SourceTag; onTile: boolean }[];
}

const KINDS: TagKind[] = ['instance', 'account', 'provider'];

const isTag = (g: unknown): g is SourceTag => {
  if (!g || typeof g !== 'object') return false;
  const t = g as Record<string, unknown>;
  return typeof t.text === 'string' && Number.isInteger(t.slot) && (t.slot as number) >= 0
    && KINDS.includes(t.kind as TagKind) && typeof t.source === 'string' && typeof t.provider === 'string'
    && Array.isArray(t.seenIn) && t.seenIn.every((s) => typeof s === 'string');
};

const isEntry = (e: unknown) => {
  if (!e || typeof e !== 'object') return false;
  const o = e as Record<string, unknown>;
  return isTag(o.tag) && typeof o.onTile === 'boolean';
};

/** A report read back; null when there is none or it doesn't parse. */
export function parseLegend(raw: string | null | undefined): PublishedLegend | null {
  if (!raw) return null;
  try {
    const v = JSON.parse(raw);
    if (!v || typeof v !== 'object' || !Number.isFinite(v.at) || !Array.isArray(v.palette) || !Array.isArray(v.entries)) return null;
    if (!v.palette.length || !v.palette.every((c: unknown) => typeof c === 'string' && /^\d{1,3} \d{1,3} \d{1,3}$/.test(c))) return null;
    if (!v.entries.every(isEntry)) return null;
    const entries = (v.entries as PublishedLegend['entries']).map((e) => ({ tag: e.tag, onTile: e.onTile }));
    return { at: v.at, palette: v.palette, entries };
  } catch {
    return null;
  }
}

/** The report for a legend, made at `at`. */
export const legendReport = (legend: LegendEntry[], palette: string[], at: number): PublishedLegend =>
  ({ at, palette, entries: legend.map((e) => ({ tag: e.tag, onTile: e.onTile })) });

let lastBody: string | null = null;
let lastAt = 0;

const bodyOf = (r: PublishedLegend) => JSON.stringify({ palette: r.palette, entries: r.entries });

function write(r: PublishedLegend) {
  lastBody = bodyOf(r);
  lastAt = r.at;
  try { localStorage.setItem(LEGEND_KEY, JSON.stringify(r)); } catch { /* blocked: the guide falls back to the live sessions */ }
}

/** Writes the panel's legend when it changed, or when the last write is a heartbeat old. */
export function publishLegend(r: PublishedLegend) {
  if (bodyOf(r) !== lastBody || r.at - lastAt >= LEGEND_HEARTBEAT_MS) write(r);
}

/** The heartbeat: the last legend again, stamped `now`, so the dashboard can tell the panel runs. */
export function touchLegend(now: number) {
  if (lastBody !== null) write({ ...JSON.parse(lastBody), at: now });
}

export function readLegend(): PublishedLegend | null {
  try { return parseLegend(localStorage.getItem(LEGEND_KEY)); } catch { return null; }
}

/** The dashboard's tag guide. With a report from the panel: its tags and colours, made `at`, stale
 *  when older than LEGEND_STALE_MS. Without one (storage blocked, the panel never ran in this
 *  browser): the tags the live sessions alone get, in the saved skin's colours (`palette`), all
 *  counted as on a tile; dormant and pinned sessions can add tags on the panel that this misses. */
export function guideLegend(
  published: PublishedLegend | null, live: Parameters<typeof sourceTags>[0], palette: string[], now: number,
): { entries: LegendEntry[]; palette: string[]; fromPanel: boolean; at: number | null; stale: boolean } {
  if (published) {
    const entries = [...published.entries].sort((a, b) => a.tag.slot - b.tag.slot)
      .map((e) => ({ tag: e.tag, ...describeTag(e.tag), onTile: e.onTile }));
    return { entries, palette: published.palette, fromPanel: true, at: published.at, stale: Math.abs(now - published.at) > LEGEND_STALE_MS };
  }
  const tags = [...sourceTags(live).values()];
  return { entries: tagLegend(tags, tags.map((t) => ({ tags: t }))), palette, fromPanel: false, at: null, stale: false };
}

// ---- the dashboard's tag chips

/** WCAG 2 relative luminance of an "r g b" colour (0-255 sRGB). */
export function luminance(rgb: string): number {
  const [r, g, b] = rgb.trim().split(/\s+/).map((v) => {
    const c = Number(v) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG 2 contrast ratio between two "r g b" colours. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** The text colour for a chip filled with a tag colour: black or white, whichever reads better.
 *  One of the two always gets at least 4.58:1, so this holds for any skin's palette. */
export const chipInk = (rgb: string): string => (contrast(rgb, '0 0 0') >= contrast(rgb, '255 255 255') ? '0 0 0' : '255 255 255');
