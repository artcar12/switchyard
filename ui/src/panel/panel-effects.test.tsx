// @vitest-environment happy-dom
// The panel runs the skins' effects on the shared ticker (effects.ts) while the animation switch is
// on, and stops it when the switch goes off or the panel unmounts. The real Panel, fed by the dev
// mock transport (made-up sessions in every status, settings with animations on).
import { render } from 'preact';
import { afterAll, describe, expect, it, vi } from 'vitest';
import { panelStore, refreshSettings, saveSettings } from './data';
import { Panel } from './Panel';

const root = document.createElement('div');
document.body.appendChild(root);
afterAll(() => render(null, root));

const fxEls = () => [...root.querySelectorAll<HTMLElement>('[data-fx]')];
/** What the ticker has written: each effect element's inline opacity or transform. */
const shown = (els: HTMLElement[]) => els.map((e) => e.style.opacity || e.style.transform);
const setAnimations = (on: boolean) => {
  const d = panelStore.get();
  panelStore.set({ ...d, settings: { ...d.settings!, animations: on } });
};

describe('the panel’s effect ticker', () => {
  it('starts with the animation switch on, stops when it goes off, and stops when the panel unmounts', async () => {
    render(<Panel />, root);
    // The mock's settings say animations on (DJ Deck); its waiting and busy tiles have effects.
    await vi.waitFor(() => {
      expect(panelStore.get().settings?.animations).toBe(true);
      expect(fxEls().length).toBeGreaterThan(0);
    });
    expect(root.querySelector('.shell')!.getAttribute('data-anim')).toBe('on');
    expect(root.querySelector('.shell')!.getAttribute('data-steps')).toBe('on');
    let els = fxEls();
    // Running: every effect shows a value at once, and they step (the meters every 200 ms).
    expect(shown(els).every((v) => v !== '')).toBe(true);
    const first = shown(els).join();
    await vi.waitFor(() => expect(shown(fxEls()).join()).not.toBe(first), { timeout: 2000, interval: 50 });

    // Off: every value comes off at once and nothing steps any more.
    setAnimations(false);
    await vi.waitFor(() => expect(root.querySelector('.shell')!.getAttribute('data-anim')).toBe('off'));
    els = fxEls();
    expect(els.length).toBeGreaterThan(0);
    expect(shown(els).every((v) => v === '')).toBe(true);
    await new Promise((r) => setTimeout(r, 600));
    expect(shown(fxEls()).every((v) => v === '')).toBe(true);

    // On again, then unmount: the ticker takes its values off the elements it was stepping and
    // never writes to them again.
    setAnimations(true);
    await vi.waitFor(() => expect(shown(fxEls()).every((v) => v !== '')).toBe(true));
    els = fxEls();
    render(null, root);
    expect(root.querySelector('.shell')).toBeNull();
    expect(shown(els).every((v) => v === '')).toBe(true);
    await new Promise((r) => setTimeout(r, 600));
    expect(shown(els).every((v) => v === '')).toBe(true);
  });

  it('stops while the OS asks for reduced motion, followed live, with the switch still on', async () => {
    // A reduce-motion query the test turns on and off, telling its listeners as the OS would.
    let reduce = true;
    const listeners = new Set<() => void>();
    vi.stubGlobal('matchMedia', (q: string) => ({
      get matches() { return q.includes('reduce') && reduce; },
      addEventListener: (_: string, f: () => void) => listeners.add(f),
      removeEventListener: (_: string, f: () => void) => listeners.delete(f),
    }));
    try {
      setAnimations(true);
      render(<Panel />, root);
      await vi.waitFor(() => expect(fxEls().length).toBeGreaterThan(0));
      expect(root.querySelector('.shell')!.getAttribute('data-anim')).toBe('on');
      await new Promise((r) => setTimeout(r, 600));
      expect(shown(fxEls()).every((v) => v === '')).toBe(true);

      reduce = false;
      listeners.forEach((f) => f());
      await vi.waitFor(() => expect(shown(fxEls()).every((v) => v !== '')).toBe(true));
      expect(root.querySelector('.shell')!.getAttribute('data-steps')).toBe('on');

      reduce = true;
      listeners.forEach((f) => f());
      await vi.waitFor(() => expect(shown(fxEls()).every((v) => v === '')).toBe(true));
      await new Promise((r) => setTimeout(r, 600));
      expect(shown(fxEls()).every((v) => v === '')).toBe(true);
      expect(root.querySelector('.shell')!.getAttribute('data-steps')).toBe('off');
    } finally {
      render(null, root);
      vi.unstubAllGlobals();
    }
    expect(listeners.size).toBe(0); // the panel stopped following the query
  });

  it('puts each skin’s glow layers (will-change) on elements it renders', async () => {
    // Every will-change rule in a skin's file, with its .shell[data-steps="on"] scope.
    const files = import.meta.glob<string>('./skins/*.css', { query: '?raw', import: 'default', eager: true });
    setAnimations(true);
    render(<Panel />, root);
    try {
      // The mock's settings have landed (saveSettings needs them).
      await refreshSettings();
      for (const [path, text] of Object.entries(files)) {
        const sels = [...text.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{[^{}]*will-change[^{}]*\}/g)]
          .map((m) => m[1].trim());
        if (sels.length === 0) continue;
        const skin = path.replace(/^\.\/skins\/|\.css$/g, '');
        await saveSettings({ skin: skin as Parameters<typeof saveSettings>[0]['skin'] });
        render(<Panel />, root);
        await vi.waitFor(() => expect(root.querySelector('.shell')!.getAttribute('data-skin')).toBe(skin));
        // The mock has a tile in every status, so each glow that steps is on screen.
        for (const sel of sels) expect(root.querySelectorAll(sel).length, `${skin}: ${sel}`).toBeGreaterThan(0);
      }
    } finally {
      render(null, root);
    }
  });
});
