// Session controls shared by the dashboard, sessions table, project timeline and drawer.
import type { ComponentChildren } from 'preact';
import { openSession, reclassify } from '../actions';
import type { Cls, SessionLink } from '../api';
import { href } from '../router';
import { titleOf } from '../panel/model';
import { drawerStore } from '../state';
import { StatusPill, ToolingMark } from './ui';

/** A link to the project page when the row has a project key (keys come from the backend only). */
export function ProjectLink({ pkey, children, onClick }: { pkey: string | null | undefined; children: ComponentChildren; onClick?: (e: MouseEvent) => void }) {
  return pkey ? <a href={href('project', pkey)} onClick={onClick}>{children}</a> : <span>{children}</span>;
}

/** Open: where the row says (`open_via`): its desktop app, or resumed in a terminal; the core
 *  says why when it can't. */
export function OpenBtn({ s, sm = true }: { s: { id: string; provider?: string }; sm?: boolean }) {
  if (!s.provider) return null;
  const row = { id: s.id, provider: s.provider };
  return (
    <button class={`btn${sm ? ' sm' : ''}`} onClick={(e) => { e.stopPropagation(); openSession(row); }}>
      Open
    </button>
  );
}

/** W/P toggle for a project (the per-project flip), with a "manual" marker that clears the override. */
export function ClsToggle({ pkey, cls, override, big, tooling }: { pkey: string; cls: Cls | null | undefined; override?: Cls | null; big?: boolean; tooling?: boolean | null }) {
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
      {tooling && <ToolingMark />}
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

/** A linked session (SY-45): its status and title, opening its drawer. */
export function LinkedSession({ l, onOpen }: { l: SessionLink; onOpen?: () => void }) {
  return (
    <span class="linked">
      <StatusPill status={l.status ?? 'ended'} sm />
      <button class="item-link" onClick={(e) => { e.stopPropagation(); onOpen?.(); drawerStore.set({ id: l.id, provider: l.provider }); }}>
        {titleOf(l)}
      </button>
      {l.archived && <span class="faint xsmall">archived</span>}
    </span>
  );
}
