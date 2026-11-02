// @vitest-environment happy-dom
// The Plugins tab against the dev mock (two made-up plugins, one approved, one waiting): what each
// shows, and approve and revoke moving a plugin between them.
import { render } from 'preact';
import { afterAll, describe, expect, it, vi } from 'vitest';
import type { PluginInfo } from '../api';
import { actions, Plugins } from './Plugins';

const root = document.createElement('div');
document.body.appendChild(root);
afterAll(() => render(null, root));

const item = (id: string) => root.querySelector<HTMLElement>(`[data-plugin="${id}"]`)!;
const button = (id: string, label: string) => [...item(id).querySelectorAll('button')].find((b) => b.textContent === label);

const info = (o: Partial<PluginInfo>): PluginInfo => ({
  id: 'p', name: 'P', version: null, tag: null, color: null, first_party: false, dir: '/p', state: 'ready', message: null,
  hash: 'h', grants: [], schemes: [], restarts: 0, ...o,
});

describe('the Plugins tab', () => {
  it('offers approve only to a plugin waiting on one, and revoke only to an approved one', () => {
    expect(actions(info({ state: 'needs_approval' }))).toEqual({ approve: true, revoke: false });
    expect(actions(info({ state: 'changed' }))).toEqual({ approve: true, revoke: false });
    expect(actions(info({ state: 'ready' }))).toEqual({ approve: false, revoke: true });
    expect(actions(info({ state: 'conflict' }))).toEqual({ approve: false, revoke: false });
    expect(actions(info({ state: 'needs_approval', hash: null }))).toEqual({ approve: false, revoke: false });
    expect(actions(info({ state: 'ready', first_party: true }))).toEqual({ approve: false, revoke: false });
  });

  it('lists each plugin with its state and grants, and approve and revoke change them', async () => {
    render(<Plugins />, root);
    await vi.waitFor(() => expect(item('teapot')).toBeTruthy());
    expect(item('kettle').textContent).toContain('On');
    expect(item('teapot').textContent).toContain('Needs approval');
    expect(item('teapot').textContent).toContain('Approving lets it:');
    expect(item('teapot').textContent).toContain('reads under: /agent-data');
    expect(button('kettle', 'Approve')).toBeUndefined();

    button('teapot', 'Approve')!.click();
    await vi.waitFor(() => expect(item('teapot').textContent).toContain('Approved to:'));
    expect(button('teapot', 'Revoke')).toBeTruthy();

    button('kettle', 'Revoke')!.click();
    await vi.waitFor(() => expect(item('kettle').textContent).toContain('Needs approval'));
  });
});
