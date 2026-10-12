import { describe, expect, it } from 'vitest';
import type { SessionRow } from '../api';
import { guideLegend, parseLegend, type PublishedLegend } from './legend';
import type { SourceTag } from './model';

const tag = (over: Partial<SourceTag>): SourceTag => ({ text: 'D', slot: 0, kind: 'instance', source: 'Claude', seenIn: [], ...over });
const PALETTE = ['1 2 3', '4 5 6'];

const row = (id: string, over: Partial<SessionRow>) =>
  ({ id, instance: null, account_id: null, provider: 'claude_code', ...over }) as Pick<SessionRow, 'id' | 'instance' | 'account_id' | 'provider'>;

describe('published legend', () => {
  const good: PublishedLegend = {
    palette: PALETTE,
    tags: [tag({}), tag({ text: 'AB', slot: 2, kind: 'account', source: 'ab12', seenIn: ['Claude'] })],
  };

  it('reads back what the panel wrote', () => {
    expect(parseLegend(JSON.stringify(good))).toEqual(good);
  });

  it('refuses anything malformed', () => {
    for (const bad of [null, '', '{', '[]', '{"palette":[],"tags":[]}', '{"palette":["red"],"tags":[]}',
      JSON.stringify({ ...good, tags: [{ text: 'D', slot: 0 }] }),
      JSON.stringify({ ...good, tags: [tag({ kind: 'other' as SourceTag['kind'] })] }),
      JSON.stringify({ ...good, tags: [tag({ slot: -1 })] })]) {
      expect(parseLegend(bad)).toBeNull();
    }
  });
});

describe('dashboard tag guide', () => {
  it('shows what the panel published, in the panel\'s colours', () => {
    const g = guideLegend({ palette: PALETTE, tags: [tag({ text: 'P', slot: 1, source: 'Claude-personal' }), tag({})] }, [], ['9 9 9']);
    expect(g.fromPanel).toBe(true);
    expect(g.palette).toEqual(PALETTE);
    expect(g.entries.map((e) => e.tag.text)).toEqual(['D', 'P']);
  });

  it('falls back to the live sessions\' tags in the saved skin\'s colours', () => {
    const live = [row('a', { instance: 'Claude', account_id: 'ab12' }), row('b', { instance: 'Claude-personal', account_id: 'cd34' }),
      row('c', { provider: 'agy' })];
    const g = guideLegend(null, live, ['9 9 9']);
    expect(g.fromPanel).toBe(false);
    expect(g.palette).toEqual(['9 9 9']);
    expect(g.entries.map((e) => [e.tag.text, e.name])).toEqual([
      ['D', 'Claude desktop instance “Claude”'], ['P', 'Claude desktop instance “Claude-personal”'],
      ['AB', 'Claude account ab12'], ['CD', 'Claude account cd34'], ['AGY', 'agy'],
    ]);
  });
});
