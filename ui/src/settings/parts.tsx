// Pieces both settings tabs share: the section head, a field, and the save bar for a tab's keys.
import type { ComponentChildren } from 'preact';
import type { Settings } from '../api';
import { useStore } from '../state';
import { changedKeys, discard, save, settingsStore } from './store';

/** `same`: the title repeats the tab's name, so the phone layout (which shows the tab name as the page h1) hides it. */
export function SectionHead({ id, title, desc, same }: { id: string; title: string; desc: ComponentChildren; same?: boolean }) {
  return (
    <div class="sec-head">
      <div class="sec-title"><h2 id={id} class={same ? 'same-as-tab' : undefined}>{title}</h2><p>{desc}</p></div>
    </div>
  );
}

export function Field({ label, hint, error, children }: {
  label: ComponentChildren; hint?: ComponentChildren; error?: string | null; children: ComponentChildren;
}) {
  return (
    <div class="field">
      <div class="field-l"><h3>{label}</h3></div>
      {children}
      {error ? <span class="field-err">{error}</span> : hint ? <span class="faint xsmall">{hint}</span> : null}
    </div>
  );
}

export function Loading() {
  const s = useStore(settingsStore);
  if (s.loadError) return <div class="pad muted">Couldn't load the settings: {s.loadError}</div>;
  return <div class="pad faint">Loading…</div>;
}

/** Saved / unsaved / error for the keys one tab edits, with Discard and Save. */
export function SaveBar({ keys, labels, errors = [] }: { keys: (keyof Settings)[]; labels: Partial<Record<keyof Settings, string>>; errors?: string[] }) {
  const s = useStore(settingsStore);
  if (!s.saved) return null;
  const mine = changedKeys(s).filter((k) => keys.includes(k));
  const bad = errors.length > 0;
  if (!mine.length && !s.saveError) {
    return <div class="save-bar"><span>Saved</span></div>;
  }
  return (
    <div class={`save-bar ${bad || s.saveError ? 'err' : 'dirty'}`} role="status">
      <span class="d" aria-hidden="true" />
      <b>{mine.length ? 'Unsaved changes' : 'Not saved'}{bad ? ` · ${errors.length} error${errors.length > 1 ? 's' : ''}` : ''}</b>
      <span class="what">{s.saveError || (bad ? errors[0] : `Changed: ${mine.map((k) => labels[k] || k).join(', ')}`)}</span>
      <span style="flex:1" />
      <button class="btn sm" onClick={() => discard(keys)} disabled={s.saving}>Discard</button>
      <button class="btn sm primary" onClick={() => save(keys)} disabled={bad || s.saving || !mine.length}>{s.saving ? 'Saving…' : 'Save'}</button>
    </div>
  );
}
