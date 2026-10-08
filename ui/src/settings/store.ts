// Settings as stored by the backend (GET/PUT /api/settings): one flat object, no revisions.
// The draft holds only the keys the user edited, so a reload (the config file or another window
// changed something) updates every other key underneath it. It lives here, not in the views, so it
// survives tab switches and the tab list can show an unsaved dot. Everything else (classification,
// summaries, tags) is in the hand-edited config file.
import { api, ApiError, type Settings } from '../api';
import { createStore, toast } from '../state';

export interface SettingsState {
  saved: Settings | null;
  draft: Partial<Settings>; // edited keys only
  loadError: string | null;
  saving: boolean;
  saveError: string | null;
}

export const settingsStore = createStore<SettingsState>({ saved: null, draft: {}, loadError: null, saving: false, saveError: null });

/** What the form shows: the stored settings with the edits on top. */
export const value = (s: SettingsState): Settings | null => (s.saved ? { ...s.saved, ...s.draft } : null);
export function changedKeys(s: SettingsState): (keyof Settings)[] {
  if (!s.saved) return [];
  return (Object.keys(s.draft) as (keyof Settings)[]).filter((k) => s.draft[k] !== s.saved![k]);
}
export const isDirty = (s: SettingsState) => changedKeys(s).length > 0;

function without(d: Partial<Settings>, keys: (keyof Settings)[]): Partial<Settings> {
  const n = { ...d };
  for (const k of keys) delete n[k];
  return n;
}

// Every load takes a sequence number, and so does a save when it lands: a load's answer is dropped
// if a newer load started or a save landed since (it may predate the save). A save's own answer
// always counts. Another window's save reaches here as `changed` (source "settings"), which bumps
// dataVersion and reloads; the draft stays on top.
let seq = 0;

/** Fetch the stored settings. Edits are kept on top. */
export async function loadSettings() {
  const mine = ++seq;
  try {
    const saved = await api.settings();
    if (mine !== seq) return;
    settingsStore.set((p) => ({ ...p, saved, loadError: null }));
  } catch (e) {
    if (mine !== seq) return;
    settingsStore.set((p) => ({ ...p, loadError: (e as Error).message || 'unreachable' }));
  }
}

export function edit<K extends keyof Settings>(k: K, v: Settings[K]) {
  settingsStore.set((p) => ({ ...p, draft: { ...p.draft, [k]: v }, saveError: null }));
}

/** Drop the edits to these keys (all edits when none are given). */
export function discard(keys?: (keyof Settings)[]) {
  settingsStore.set((p) => ({ ...p, draft: keys ? without(p.draft, keys) : {}, saveError: null }));
}

/** What a save of one tab sends: the whole stored object (the backend replaces it whole), with
 *  only that tab's edited keys changed. */
export function saveBody(saved: Settings, draft: Partial<Settings>, keys: (keyof Settings)[]): Settings {
  const body: Settings = { ...saved };
  for (const k of keys) if (k in draft) Object.assign(body, { [k]: draft[k] });
  return body;
}

/** Saves one tab's keys; edits on the other tab stay a draft. */
export async function save(keys: (keyof Settings)[]) {
  const s = settingsStore.get();
  if (!s.saved || s.saving) return;
  const body = saveBody(s.saved, s.draft, keys);
  settingsStore.set((p) => ({ ...p, saving: true, saveError: null }));
  try {
    const saved = await api.saveSettings(body);
    ++seq;
    // A key edited again while the save was out stays a draft.
    const sent = keys.filter((k) => k in s.draft);
    settingsStore.set((p) => ({ ...p, saved, draft: without(p.draft, sent.filter((k) => p.draft[k] === s.draft[k])), saving: false }));
    toast('Saved');
  } catch (err) {
    // The core answers 400 for a value out of bounds.
    const msg = err instanceof ApiError && err.status === 400 ? `Refused: ${err.message}` : (err as Error).message;
    settingsStore.set((p) => ({ ...p, saving: false, saveError: msg || 'save failed' }));
  }
}

/** Opens the hand-edited config file (classification, summaries, tags) in the default editor. */
export async function openConfigFile() {
  try {
    await api.openConfig();
  } catch (e) {
    toast(`Couldn't open the config file: ${(e as Error).message}`, true);
  }
}
