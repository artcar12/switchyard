import { api, ApiError, type Cls, type Meta } from './api';
import { bump, toast } from './state';

export async function saveMeta(
  kind: 'project' | 'session', ref: string, patch: Partial<Omit<Meta, 'updated'>>, quiet = false,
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

// Open's refusal codes with a better wording than the core's message (crates/core open: the
// claude-open exit codes, the terminal resume). Other codes show the core's message.
export const OPEN_ERRORS: Record<string, string> = {
  consent_denied: 'Switchyard may not control Claude: allow it in System Settings › Privacy & Security › Automation.',
  launch_failed: 'The Claude instance did not start in time.',
  already_running: "This session is running already; Switchyard can't bring its terminal forward.",
  no_terminal: 'No terminal app was found to resume this session in.',
  not_found: 'This session is no longer on disk.',
};

/** What to tell the user about a failed open: the code's wording, else the core's message. */
export function openErrorText(e: unknown): string {
  const code = e instanceof ApiError ? (e.body as { code?: unknown } | undefined)?.code : undefined;
  const known = typeof code === 'string' ? OPEN_ERRORS[code] : undefined;
  return known || (e as Error)?.message || 'Open failed';
}

/** Desktop sessions open in their Claude instance; CLI sessions resume in a terminal. */
export async function openSession(s: { id: string }) {
  try {
    const r = await api.open(s.id);
    if (r.via === 'terminal') {
      toast('Opening in a terminal…');
    } else {
      const where = r.instance ? ` in ${r.instance}` : '';
      toast(`${r.launched ? 'Launched and opened' : 'Opened'}${where}`);
    }
  } catch (e) {
    toast(`Open failed: ${openErrorText(e)}`, true);
  }
}
