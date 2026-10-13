// @vitest-environment happy-dom
// The panel runs the skins' effects on the shared ticker (effects.ts) while the animation switch is
// on, and stops it when the switch goes off or the panel unmounts. The real Panel, fed by the dev
// mock transport (made-up sessions in every status, settings with animations on).
import { render } from 'preact';
import { afterAll, describe, expect, it, vi } from 'vitest';
import { panelStore } from './data';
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
});
