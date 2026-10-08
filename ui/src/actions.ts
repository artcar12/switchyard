import { api, type Cls, type Meta } from './api';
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

// Open's error codes (spec §3: the claude-open exit codes and the terminal launch).
export const OPEN_ERRORS: Record<string, string> = {
  consent_denied: 'macOS Automation consent was denied for Switchyard.',
  launch_failed: 'The Claude instance did not start in time.',
  no_owner: "Couldn't tell which Claude instance owns this session.",
  no_terminal: 'No terminal app was found to resume this session in.',
  not_found: 'This session is no longer on disk.',
};

/** Desktop sessions open in their Claude instance; CLI sessions resume in a terminal. */
export async function openSession(s: { id: string }) {
  try {
    const r = await api.open(s.id);
    if (r.ok) {
      const where = r.instance ? ` in ${r.instance}` : '';
      toast(`${r.launched ? 'Launched and opened' : 'Opened'}${where}`);
    } else {
      toast(OPEN_ERRORS[r.error] || r.detail || r.error || 'Open failed', true);
    }
  } catch (e) {
    toast(`Open failed: ${(e as Error).message}`, true);
  }
}
