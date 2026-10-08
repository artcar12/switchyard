// Contrast pass (3:1 on every screen). Paste into the browser console, or run
// it through a devtools/automation "evaluate", on each screen in light and dark. It walks every
// visible element that renders its own text, works out the colour behind it through its ancestors
// (alpha-composited, with opacity), and returns the pairs below the threshold.
// Colours go through a canvas so oklch() and color-mix() resolve the way the browser paints them.
(function contrastPass(threshold = 3) {
  const cv = document.createElement('canvas');
  cv.width = cv.height = 1;
  const cx = cv.getContext('2d', { willReadFrequently: true });
  const rgba = (css) => {
    cx.clearRect(0, 0, 1, 1);
    cx.fillStyle = '#000';
    cx.fillStyle = css;
    cx.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = cx.getImageData(0, 0, 1, 1).data;
    return [r, g, b, a / 255];
  };
  const over = (top, under) => {
    const a = top[3];
    return [0, 1, 2].map((i) => top[i] * a + under[i] * (1 - a)).concat(1);
  };
  const lum = ([r, g, b]) => {
    const f = (c) => { c /= 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
  };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

  function background(el) {
    const chain = [];
    for (let e = el; e; e = e.parentElement) chain.push(e);
    let bg = rgba(getComputedStyle(document.body).backgroundColor);
    if (bg[3] === 0) bg = rgba(getComputedStyle(document.documentElement).backgroundColor);
    if (bg[3] === 0) bg = [255, 255, 255, 1];
    for (const e of chain.reverse()) {
      const c = rgba(getComputedStyle(e).backgroundColor);
      if (c[3] > 0) bg = over(c, bg);
    }
    return bg;
  }
  function opacity(el) {
    let o = 1;
    for (let e = el; e; e = e.parentElement) o *= Number(getComputedStyle(e).opacity);
    return o;
  }

  const fails = [];
  let checked = 0;
  for (const el of document.querySelectorAll('body *')) {
    const own = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    if (!own) continue;
    const cs = getComputedStyle(el);
    if (cs.visibility === 'hidden' || cs.display === 'none') continue;
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height) continue;
    if (el.closest('[aria-hidden="true"], .sr-only')) continue;
    if (el.closest('button:disabled')) continue; // WCAG exempts inactive controls
    const bg = background(el);
    const fg = over([...rgba(cs.color).slice(0, 3), rgba(cs.color)[3] * opacity(el)], bg);
    const cr = ratio(fg, bg);
    checked++;
    if (cr < threshold) {
      fails.push({ ratio: Math.round(cr * 100) / 100, text: el.textContent.trim().slice(0, 40), cls: el.className && String(el.className).slice(0, 40), tag: el.tagName.toLowerCase(), color: cs.color, bg: `rgb(${bg.slice(0, 3).map(Math.round)})` });
    }
  }
  return { theme: getComputedStyle(document.documentElement).colorScheme, path: location.hash || '/', checked, fails: fails.sort((a, b) => a.ratio - b.ratio).slice(0, 30) };
})();
