// Terminal resumes on their way (SY-15.3). A CLI open answers at once with a `pending` token, but
// the terminal may take a while to run the resume script (R3: 5 s for Terminal, about 111 s for a
// cold iTerm behind a dialog), or never run it. The watcher asks the core (GET /api/opens/{token})
// how each one is getting on, every OPEN_POLL_MS and only while one is waiting, until the script
// has run ('started') or the core says it waited too long ('stalled', after about 2 minutes).
// Nothing here talks to the api directly, so it can be tested with a fake clock.
import type { OpenState } from './types/generated';

/** How often each waiting open is asked about (never faster than once a second). */
export const OPEN_POLL_MS = 2000;
/** Stop asking after this long whatever the answers (the core says 'stalled' at 2 minutes). */
export const OPEN_GIVE_UP_MS = 150_000;

/** How a watch ended: the script ran, the terminal never started it, or the core couldn't tell
 *  (an unknown token, a failed request past the give-up time). */
export type OpenEnd = 'started' | 'stalled' | 'unknown';

export interface OpenWatcherDeps {
  state: (token: string) => Promise<OpenState>;
  now?: () => number;
  setTimer?: (f: () => void, ms: number) => unknown;
}

export interface OpenWatcher {
  /** Watch the open `token` names until it ends; `onEnd` is called once. Watching the same token
   *  again replaces the earlier watch. */
  watch(token: string, onEnd: (end: OpenEnd) => void): void;
  /** Tokens still being watched. */
  size(): number;
}

export function createOpenWatcher(deps: OpenWatcherDeps): OpenWatcher {
  const now = deps.now ?? Date.now;
  const setTimer = deps.setTimer ?? ((f, ms) => setTimeout(f, ms));
  const watched = new Map<string, { since: number; onEnd: (end: OpenEnd) => void }>();
  let timer: unknown = null;
  let asking = false;

  function end(token: string, how: OpenEnd) {
    const w = watched.get(token);
    if (!w) return;
    watched.delete(token);
    w.onEnd(how);
  }

  function schedule() {
    if (timer !== null || asking || watched.size === 0) return;
    timer = setTimer(() => { timer = null; void tick(); }, OPEN_POLL_MS);
  }

  async function tick() {
    asking = true;
    try {
      // One request per waiting open per tick, one after the other.
      for (const [token, w] of [...watched]) {
        let state: OpenState | null = null;
        try {
          state = await deps.state(token);
        } catch (e) {
          // A 404: the core doesn't know the token (restarted, or forgot it). Anything else
          // (a hiccup) is asked again next tick, until the give-up time.
          if ((e as { status?: number })?.status === 404) { end(token, 'unknown'); continue; }
        }
        if (watched.get(token) !== w) continue;
        if (state === 'started' || state === 'stalled') end(token, state);
        else if (now() - w.since >= OPEN_GIVE_UP_MS) end(token, 'unknown');
      }
    } finally {
      asking = false;
      schedule();
    }
  }

  return {
    watch(token, onEnd) {
      watched.set(token, { since: now(), onEnd });
      schedule();
    },
    size: () => watched.size,
  };
}
