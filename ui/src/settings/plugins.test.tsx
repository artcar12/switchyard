// @vitest-environment happy-dom
// The Plugins tab against the dev mock (two made-up plugins, one approved, one waiting): what each
// shows, and approve and revoke moving a plugin between them.
import { render } from 'preact';
import { afterAll, describe, expect, it, vi } from 'vitest';
import type { PluginInfo } from '../api';
import { dataVersion } from '../state';
import { actions, Plugins, roleLine, servesLine } from './Plugins';

const root = document.createElement('div');
document.body.appendChild(root);
afterAll(() => render(null, root));

const item = (id: string) => root.querySelector<HTMLElement>(`[data-plugin="${id}"]`)!;
const button = (id: string, label: string) => [...item(id).querySelectorAll('button')].find((b) => b.textContent === label);

const info = (o: Partial<PluginInfo>): PluginInfo => ({
  id: 'p', name: 'P', version: null, tag: null, color: null, first_party: false, dir: '/p', state: 'ready', message: null,
  hash: 'h', grants: [], schemes: [], restarts: 0, approved: false, serves: [], ...o,
});

describe('the Plugins tab', () => {
  it('offers approve only to a plugin waiting on one, and revoke only to an approved one', () => {
    expect(actions(info({ state: 'needs_approval' }))).toEqual({ approve: true, revoke: false });
    expect(actions(info({ state: 'changed' }))).toEqual({ approve: true, revoke: false });
    expect(actions(info({ state: 'ready', approved: true }))).toEqual({ approve: false, revoke: true });
    expect(actions(info({ state: 'disabled', approved: true }))).toEqual({ approve: false, revoke: true });
    expect(actions(info({ state: 'changed', approved: true }))).toEqual({ approve: true, revoke: true });
    expect(actions(info({ state: 'conflict' }))).toEqual({ approve: false, revoke: false });
    expect(actions(info({ state: 'needs_approval', hash: null }))).toEqual({ approve: false, revoke: false });
    expect(actions(info({ state: 'ready', first_party: true, approved: true }))).toEqual({ approve: false, revoke: false });
  });

  it('says what a first-party plugin serves in place of its Rust reader, only when it does', () => {
    expect(servesLine(info({ first_party: true, state: 'reader' }))).toBeNull();
    expect(servesLine(info({ first_party: true, state: 'reader', serves: ['prose', 'resume'] })))
      .toBe('Serves prose, resume in place of the built-in Rust reader (capabilities_from_plugin), which answers when a call fails.');
  });

  it('says which side reads a first-party agent', () => {
    expect(roleLine(info({ id: 'agy', first_party: true, state: 'reader' })))
      .toBe('Reads this agent\'s sessions: its rows are shown and stored. The built-in Rust reader runs beside it as its shadow (unless plugins.agy.shadow is false); plugins.agy.reader: "rust" in config.json puts the Rust reader back.');
    expect(roleLine(info({ id: 'agy', first_party: true, state: 'shadow' })))
      .toBe('The built-in Rust reader reads this agent (plugins.agy.reader is "rust"); this plugin runs beside it as its shadow, never shown.');
    expect(roleLine(info({ first_party: true, state: 'disabled' }))).toBeNull();
    expect(roleLine(info({ state: 'ready' }))).toBeNull();
  });

  it('lists each plugin with its state and grants, and approve and revoke change them', async () => {
    render(<Plugins />, root);
    await vi.waitFor(() => expect(item('teapot')).toBeTruthy());
    expect(item('kettle').textContent).toContain('On');
    expect(item('teapot').textContent).toContain('Needs approval');
    expect(item('teapot').textContent).toContain('Approving lets it:');
    expect(item('kettle').textContent).toContain('Approved to:');
    expect(item('teapot').textContent).toContain('reads your session transcripts and every other file under: /agent-data');
    expect(button('kettle', 'Approve')).toBeUndefined();

    button('teapot', 'Approve')!.click();
    await vi.waitFor(() => expect(item('teapot').textContent).toContain('Approved to:'));
    expect(button('teapot', 'Revoke')).toBeTruthy();

    button('kettle', 'Revoke')!.click();
    await vi.waitFor(() => expect(item('kettle').textContent).toContain('Needs approval'));
  });

  it('says so when the plugin changed between showing it and Approve, and keeps saying it', async () => {
    (window as unknown as { __mock: { changePlugin(id: string): string } }).__mock.changePlugin('kettle');
    button('kettle', 'Approve')!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="alert"]')?.textContent).toContain('changed since it was shown'));
    // The list reloaded with the new hash, and the message is still there.
    await new Promise((r) => setTimeout(r, 50));
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('changed since it was shown');
    expect(button('kettle', 'Approve')?.getAttribute('aria-label')).toBe('Approve Kettle');
    // An engine change refreshes the list without clearing it either.
    dataVersion.set((n) => n + 1);
    await new Promise((r) => setTimeout(r, 50));
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('changed since it was shown');
  });
});
