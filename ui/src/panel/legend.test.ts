import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SessionRow } from '../api';
import {
  chipInk, contrast, guideLegend, LEGEND_HEARTBEAT_MS, LEGEND_KEY, LEGEND_STALE_MS, legendReport, luminance, parseLegend,
  publishLegend, touchLegend, type PublishedLegend,
} from './legend';
import { describeTag, type SourceTag } from './model';
import { SKINS } from './skins';

const tag = (over: Partial<SourceTag>): SourceTag =>
  ({ text: 'D', slot: 0, kind: 'instance', source: 'Claude', provider: 'claude_code', seenIn: [], ...over });
const PALETTE = ['1 2 3', '4 5 6'];
const AT = Date.UTC(2026, 9, 12, 14, 2, 0);

type TagRow = Pick<SessionRow, 'id' | 'instance' | 'account_id' | 'provider' | 'instance_tag' | 'account_tag'>;
const row = (id: string, over: Partial<SessionRow>) =>
  ({ id, instance: null, account_id: null, provider: 'claude_code', instance_tag: null, account_tag: null, ...over }) as TagRow;

const good: PublishedLegend = {
  at: AT,
  palette: PALETTE,
  entries: [
    { tag: tag({ text: 'P', slot: 1, source: 'Claude-personal' }), onTile: false },
    { tag: tag({}), onTile: true },
  ],
};

describe('published legend', () => {
  it('reads back what the panel wrote', () => {
    expect(parseLegend(JSON.stringify(good))).toEqual(good);
  });

  it('refuses anything malformed', () => {
    for (const bad of [null, '', '{', '[]', '{"at":1,"palette":[],"entries":[]}', '{"at":1,"palette":["red"],"entries":[]}',
      JSON.stringify({ ...good, at: undefined }),
      JSON.stringify({ ...good, entries: [{ tag: tag({}) }] }),
      JSON.stringify({ ...good, entries: [{ tag: { text: 'D', slot: 0 }, onTile: true }] }),
      JSON.stringify({ ...good, entries: [{ tag: tag({ kind: 'other' as SourceTag['kind'] }), onTile: true }] }),
      JSON.stringify({ ...good, entries: [{ tag: tag({ slot: -1 }), onTile: true }] })]) {
      expect(parseLegend(bad)).toBeNull();
    }
  });
});

describe('publishing', () => {
  const store = new Map<string, string>();
  const ls = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => { store.set(k, v); } };
  afterEach(() => vi.unstubAllGlobals());

  it('writes on a change and on the heartbeat, stamped with the time', () => {
    vi.stubGlobal('localStorage', ls);
    const legend = good.entries.map((e) => ({ ...e, ...describeTag(e.tag) }));
    const writes = () => parseLegend(store.get(LEGEND_KEY))?.at;
    publishLegend(legendReport(legend, PALETTE, AT));
    expect(writes()).toBe(AT);
    // Unchanged and within the heartbeat: not written again.
    publishLegend(legendReport(legend, PALETTE, AT + 1000));
    expect(writes()).toBe(AT);
    publishLegend(legendReport(legend, PALETTE, AT + LEGEND_HEARTBEAT_MS));
    expect(writes()).toBe(AT + LEGEND_HEARTBEAT_MS);
    touchLegend(AT + 2 * LEGEND_HEARTBEAT_MS);
    expect(parseLegend(store.get(LEGEND_KEY))).toEqual({ ...good, at: AT + 2 * LEGEND_HEARTBEAT_MS });
    // A change is written at once.
    publishLegend(legendReport(legend.slice(1), PALETTE, AT + 2 * LEGEND_HEARTBEAT_MS + 1));
    expect(parseLegend(store.get(LEGEND_KEY))?.entries).toHaveLength(1);
  });
});

describe('dashboard tag guide', () => {
  it('shows what the panel reported, in its colours and slot order, with its time', () => {
    const g = guideLegend(good, [], ['9 9 9'], AT + 60_000);
    expect(g).toMatchObject({ fromPanel: true, at: AT, stale: false, palette: PALETTE });
    expect(g.entries.map((e) => [e.tag.text, e.onTile])).toEqual([['D', true], ['P', false]]);
    expect(g.entries[1].name).toBe('Claude desktop instance “Claude-personal”');
  });

  it('calls a report older than the cutoff stale', () => {
    expect(guideLegend(good, [], PALETTE, AT + LEGEND_STALE_MS).stale).toBe(false);
    expect(guideLegend(good, [], PALETTE, AT + LEGEND_STALE_MS + 1).stale).toBe(true);
  });

  it('falls back to the live sessions\' tags in the given (saved skin\'s) colours', () => {
    const live = [row('a', { instance: 'Claude', instance_tag: 'D', account_id: 'ab12', account_tag: 'AB' }),
      row('b', { instance: 'Claude-personal', instance_tag: 'P', account_id: 'cd34', account_tag: 'CD' }), row('c', { provider: 'agy' })];
    const g = guideLegend(null, live, ['9 9 9'], AT);
    expect(g).toMatchObject({ fromPanel: false, at: null, stale: false, palette: ['9 9 9'] });
    expect(g.entries.map((e) => [e.tag.text, e.name, e.onTile])).toEqual([
      ['D', 'Claude desktop instance “Claude”', true], ['P', 'Claude desktop instance “Claude-personal”', true],
      ['AB', 'Claude account ab12', true], ['CD', 'Claude account cd34', true], ['AGY', 'agy', true], ['CC', 'Claude Code', true],
    ]);
    expect(guideLegend(null, [row('a', {})], PALETTE, AT).entries).toEqual([]);
  });
});

describe('dashboard tag chips', () => {
  it('measures contrast as WCAG 2 does', () => {
    expect(luminance('0 0 0')).toBe(0);
    expect(luminance('255 255 255')).toBeCloseTo(1, 6);
    expect(contrast('0 0 0', '255 255 255')).toBeCloseTo(21, 6);
    expect(contrast('255 255 255', '0 0 0')).toBeCloseTo(21, 6);
    expect(contrast('118 118 118', '255 255 255')).toBeCloseTo(4.54, 2);
  });

  it('letters every skin’s tag colours legibly: at least 4.5:1 on the filled chip', () => {
    for (const d of SKINS) {
      expect(d.tags.length, d.id).toBeGreaterThan(0);
      for (const tc of d.tags) {
        const ink = chipInk(tc);
        expect(['0 0 0', '255 255 255'], `${d.id} ${tc}`).toContain(ink);
        expect(contrast(tc, ink), `${d.id} ${tc}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it('picks white on dark colours and black on light ones', () => {
    expect(chipInk('22 24 26')).toBe('255 255 255');
    expect(chipInk('255 228 92')).toBe('0 0 0');
  });
});
