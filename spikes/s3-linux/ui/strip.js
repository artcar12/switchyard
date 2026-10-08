// S3 spike: session-tiles' bottom control strip under the S1 tiles, and its skin button.
// The skin button asks the app for a NATIVE popup menu (the thing to test on Wayland) through the
// document title, like the probe: "S3MENU <seq> <skin> <x> <y>", x/y = the button's bottom-left in
// CSS px. No IPC permission is needed. The app answers a choice with window.__s3SetSkin(id).
'use strict';
(function () {
  const strip = document.getElementById('strip'), root = document.getElementById('root');
  const TITLE = document.title;
  const NAMES = { djdeck: 'DJ DECK', starship: 'STARSHIP', both: 'BOTH (S1 TEST)' };
  const PALETTE = '<svg viewBox="0 0 24 24" aria-hidden="true"><path fill-rule="evenodd" d="M12 3a9 9 0 0 0 0 18c1.1 0 1.8-.8 1.8-1.7 ' +
    '0-.5-.2-.8-.5-1.2-.3-.3-.5-.7-.5-1.2 0-1 .8-1.7 1.8-1.7H17a4 4 0 0 0 4-4C21 6.6 17 3 12 3zM6 12a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0z' +
    'M8.5 7.5a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0zM13 7.5a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0zM15.5 11a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0z"/></svg>';
  const sw = (lab, val, on, attr = '') => `<div class="c"><div class="w"><span class="sw${on ? ' on' : ''}" data-sw ${attr}></span></div>` +
    `<span class="lab">${lab}</span><span class="val">${val}</span></div>`;
  strip.innerHTML =
    sw('SHOW ALL', 'OFF', false) + sw('PINNED', 'SHOW', true) + sw('DORMANT', '24 HIDDEN', false) +
    '<div class="c"><div class="w"><span class="knob"><i></i><i></i><i></i><i></i></span></div><span class="lab">STATUS</span><span class="val">ANY</span></div>' +
    '<div class="c"><div class="w sl"><span class="tr"></span><span class="fi"></span><span class="th"></span><span class="tk"></span></div>' +
    '<span class="lab">STANDBY</span><span class="val">≤ 3d</span></div>' +
    sw('ANIM', cfg.still ? 'OFF' : 'ON', !cfg.still, 'data-anim-sw') +
    `<div class="c"><div class="w"><span class="skin" data-skin-menu title="Skin">${PALETTE}</span></div>` +
    '<span class="lab">SKIN</span><span class="val" data-skin-name></span></div>';
  // Pinned and dormant are the spec's filters; here those switches only flip. ANIM is real: off is
  // S1's still mode (every CSS animation stopped), the same state as the "static" CPU row.
  strip.addEventListener('click', (e) => {
    const s = e.target.closest('[data-sw]');
    if (!s) return;
    s.classList.toggle('on');
    if (s.hasAttribute('data-anim-sw')) {
      cfg.still = !s.classList.contains('on');
      s.closest('.c').querySelector('.val').textContent = cfg.still ? 'OFF' : 'ON';
      render(); drawEdges(); report(`ui: animation ${cfg.still ? 'off' : 'on'} (switch)`);
    }
  });

  function sync() {
    strip.className = cfg.skin === 'starship' ? 'ss' : 'dj';
    strip.querySelector('[data-skin-name]').textContent = NAMES[cfg.skin] || cfg.skin.toUpperCase();
  }
  sync();
  new MutationObserver(sync).observe(root, { childList: true });

  // seq starts from the clock, so a reloaded page never repeats a number the app has already seen.
  let seq = Date.now() % 1e9, restore = 0;
  strip.querySelector('[data-skin-menu]').addEventListener('click', (e) => {
    const r = e.currentTarget.getBoundingClientRect();
    document.title = `S3MENU ${++seq} ${cfg.skin === 'both' ? 'djdeck' : cfg.skin} ${Math.round(r.left)} ${Math.round(r.bottom + 2)}`;
    clearTimeout(restore);
    restore = setTimeout(() => { document.title = TITLE; }, 400);
  });

  window.__s3SetSkin = (id) => {
    if (id === cfg.skin) return;
    cfg.skin = id; render(); drawEdges(); report(`ui: skin -> ${cfg.skin} (menu)`);
  };
})();
