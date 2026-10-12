import { describe, expect, it } from 'vitest';
import { menuGutter, menuHorizontal, menuPlacement, scrollbarGutter } from './Strip';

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

/** The menu's left and right edges (from the window's left) for a placement. */
const edges = (viewW: number, menuW: number, p: { right: number; maxWidth: number }) => {
  const w = Math.min(menuW, p.maxWidth);
  return { left: viewW - p.right - w, right: viewW - p.right };
};

describe('the look menu, across', () => {
  it('lines its right edge up with the button when there is room', () => {
    // 360 px panel, SKIN at the strip's right end.
    expect(menuHorizontal(360, 352, 200)).toEqual({ right: 8, maxWidth: 352 });
  });

  it('stays inside the window when SKIN wrapped to the strip’s left in a narrow panel', () => {
    // 280–325 px panel, DJ Deck at 100%: SKIN on row 2 at the left, its right edge near x = 50.
    for (const viewW of [280, 300, 325]) {
      for (const btnRight of [50, 10, 0]) {
        const p = menuHorizontal(viewW, btnRight, 200);
        const e = edges(viewW, 200, p);
        expect(e.left, `${viewW} / ${btnRight}`).toBeGreaterThanOrEqual(4);
        expect(e.right).toBeLessThanOrEqual(viewW - 4);
      }
    }
    expect(edges(280, 200, menuHorizontal(280, 50, 200)).left).toBe(4);
  });

  it('keeps the right margin when the button sits past the right edge', () => {
    expect(menuHorizontal(360, 400, 200).right).toBe(4);
  });

  it('caps a menu wider than the window at the window less both margins', () => {
    const p = menuHorizontal(150, 50, 200);
    expect(p).toEqual({ right: 4, maxWidth: 142 });
    expect(edges(150, 200, p)).toEqual({ left: 4, right: 146 });
  });

  it('places by the button alone before the menu has been measured', () => {
    expect(menuHorizontal(300, 50, 0).right).toBe(250);
  });
});

describe('the look menu’s scrollbar gutter', () => {
  it('is the width a classic scrollbar takes, and nothing for overlay scrollbars', () => {
    expect(scrollbarGutter(215, 200)).toBe(15);
    expect(scrollbarGutter(200, 200)).toBe(0);
    expect(scrollbarGutter(199, 200)).toBe(0);
  });

  it('ignores WebKit’s rounding of offsetWidth against clientWidth', () => {
    for (const d of [0.4, 1, 1.6, 2]) expect(scrollbarGutter(200 + d, 200), String(d)).toBe(0);
    expect(scrollbarGutter(203, 200)).toBe(3);
  });

  it('widens the menu by the scrollbar only as far as the window allows', () => {
    expect(menuGutter(200, 15, 352)).toBe(15);
    expect(menuGutter(200, 0, 352)).toBe(0);
    // At the cap there is no room to widen into.
    expect(menuGutter(272, 15, 272)).toBe(0);
    expect(menuGutter(265, 15, 272)).toBe(7);
  });

  it('follows the menu’s natural width as it grows into the cap while open', () => {
    // 280 x 240 window (cap 272), classic 15 px scrollbar: opened at 100%, then 150% picked.
    // The natural width is read with the widening and the cap cleared, so the gutter held from the
    // first placement doesn't carry over.
    const cap = 272, sb = 15;
    const at100 = menuGutter(200, sb, cap);
    expect(at100).toBe(15);
    expect(menuGutter(300, sb, cap)).toBe(0);
    expect(menuGutter(262, sb, cap)).toBe(10);
  });
});
