import { describe, expect, it } from 'vitest';
import { menuPlacement } from './Strip';

/** The menu's top edge (from the window's top) when it is as tall as allowed. */
const top = (viewH: number, p: { bottom: number; maxHeight: number }) => viewH - p.bottom - p.maxHeight;

describe('the look menu placement', () => {
  it('opens up from the button with the room above it', () => {
    // 560 px panel, button 40 px from the bottom.
    expect(menuPlacement(560, 520)).toEqual({ bottom: 44, maxHeight: 512 });
    expect(top(560, menuPlacement(560, 520))).toBe(4);
  });

  it('stays inside the window when the strip leaves little room above the button', () => {
    // 280 x 240 window at 150%: the strip wrapped to three rows, the button 60 px from the top.
    for (const btnTop of [60, 20, 0, -10]) {
      const p = menuPlacement(240, btnTop);
      expect(top(240, p), `button at ${btnTop}`).toBeGreaterThanOrEqual(4);
      expect(p.bottom).toBeGreaterThanOrEqual(4);
      expect(p.maxHeight).toBe(120);
    }
  });

  it('fits a window shorter than the minimum, scrolling inside it', () => {
    const p = menuPlacement(100, 50);
    expect(p).toEqual({ bottom: 4, maxHeight: 92 });
    expect(top(100, p)).toBe(4);
  });
});
