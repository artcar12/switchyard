// The panel's tag legend as it hands it to the dashboard (SY-23). The panel works out its tags from
// data the dashboard doesn't load (dormant and offline tiles under the panel's own filters), and a
// tag's colour depends on every value shown, so the dashboard's guide reads what the panel last
// showed rather than working it out again. Both windows are pages of the same origin and share
// localStorage; the dashboard follows changes through the `storage` event.
import { sourceTags, tagLegend, type LegendEntry, type SourceTag, type TagKind } from './model';

export const LEGEND_KEY = 'switchyard.panel.legend';

/** What the panel shows: its tags, each once, and the skin's colours ("r g b") they index. */
export interface PublishedLegend {
  palette: string[];
  tags: SourceTag[];
}

const KINDS: TagKind[] = ['instance', 'account', 'provider'];

const isTag = (g: unknown): g is SourceTag => {
  if (!g || typeof g !== 'object') return false;
  const t = g as Record<string, unknown>;
  return typeof t.text === 'string' && Number.isInteger(t.slot) && (t.slot as number) >= 0
    && KINDS.includes(t.kind as TagKind) && typeof t.source === 'string'
    && Array.isArray(t.seenIn) && t.seenIn.every((s) => typeof s === 'string');
};

/** A published legend read back; null when there is none or it doesn't parse. */
export function parseLegend(raw: string | null | undefined): PublishedLegend | null {
  if (!raw) return null;
  try {
    const v = JSON.parse(raw);
    if (!v || typeof v !== 'object' || !Array.isArray(v.palette) || !Array.isArray(v.tags)) return null;
    if (!v.palette.length || !v.palette.every((c: unknown) => typeof c === 'string' && /^\d{1,3} \d{1,3} \d{1,3}$/.test(c))) return null;
    if (!v.tags.every(isTag)) return null;
    return { palette: v.palette, tags: v.tags };
  } catch {
    return null;
  }
}

let last: string | null = null;

/** The panel's legend, written only when it changed. Storage blocked: the dashboard's guide falls
 *  back to the live sessions. */
export function publishLegend(l: PublishedLegend) {
  const v = JSON.stringify(l);
  if (v === last) return;
  last = v;
  try { localStorage.setItem(LEGEND_KEY, v); } catch { /* blocked */ }
}

export function readLegend(): PublishedLegend | null {
  try { return parseLegend(localStorage.getItem(LEGEND_KEY)); } catch { return null; }
}

/** The dashboard's tag guide: what the panel last showed, or, when it hasn't said (storage blocked,
 *  the panel never ran in this browser), the tags the live sessions alone would get, in the saved
 *  skin's colours; dormant and offline tiles can add tags on the panel that this fallback misses. */
export function guideLegend(
  published: PublishedLegend | null, live: Parameters<typeof sourceTags>[0], palette: string[],
): { entries: LegendEntry[]; palette: string[]; fromPanel: boolean } {
  if (published) return { entries: tagLegend([{ tags: published.tags }]), palette: published.palette, fromPanel: true };
  const tiles = [...sourceTags(live).values()].map((tags) => ({ tags }));
  return { entries: tagLegend(tiles), palette, fromPanel: false };
}
