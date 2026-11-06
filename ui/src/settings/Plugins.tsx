// Plugins (plugin design §10): every plugin found, its state, and for a third-party one what
// approving it grants. Approve sends the permission hash shown, so a plugin that changed since the
// list loaded is refused (409 "changed") and the list reloads.
import { useEffect, useRef, useState } from 'preact/hooks';
import { ApiError, api, type PluginInfo, type PluginState, type PluginsResponse } from '../api';
import { dataVersion, useStore } from '../state';
import { SectionHead } from './parts';

export const STATE_LABELS: Record<PluginState, string> = {
  ready: 'On', needs_approval: 'Needs approval', changed: 'Changed since approved', disabled: 'Off in the config',
  shadow: 'Shadow', reader: 'Reader',
  conflict: 'Conflict', invalid: 'Invalid', incompatible: 'Incompatible',
};

/** Which buttons a plugin gets: approve when it waits on one, revoke whenever the store holds
 * one (a plugin turned off or changed since keeps its approval until revoked). */
export function actions(p: PluginInfo): { approve: boolean; revoke: boolean } {
  if (p.first_party) return { approve: false, revoke: false };
  return { approve: (p.state === 'needs_approval' || p.state === 'changed') && !!p.hash, revoke: p.approved };
}

/** Which side reads a first-party plugin's agent (P6 swap, SY-44.7.2): the plugin, with the
 * built-in Rust reader beside it as its shadow, or under the rollback the other way round;
 * `null` for any other plugin or state. */
export function roleLine(p: PluginInfo): string | null {
  if (!p.first_party) return null;
  if (p.state === 'reader') return `Reads this agent's sessions: its rows are shown and stored. The built-in Rust reader runs beside it as its shadow (unless plugins.${p.id}.shadow is false); plugins.${p.id}.reader: "rust" in config.json puts the Rust reader back.`;
  if (p.state === 'shadow') return `The built-in Rust reader reads this agent (plugins.${p.id}.reader is "rust"); this plugin runs beside it as its shadow, never shown.`;
  return null;
}

/** What a first-party plugin serves in place of the Rust reader beside it, when its
 * `capabilities_from_plugin` switch is on (SY-44.7.1); `null` when the Rust reader serves. */
export function servesLine(p: PluginInfo): string | null {
  if (!p.serves.length) return null;
  return `Serves ${p.serves.join(', ')} in place of the built-in Rust reader (capabilities_from_plugin), which answers when a call fails.`;
}

const pillClass = (s: PluginState) => (s === 'ready' || s === 'reader' ? 'idle' : s === 'needs_approval' || s === 'changed' ? 'waiting' : s === 'disabled' || s === 'shadow' ? 'unknown' : 'error');

export function Plugins() {
  const ver = useStore(dataVersion);
  const [data, setData] = useState<PluginsResponse | null>(null);
  // A failed load clears once a later load works; a refused approve or revoke stays until the
  // next one works.
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  // Opening the tab looks at the plugin folders again; a refresh on an engine change only reads
  // the list, and keeps an error from a refused approve or revoke showing.
  const load = (reload: boolean) => api.plugins(reload).then((r) => { setData(r); setLoadErr(null); }, (e: Error) => setLoadErr(e.message));
  const first = useRef(true);
  useEffect(() => { load(first.current); first.current = false; }, [ver]);

  const act = async (id: string, f: () => Promise<PluginsResponse>) => {
    setBusy(id);
    try {
      setData(await f());
      setErr(null);
    } catch (e) {
      setErr(e instanceof ApiError && e.status === 409 ? `${(e as Error).message}.` : (e as Error).message);
      await load(true);
    } finally {
      setBusy(null);
    }
  };

  return (
    <section class="panel sec" aria-labelledby="sec-plugins">
      <SectionHead id="sec-plugins" title="Plugins" same desc={<>Agents added as plugins. A third-party plugin stays off until you approve it: it can read your session transcripts and the other files listed, and run the program shown. It needs approval again when its folder or anything it asks for changes.{data?.folder && <> They go in <code>{data.folder}</code>.</>}</>} />
      <div class="sec-body">
        {(err ?? loadErr) && <div class="field-err" role="alert">{err ?? loadErr}</div>}
        {data?.runtime_error && <div class="muted">Plugins can't run here: {data.runtime_error}</div>}
        {!data ? <div class="pad faint">Loading…</div> : !data.plugins.length ? <div class="faint">No plugins installed.</div> : (
          <ul class="plugin-list" style="list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:14px">
            {data.plugins.map((p) => {
              const a = actions(p);
              return (
                <li key={`${p.id}:${p.dir}`} data-plugin={p.id} style="display:flex;flex-direction:column;gap:6px">
                  <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap">
                    <h3 style="margin:0">{p.name}</h3>
                    <span class="faint xsmall">{p.id}{p.version ? ` ${p.version}` : ''}{p.first_party ? ', bundled' : ''}</span>
                    <span class={`pill ${pillClass(p.state)}`}><span class="d" />{STATE_LABELS[p.state]}</span>
                    {p.restarts > 0 && <span class="faint xsmall">restarted {p.restarts}×</span>}
                  </div>
                  {p.message && <span class="muted xsmall">{p.message}</span>}
                  {roleLine(p) && <span class="muted xsmall">{roleLine(p)}</span>}
                  {servesLine(p) && <span class="muted xsmall">{servesLine(p)}</span>}
                  {!p.first_party && p.grants.length > 0 && (
                    <div class="xsmall">
                      <span class="faint">{p.state === 'needs_approval' || p.state === 'changed' ? 'Approving lets it:' : p.approved ? 'Approved to:' : 'Asks to:'}</span>
                      <ul style="margin:4px 0 0;padding-left:18px">{p.grants.map((g) => <li key={g}>{g}</li>)}</ul>
                    </div>
                  )}
                  <span class="faint xsmall">{p.dir}</span>
                  {(a.approve || a.revoke) && (
                    <div style="display:flex;gap:8px">
                      {a.approve && <button class="btn sm primary" aria-label={`Approve ${p.name}`} disabled={busy === p.id} onClick={() => act(p.id, () => api.approvePlugin(p.id, p.hash!))}>Approve</button>}
                      {a.revoke && <button class="btn sm" aria-label={`Revoke ${p.name}`} disabled={busy === p.id} onClick={() => act(p.id, () => api.revokePlugin(p.id))}>Revoke</button>}
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}
