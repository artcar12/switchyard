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
/** A request that hasn't answered by then counts as failed, so one lost answer can't stop the
 *  watching. */
export const ANSWER_MS = 10_000;

/** How a watch ended: the script ran, the terminal never started it, or the core couldn't tell
 *  (an unknown token, a failed request past the give-up time). */
export type OpenEnd = 'started' | 'stalled' | 'unknown';

export interface OpenWatcherDeps {
  state: (token: string) => Promise<OpenState>;
  now?: () => number;
  setTimer?: (f: () => void, ms: number) => unknown;
  clearTimer?: (t: unknown) => void;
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
  const clearTimer = deps.clearTimer ?? ((t) => clearTimeout(t as ReturnType<typeof setTimeout>));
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

  /** The core's answer for `token`: its state, 'gone' (404: the core restarted or forgot it), or
   *  null when the request failed or didn't answer within ANSWER_MS (asked again next tick). */
  function ask(token: string): Promise<OpenState | 'gone' | null> {
    return new Promise((resolve) => {
      let done = false;
      const t = setTimer(() => finish(null), ANSWER_MS);
      function finish(v: OpenState | 'gone' | null) {
        if (done) return;
        done = true;
        clearTimer(t);
        resolve(v);
      }
      deps.state(token).then(finish, (e) => finish((e as { status?: number })?.status === 404 ? 'gone' : null));
    });
  }

  async function tick() {
    asking = true;
    try {
      // One request per waiting open per tick, one after the other.
      for (const [token, w] of [...watched]) {
        const state = await ask(token);
        if (watched.get(token) !== w) continue;
        if (state === 'gone') end(token, 'unknown');
        else if (state === 'started' || state === 'stalled') end(token, state);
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
