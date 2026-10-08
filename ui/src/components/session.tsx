// Session controls shared by the dashboard, sessions table, project timeline and drawer.
import { openSession, reclassify } from '../actions';
import type { AnySession, Cls } from '../api';

export const keyOf = (s: { class?: Cls | null; project?: string | null }) => `${s.class || 'personal'}:${s.project || '-'}`;

/** Open: a desktop session in its Claude instance, a CLI session resumed in a terminal. */
export function OpenBtn({ s, sm = true }: { s: { id: string }; sm?: boolean }) {
  return (
    <button class={`btn${sm ? ' sm' : ''}`} onClick={(e) => { e.stopPropagation(); openSession(s); }}>
      Open
    </button>
  );
}

/** The project a session row belongs to: the backend's key when the row carries one. */
export const projectKeyOf = (s: Pick<AnySession, 'class' | 'project' | 'project_key'>) => s.project_key || keyOf(s);

/** W/P toggle for a project (the per-project flip), with a "manual" marker that clears the override. */
export function ClsToggle({ pkey, cls, override, big }: { pkey: string; cls: Cls | null | undefined; override?: Cls | null; big?: boolean }) {
  const scope = 'Sets the class of the whole project';
  return (
    <span style="display:inline-flex;align-items:center;gap:6px" onClick={(e) => e.stopPropagation()}>
      <span class={`seg ${big ? 'cls-big' : 'cls-toggle'}`} role="group" aria-label="Project class">
        <button class="w" aria-pressed={cls === 'work'} title={`Work · ${scope}`} onClick={() => cls !== 'work' && reclassify(pkey, 'work')}>
          {big ? 'Work' : 'W'}
        </button>
        <button class="p" aria-pressed={cls === 'personal'} title={`Personal · ${scope}`} onClick={() => cls !== 'personal' && reclassify(pkey, 'personal')}>
          {big ? 'Personal' : 'P'}
        </button>
      </span>
      {override && (
        <button class="manual" style="background:transparent;cursor:pointer" title="Set by hand. Click to go back to the automatic class." onClick={() => reclassify(pkey, null)}>
          manual ×
        </button>
      )}
    </span>
  );
}

/** "rate_limit 429 · resets 12:10" */
export function errorLine(s: { error_kind?: string | null; api_status?: number | null; resets_at?: number | null }, clock: (n: number) => string) {
  const parts = [[s.error_kind?.replace(/_/g, ' '), s.api_status].filter((x) => x != null && x !== '').join(' ')];
  if (s.resets_at) parts.push(`resets ${clock(s.resets_at)}`);
  return parts.filter(Boolean).join(' · ') || 'error';
}
