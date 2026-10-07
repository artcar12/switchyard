// Spike S1: 5 fake tiles in the DJ Deck or Starship skin (or both, or a blank page).
// Mode comes from window.__S1 (injected by the Rust side from S1_SKIN / S1_STILL), else ?skin=... in the URL.
'use strict';

const cfg = Object.assign({ skin: 'djdeck', still: false, opts: '' },
  Object.fromEntries(new URLSearchParams(location.search)), window.__S1 || {});
if (cfg.still === 'true' || cfg.still === '1') cfg.still = true;
// Experiments: 'nochase' drops the LED chase; 'steps' uses step-end keyframes for it (WebKit runs those on
// the main thread, see REPORT); the default is a near-discrete linear ramp, which the compositor runs.
const opt = (o) => String(cfg.opts).split(/[ ,]+/).includes(o);

const t0 = Date.now();
const min = 60e3;
// Two waiting (strobe/alarm), two busy (level meter / LED chase), one idle: every looping effect is on screen.
const TILES = [
  { status: 'waiting', why: 'permission', name: 'Port reader.py to Rust', project: 'switchyard', tags: [], since: t0 - 3 * min },
  { status: 'waiting', why: 'question', name: 'Review the spike report and approve plan changes', project: 'claude-dash', tags: ['P'], since: t0 - 12 * min },
  { status: 'busy', name: 'Refactor owner resolution', project: 'ccsession', tags: [], since: t0 - 7 * min },
  { status: 'busy', name: 'Write fixtures for worktree folding', project: 'switchyard', tags: ['AC'], since: t0 - 64 * min },
  { status: 'idle', name: 'Tidy the README', project: 'session-tiles', tags: [], since: t0 - 185 * min },
];

const DJ = { waiting: '255 45 85', idle: '255 164 27', busy: '30 167 255' };
const DJ_LEVEL = { waiting: .95, busy: .85, idle: .72 };
const DJ_TAGS = ['79 240 224', '255 111 207', '168 255 96', '255 228 92', '255 255 255'];
const SS = { waiting: '255 59 48', idle: '255 176 0', busy: '57 197 255' };
const SS_TAGS = ['95 227 255', '255 106 213', '107 240 154', '255 224 102', '255 255 255'];
const LM_REST = [.6, .85, .5, .7], LM_PERIOD = [.23, .31, .19, .27];

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const clock = (since) => { const m = Math.max(0, Math.floor((Date.now() - since) / min)); return `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`; };
const tagSlot = (t) => [...t].reduce((a, c) => a + c.charCodeAt(0), 0);
const blink = (low, period) => `blink b${low} ` + `" style="--p:${period}s" data-cycle="${2 * period}`;

function djDeck(tiles) {
  const n = (s) => tiles.filter((t) => t.status === s).length;
  const ctr = (label, count, c, strobe) =>
    `<div class="ctr${count ? ' on' : ''}" style="--c:${c}"><span class="led${strobe && count ? ` ${blink(25, .4)}` : ''}"></span>${label} ${count}</div>`;
  const pad = (t, i) => {
    const c = DJ[t.status], lv = DJ_LEVEL[t.status];
    const tags = t.tags.map((g) => `<span class="tag" style="--tc:${DJ_TAGS[tagSlot(g) % DJ_TAGS.length]}">${esc(g)}</span>`).join('');
    const meter = t.status === 'busy'
      ? `<span class="lm">${LM_REST.map((r, k) => `<i style="--rest:${r};--p:${LM_PERIOD[k]}s" data-cycle="${2 * LM_PERIOD[k]}"></i>`).join('')}</span>` : '';
    return `<div class="pad" data-i="${i}" style="--c:${c};--lv:${lv}">
      <div class="l glow"></div>
      <div class="l back${t.status === 'waiting' ? ` ${blink(55, .5)}` : ''}"></div>
      <div class="l hot"></div><div class="l rim"></div>
      <div class="t name">${esc(t.name)}</div>
      <div class="t fill"></div>
      ${t.status === 'waiting' ? `<div class="t why">${esc((t.why || 'waiting').toUpperCase())}</div>` : ''}
      <div class="t foot"><span class="proj">${esc(t.project.toUpperCase())}</span>${tags}<span class="sp"></span>${meter}<span class="clock" data-since="${t.since}">${clock(t.since)}</span></div>
    </div>`;
  };
  return `<section class="panel dj">
    <div class="hdr" data-tauri-drag-region><span class="title" data-tauri-drag-region>SESSION DECK</span><span class="sp" data-tauri-drag-region></span>
      ${ctr('CUE', n('waiting'), DJ.waiting, true)}${ctr('IDLE', n('idle'), DJ.idle)}${ctr('LIVE', n('busy'), DJ.busy)}</div>
    <div class="grid">${tiles.map(pad).join('')}</div></section>`;
}

