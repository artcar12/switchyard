// Settings (spec §2): three tabs, Appearance, Live status and Plugins, deep-linkable as #settings/<tab>.
// Everything else (classification rules, summary templates and provider paths, tag definitions)
// lives in the hand-edited config file; the backend reloads it on change and sends `changed`.
// Desktop: a left index of tabs with an unsaved dot each. Phone: the root lists the tabs.
import { useEffect } from 'preact/hooks';
import type { Settings as SettingsT } from '../api';
import { href } from '../router';
import { dataVersion, useStore } from '../state';
import { Appearance, APPEARANCE_KEYS } from '../settings/Appearance';
import { LIVE_KEYS, LiveStatus } from '../settings/LiveStatus';
import { Plugins } from '../settings/Plugins';
import { changedKeys, isDirty, loadSettings, openConfigFile, settingsStore } from '../settings/store';

const SECTIONS: [string, string][] = [['appearance', 'Appearance'], ['live', 'Live status'], ['plugins', 'Plugins']];
/** Which settings keys each tab edits (for its unsaved dot). */
const TAB_KEYS: Record<string, (keyof SettingsT)[]> = { appearance: [...APPEARANCE_KEYS], live: LIVE_KEYS, plugins: [] };

function ConfigNote() {
  return (
    <div class="settings-note" style="display:flex;flex-direction:column;gap:6px;align-items:flex-start">
      <span class="faint xsmall">Classification, summaries and tags live in the config file.</span>
      <button class="btn sm" onClick={() => openConfigFile()}>Open config file</button>
    </div>
  );
}

export function Settings({ section }: { section: string }) {
  const cur = SECTIONS.find(([k]) => k === section)?.[0] || '';
  const tab = cur || 'appearance';
  const ver = useStore(dataVersion);
  const st = useStore(settingsStore);
  const changed = changedKeys(st);
  const dirty = new Set(Object.entries(TAB_KEYS).filter(([, ks]) => ks.some((k) => changed.includes(k))).map(([t]) => t));

  useEffect(() => { loadSettings(); }, [ver]);
  useEffect(() => {
    const guard = (e: BeforeUnloadEvent) => {
      if (isDirty(settingsStore.get())) { e.preventDefault(); e.returnValue = ''; }
    };
    window.addEventListener('beforeunload', guard);
    return () => window.removeEventListener('beforeunload', guard);
  }, []);

  const label = SECTIONS.find(([k]) => k === tab)![1];
  return (
    <div class="page settings-page">
      <div class="page-head desk-only"><h1>Settings</h1></div>
      <div class="settings-grid">
        <nav class="settings-index desk-only" aria-label="Settings sections">
          <div role="tablist" aria-orientation="vertical">
            {SECTIONS.map(([k, l]) => (
              <a key={k} role="tab" id={`tab-${k}`} aria-selected={tab === k} aria-controls="settings-panel" href={href('settings', k)}>
                <span style="flex:1">{l}</span>
                {dirty.has(k) && <span class="dirty-dot" title="Unsaved changes" aria-label="(unsaved changes)" />}
              </a>
            ))}
          </div>
          <ConfigNote />
        </nav>

        {/* Phone: the root is a list of sections and each section is its own page. */}
        {!cur && (
          <div class="phone-only" style="display:flex;flex-direction:column;gap:10px">
            <nav class="panel" aria-label="Settings sections">
              {SECTIONS.map(([k, l]) => (
                <a key={k} class="need" href={href('settings', k)} style="text-decoration:none;color:inherit">
                  <span style="flex:1">{l}</span>
                  {dirty.has(k) && <span class="dirty-dot" aria-label="(unsaved changes)" />}
                  <span class="faint" aria-hidden="true">›</span>
                </a>
              ))}
            </nav>
            <ConfigNote />
          </div>
        )}

        <div class={`settings-main${cur ? '' : ' desk-only'}`} id="settings-panel" role="tabpanel" aria-labelledby={`tab-${tab}`}>
          {cur && <a class="linkish phone-only back-link" href={href('settings')}>‹ All settings</a>}
          {cur && <h1 class="phone-only phone-h">{label}</h1>}
          {tab === 'live' ? <LiveStatus /> : tab === 'plugins' ? <Plugins /> : <Appearance />}
        </div>
      </div>
    </div>
  );
}
