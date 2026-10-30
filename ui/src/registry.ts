// The providers as the backend describes them (GET /api/live `providers`, plugin design §9): their
// names, tags, wording and capabilities, and the worktree folders a session's folder is folded
// out of. The UI keys nothing off a provider id: everything it says about an agent comes from here.
// Kept from the last live answer, so any window that reads /api/live has it.
import type { ProviderId, ProviderInfo } from './types/generated';

export interface Registry {
  /** The enabled providers, in registry order. */
  providers: ProviderInfo[];
  /** Folders under a project that hold its worktrees (`.claude/worktrees`). */
  worktreeDirs: string[];
}

let current: Registry = { providers: [], worktreeDirs: [] };

export const registry = (): Registry => current;

/** Takes the registry from a live answer. */
export function setRegistry(live: { providers?: ProviderInfo[]; worktree_dirs?: string[] }) {
  current = { providers: live.providers ?? current.providers, worktreeDirs: live.worktree_dirs ?? current.worktreeDirs };
}

/** A session's ref, the key of everything the UI keeps per session: `provider:id`. */
export const refOf = (r: { provider: ProviderId; id: string }) => `${r.provider}:${r.id}`;

/** A ref's provider and id; a bare id (a pin the migration couldn't place) has no provider. */
export function parseRef(ref: string): { provider: ProviderId | null; id: string } {
  const at = ref.indexOf(':');
  const p = at > 0 ? ref.slice(0, at) : '';
  return /^[a-z][a-z0-9_]{1,31}$/.test(p) ? { provider: p, id: ref.slice(at + 1) } : { provider: null, id: ref };
}

export const providerInfo = (id: ProviderId | null | undefined, reg = current): ProviderInfo | undefined =>
  id ? reg.providers.find((p) => p.id === id) : undefined;

/** A provider's name; its id when the registry doesn't list it. */
export const providerName = (id: ProviderId, reg = current) => providerInfo(id, reg)?.name ?? id;

/** The app a provider's desktop sessions open in ("Claude"), or null. */
export const appName = (id: ProviderId | null | undefined, reg = current) => providerInfo(id, reg)?.app_name ?? null;

/** The names of the enabled providers as a list in words: "Claude Code, opencode and agy". */
export function providerList(reg = current): string {
  const n = reg.providers.map((p) => p.name);
  return n.length > 1 ? `${n.slice(0, -1).join(', ')} and ${n[n.length - 1]}` : n[0] ?? '';
}