function starship(tiles) {
  const waiting = tiles.filter((t) => t.status === 'waiting').length;
  const station = (t, i) => {
    const c = SS[t.status], alarm = t.status === 'waiting';
    const tags = t.tags.map((g) => `<span class="tag" style="--tc:${SS_TAGS[tagSlot(g) % SS_TAGS.length]}">${esc(g)}</span>`).join('');
    let status;
    if (alarm) status = `<span class="status ${blink(25, .5)}">⚠ ${esc((t.why || 'awaiting orders').toUpperCase())}</span>`;
    else if (t.status === 'busy') status = `<span class="eng"><span class="status">ENGAGED</span>${opt('nochase') ? '' : `<span class="chase${opt('steps') ? ' steps' : ''}">${
      Array.from({ length: 10 }, (_, k) => `<i data-cycle="1" data-step="${k * .1}"></i>`).join('')}</span>`}</span>`;
    else status = `<span class="status dim">STANDBY</span>`;
    return `<div class="st" data-i="${i}" style="--c:${c}">
      <div class="l glow"><div class="base"></div></div>
      <div class="l edge${alarm ? ` ${blink(30, .4)}` : ''}"></div>
      <div class="l inner"></div>
      <div class="t r1"><span class="led${alarm ? ` ${blink(15, .4)}` : ''}"></span><span class="name">${esc(t.name)}</span></div>
      <div class="t r2"><span class="sector">SECTOR ${esc(t.project.toUpperCase())}</span><span class="sp"></span><span class="tplus">T+<span data-since="${t.since}">${clock(t.since)}</span></span></div>
      <div class="t r3">${status}<span class="sp"></span>${tags}</div>
    </div>`;
  };
  return `<section class="panel ss">
    <div class="hdr" data-tauri-drag-region>
      <div class="hrow" data-tauri-drag-region><span class="a">◢ SESSION CONTROL</span><span class="b">// ${tiles.length} ONLINE</span><span class="sp" data-tauri-drag-region></span>
      ${waiting ? `<span class="alert ${blink(20, .5)}">▲ RED ALERT · ${waiting} WAITING</span>` : '<span class="ok">● ALL SYSTEMS NOMINAL</span>'}</div>
      <div class="ruler" data-tauri-drag-region></div></div>
    <div class="grid">${tiles.map(station).join('')}</div></section>`;
}

const root = document.getElementById('root');
function render() {
  const s = cfg.skin;
  root.className = cfg.still ? 'still' : '';
  root.innerHTML = s === 'blank' ? '<section class="panel blank" data-tauri-drag-region></section>'
    : s === 'starship' ? starship(TILES)
    : s === 'both' ? djDeck(TILES) + starship(TILES)
    : djDeck(TILES);
  // Phase-align every loop to the wall clock (LayerClock.alignedBeginTime), so all blinkers stay in sync.
  const now = Date.now() / 1000;
  for (const el of root.querySelectorAll('[data-cycle]')) {
    const cycle = +el.dataset.cycle, step = +(el.dataset.step || 0);
    el.style.animationDelay = `${-(now % cycle) + step}s`;
  }
}
render();

// Clock readouts: the Swift panel re-evaluates every 5 s (TimelineView .periodic by 5); same here, text only when it changes.
setInterval(() => {
  for (const el of root.querySelectorAll('[data-since]')) {
    const v = clock(+el.dataset.since);
    if (el.textContent !== v) el.textContent = v;
  }
}, 5000);

// ---- spike instrumentation: report to the Rust log (stdout) ----
function report(msg) {
  try { window.__TAURI_INTERNALS__.invoke('s1_log', { msg }); } catch (_) { console.log(msg); }
}
setTimeout(() => report(`ui: skin=${cfg.skin} still=${!!cfg.still} opts=${cfg.opts} animations=${document.getAnimations().length} ` +
  `visibility=${document.visibilityState} hasFocus=${document.hasFocus()} dpr=${devicePixelRatio} size=${innerWidth}x${innerHeight} ua="${navigator.userAgent}"`), 3000);
// Are the loops actually running (not paused or throttled)? playState plus currentTime advancing over 1 s.
setTimeout(() => {
  const a = document.getAnimations(), t = a.map((x) => x.currentTime);
  setTimeout(() => {
    const states = {}; a.forEach((x) => { states[x.playState] = (states[x.playState] || 0) + 1; });
    const adv = a.filter((x, i) => x.currentTime - t[i] > 900).length;
    report(`ui: animations ${JSON.stringify(states)}, ${adv}/${a.length} advanced >0.9 s in 1 s`);
  }, 1000);
}, 8000);
document.addEventListener('visibilitychange', () => report(`ui: visibility=${document.visibilityState}`));
root.addEventListener('click', (e) => {
  const tile = e.target.closest('[data-i]');
  report(`ui: click ${tile ? `tile ${tile.dataset.i}` : 'background'} hasFocus=${document.hasFocus()}`);
});
// Keys (only when the panel is key): s = next skin, q = quit.
const ORDER = ['djdeck', 'starship', 'both', 'blank'];
document.addEventListener('keydown', (e) => {
  if (e.key === 's') { cfg.skin = ORDER[(ORDER.indexOf(cfg.skin) + 1) % ORDER.length]; render(); report(`ui: skin -> ${cfg.skin}`); }
  if (e.key === 'q') { try { window.__TAURI_INTERNALS__.invoke('s1_quit'); } catch (_) {} }
});
