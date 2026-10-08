// Session model types, checked in as source for now and trimmed to the single-machine model; there
// is no generation step here. They will be replaced by the types generated from the Rust model
// (crates/core) once the UI switches over.

/** Epoch ms, or null. */
export type MsOrNull = number | null;
export type Id = string;

export interface Live {
  /**
   * Account label from the desktop instance (instance_accounts) or cli_account.
   */
  account: string;
  api_status?: number | null;
  /**
   * Desktop record's isArchived.
   */
  archived?: boolean;
  branch?: string | null;
  class: 'work' | 'personal';
  created?: MsOrNull;
  /**
   * Has a desktop record but no live process.
   */
  dormant?: boolean;
  /**
   * Live file's entrypoint (claude-desktop, cli, ...). Consumers filter on it.
   */
  entrypoint?: string | null;
  /**
   * Transcript error field, e.g. rate_limit.
   */
  error_kind?: string | null;
  first_prompt?: string | null;
  /**
   * Desktop record id (local_...). Live files carry it as hostSessionId.
   */
  host_session_id?: string | null;
  id: Id;
  /** The agent that ran it (Claude Code, opencode, agy). */
  provider?: string;
  last?: MsOrNull;
  last_prompt?: string | null;
  last_reply?: string | null;
  /**
   * Desktop postTurnSummary.needs_user.
   */
  needs_user?: boolean | null;
  /**
   * error: the last assistant entry is an API error with no successful turn after it. interrupted: the last user entry is a user interrupt.
   */
  outcome?: 'ok' | 'error' | 'interrupted';
  /**
   * The claude process, while live.
   */
  pid?: number | null;
  /**
   * Repo name under the projects root, with .claude/worktrees/<x> folded into its repo.
   */
  project?: string | null;
  project_source?: 'cwd' | 'mentions' | 'none';
  prs?: Pr[];
  /**
   * When a limit resets, if the error names it.
   */
  resets_at?: number | null;
  /**
   * Live process start (startedAt).
   */
  started?: number | null;
  status: 'waiting' | 'idle' | 'busy' | 'unknown' | 'error';
  /**
   * When the current status began; null when not live.
   */
  status_since?: number | null;
  /**
   * Desktop postTurnSummary.status_detail.
   */
  summary?: string | null;
  title?: string | null;
  turns?: number;
  /**
   * What a waiting session waits for (permission, ...).
   */
  waiting_for?: string | null;
}
export interface Pr {
  number: number | null;
  url?: string | null;
  repo?: string | null;
  state?: string | null;
  branch?: string | null;
}
export interface Session {
  /**
   * Account label from the desktop instance (instance_accounts) or cli_account.
   */
  account: string;
  api_status?: number | null;
  /**
   * Desktop record's isArchived.
   */
  archived: boolean;
  branch?: string | null;
  class: 'work' | 'personal';
  created?: MsOrNull;
  cwd?: string | null;
  /**
   * Has a desktop record but no live process.
   */
  dormant: boolean;
  /**
   * Live file's entrypoint (claude-desktop, cli, ...). Consumers filter on it.
   */
  entrypoint?: string | null;
  /**
   * Transcript error field, e.g. rate_limit.
   */
  error_kind?: string | null;
  first_prompt?: string | null;
  /**
   * Desktop record id (local_...). Live files carry it as hostSessionId.
   */
  host_session_id?: string | null;
  id: Id;
  /** The agent that ran it (Claude Code, opencode, agy). */
  provider: string;
  /**
   * code: desktop-app Code session; cowork: desktop-app Cowork session; cli: no desktop record (terminal, IDE, SDK).
   */
  kind: 'code' | 'cowork' | 'cli';
  last?: MsOrNull;
  last_prompt?: string | null;
  last_reply?: string | null;
  /**
   * Desktop postTurnSummary.needs_user.
   */
  needs_user?: boolean | null;
  /**
   * error: the last assistant entry is an API error with no successful turn after it. interrupted: the last user entry is a user interrupt.
   */
  outcome: 'ok' | 'error' | 'interrupted';
  /**
   * The claude process, while live.
   */
  pid?: number | null;
  /**
   * Repo name under the projects root, with .claude/worktrees/<x> folded into its repo.
   */
  project: string | null;
  project_source?: 'cwd' | 'mentions' | 'none';
  prs?: Pr[];
  /**
   * When a limit resets, if the error names it.
   */
  resets_at?: number | null;
  /**
   * Live process start (startedAt).
   */
  started?: number | null;
  /**
   * Live status; null when no live process. error: the newest transcript entry is an API error (cleared by the next successful assistant turn).
   */
  status: 'waiting' | 'idle' | 'busy' | 'unknown' | 'error' | null;
  /**
   * When the current status began; null when not live.
   */
  status_since: number | null;
  /**
   * Desktop postTurnSummary.status_detail.
   */
  summary?: string | null;
  title: string | null;
  turns?: number;
  /**
   * What a waiting session waits for (permission, ...).
   */
  waiting_for?: string | null;
}
