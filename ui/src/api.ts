// The backend API as the UI sees it. Every call goes through the transport seam
// (transport/types.ts): REST-shaped method + path + body, carried over Tauri IPC in v1.
// Row shapes are the session model (types/model.ts) plus the fields the backend adds:
// stale, meta, project_key. The class override is per project (Project.override).
import { transport } from './transport';
import type { Live, Pr as ModelPr, Session } from './types/model';

export { TransportError as ApiError } from './transport/types';

export type Cls = 'work' | 'personal';
export type LiveStatus = Live['status'];
export type RowStatus = LiveStatus | 'ended' | 'stale';
export type Pr = ModelPr;

export interface Meta {
  pinned: boolean;
  done: boolean;
  tags: string[];
  note: string;
  updated?: number;
}

/** GET /live session: the live row, with index fields merged in by the backend. */
export type LiveRow = Live & {
  stale: boolean;
  /** The project's key, opaque to the UI; null when the session has no project. */
  project_key: string | null;
  meta: Meta | null;
  kind?: Session['kind'];
};

export interface OpenItem {
  text: string;
  kind?: 'decision' | 'task' | string;
  waiting_on?: string | null;
  since?: number | string | null;
  project_key: string;
}

/** GET /live */
export interface LiveResponse {
  now: number;
  sessions: LiveRow[];
  open_items: OpenItem[];
  pinned: (Meta & { kind: 'project' | 'session'; ref: string })[];
}

/** GET /sessions row plus meta. `status` is the live status, null when not live. */
export type SessionRow = Pick<
  Session,
  'id' | 'provider' | 'account' | 'kind' | 'class' | 'project' | 'branch' | 'title' | 'summary' | 'needs_user'
  | 'first_prompt' | 'last_prompt' | 'last_reply' | 'created' | 'last' | 'turns' | 'archived' | 'prs'
  | 'host_session_id' | 'status'
> & {
  /** The project's key, opaque to the UI; null when the session has no project. */
  project_key: string | null;
  meta: Meta | null;
  outcome?: Session['outcome'];
  error_kind?: string | null;
  api_status?: number | null;
  resets_at?: number | null;
};

/** What the drawer can show: a sessions row, a live row, or a search hit. */
export type AnySession = Partial<Omit<SessionRow, 'status'>> & Partial<Omit<LiveRow, 'status'>> & {
  id: string;
  status?: LiveStatus | null;
};

export interface Topic {
  summary?: string | null;
  highlights?: string[];
  open_items?: { text: string; kind?: string; waiting_on?: string | null; since?: number | string | null }[];
  decisions?: (string | { text?: string; t?: string; date?: string | number })[];
  tokens?: number;
  open_count?: number;
  decision_count?: number;
  updated: number;
  sessions?: number;
  model?: string;
}

export interface Project {
  key: string;
  class: Cls;
  project: string | null;
  sessions: number;
  first: number | null;
  last: number | null;
  /** Set by hand (the per-project flip); null when the class comes from the rule. */
  override: Cls | null;
  accounts: Record<string, number>;
  providers: Record<string, number>;
  prs: Pr[];
  open_prs: number;
  live: Partial<Record<LiveStatus, number>>;
  latest: { id: string; title: string | null; summary?: string | null; last_prompt?: string | null } | null;
  meta: Meta | null;
  topic: Topic | null;
}

/** GET /projects */
export interface ProjectsResponse { projects: Project[] }
/** GET /projects/{key} */
export interface ProjectResponse { project: Project; sessions: SessionRow[] }
/** GET /sessions */
export interface SessionsResponse { total: number; sessions: SessionRow[] }

/** GET /search */
export interface SearchResponse {
  projects: Pick<Project, 'key' | 'class' | 'project' | 'sessions' | 'last'>[];
  sessions: (Pick<SessionRow, 'id' | 'class' | 'project' | 'title' | 'last'> & { snippet: string })[];
}

/** GET /facets */
export interface Facets {
  accounts: string[];
  providers: string[];
  projects: [Cls, string][];
  tags: string[];
}

export interface OkResponse { ok: boolean }
/** POST /meta */
export interface MetaResponse { ok: boolean; meta: Meta }
/** POST /sessions/{id}/open */
export type OpenResponse =
  | { ok: true; instance?: string | null; launched?: boolean }
  | { ok: false; error: string; detail?: string | null };

/** GET /settings, PUT /settings. Only what the two settings tabs edit; the rest is in the config file. */
/** Wire values follow the core's serde snake_case. */
export type Skin = 'dj_deck' | 'starship';
export interface Settings {
  /** Appearance */
  skin: Skin;
  /** macOS: the panel floats above other windows on every Space. */
  overlay: boolean;
  /** Skin animations; switched from the panel's control strip, not from Settings. */
  animations: boolean;
  /** Live status */
  stale_after_s: number;
  hide_idle_after_s: number;
}

const enc = encodeURIComponent;
const t = transport;

export const api = {
  live: () => t.request<LiveResponse>('GET', '/api/live'),
  projects: (cls?: Cls) => t.request<ProjectsResponse>('GET', '/api/projects' + (cls ? `?class=${cls}` : '')),
  project: (key: string) => t.request<ProjectResponse>('GET', `/api/projects/${enc(key)}`),
  sessions: (params: Record<string, string>) =>
    t.request<SessionsResponse>('GET', '/api/sessions?' + new URLSearchParams(params)),
  search: (q: string) => t.request<SearchResponse>('GET', '/api/search?q=' + enc(q)),
  facets: () => t.request<Facets>('GET', '/api/facets'),
  setMeta: (body: { kind: 'project' | 'session'; ref: string } & Partial<Omit<Meta, 'updated'>>) =>
    t.request<MetaResponse>('POST', '/api/meta', body),
  /** The per-project class flip; null clears it and the rule decides again. */
  setOverride: (key: string, cls: Cls | null) => t.request<OkResponse>('POST', '/api/override', { key, class: cls }),
  settings: () => t.request<Settings>('GET', '/api/settings'),
  saveSettings: (s: Settings) => t.request<Settings>('PUT', '/api/settings', s),
  // Not answered by the core yet (they 404 until the app wires them up):
  open: (id: string) => t.request<OpenResponse>('POST', `/api/sessions/${enc(id)}/open`),
  /** Project page Re-run: make a fresh summary through the configured CLI provider. */
  summarize: (key: string) => t.request<OkResponse>('POST', `/api/projects/${enc(key)}/summary`),
  /** Opens the hand-edited config file in the system's default editor. */
  openConfig: () => t.request<OkResponse>('POST', '/api/config/open'),
};
