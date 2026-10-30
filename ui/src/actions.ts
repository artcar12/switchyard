import { api, ApiError, type Cls, type Meta, type MetaRequest } from './api';
import { createOpenWatcher } from './opening';
import { appName, refOf } from './registry';
import { bump, toast } from './state';

export async function saveMeta(
  kind: 'project' | 'session', ref: string, patch: Omit<MetaRequest, 'kind' | 'ref'>, quiet = false,
): Promise<Meta | null> {
  try {
    const r = await api.setMeta({ kind, ref, ...patch });
    bump();
    if (!quiet) toast('Saved');
    return r.meta;
  } catch (e) {
    toast(`Couldn't save: ${(e as Error).message}`, true);
    return null;
  }
}

/** Flip a project's class (null clears the override and returns it to the automatic class). */
export async function reclassify(projectKey: string, cls: Cls | null, quiet = false): Promise<boolean> {
  try {
    await api.setOverride(projectKey, cls);
    bump();
    if (!quiet) toast(cls ? `Project marked ${cls === 'work' ? 'Work' : 'Personal'}` : 'Project back to the automatic class');
    return true;
  } catch (e) {
    toast(`Couldn't reclassify: ${(e as Error).message}`, true);
    return false;
  }
}

// Open's refusal codes with a better wording than the core's message (crates/core open: the native
// open's exit codes, the terminal resume). Other codes show the core's message. `{app}` is the app
// the session's provider opens in.
export const OPEN_ERRORS: Record<string, string> = {
  consent_denied: 'Switchyard may not control {app}: allow it in System Settings › Privacy & Security › Automation.',
  launch_failed: 'The {app} instance did not start in time.',
  already_running: "This session is running already; Switchyard can't bring its terminal forward.",
  no_terminal: 'No terminal app was found to resume this session in.',
  not_found: 'This session is no longer on disk.',
};

/** What to tell the user about a failed open of a `provider` session: the code's wording, else
 *  the core's message. */
export function openErrorText(e: unknown, provider?: string | null): string {
  const code = e instanceof ApiError ? (e.body as { code?: unknown } | undefined)?.code : undefined;
  const known = typeof code === 'string' ? OPEN_ERRORS[code] : undefined;
  return known?.split('{app}').join(appName(provider) ?? 'the app') || (e as Error)?.message || 'Open failed';
}

/** This window's watcher of terminal resumes on their way (opening.ts). */
export const openWatcher = createOpenWatcher({ state: api.openState });

/** What to tell the user when a terminal never ran a resume (the core's 'stalled'). */
export const OPEN_STALLED = "The terminal didn't start. If it is waiting behind a dialog, answer it; otherwise open the session again.";

/** A session opens where its row says (`open_via`): its desktop app, or resumed in a terminal. */
export async function openSession(s: { id: string; provider: string }) {
  try {
    const r = await api.open(refOf(s));
    if (r.via === 'terminal') {
      toast('Opening in a terminal…');
      if (r.pending) openWatcher.watch(r.pending, (end) => { if (end === 'stalled') toast(OPEN_STALLED, true); });
    } else {
      const where = r.instance ? ` in ${r.instance}` : '';
      toast(`${r.launched ? 'Launched and opened' : 'Opened'}${where}`);
    }
  } catch (e) {
    toast(`Open failed: ${openErrorText(e, s.provider)}`, true);
  }
}
