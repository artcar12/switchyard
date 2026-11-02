// The backend API as the UI sees it. Every call goes through the transport seam
// (transport/types.ts): REST-shaped method + path + body, carried over Tauri IPC in v1.
import { setRegistry } from './registry';
import { transport } from './transport';
import type {
  ArchiveRequest, Class, Facets, LiveResponse, LiveRow, LiveStatus, MetaRequest, MetaResponse, OkResponse, OpenResponse,
  OpenStatus, OverrideRequest, PluginApproveRequest, PluginsResponse, ProjectDetail, ProjectsResponse, SearchResponse, SessionDetail, SessionRow, SessionsResponse, Settings,
  SummaryRequest, SummaryStatus,
} from './types/generated';

// Wire types are generated from the core (types/generated, do not edit); re-exported here so views
// import from one place. Only UI-side view types are defined below.
export type * from './types/generated';
export { TransportError as ApiError } from './transport/types';

/** Short alias used across the views. */
export type Cls = Class;
/** User meta on a project or session (pinned, done, tags, note). */
export type { UserMeta as Meta } from './types/generated';
/** What a status pill can show: a live status, or a derived one. */
export type RowStatus = LiveStatus | 'ended' | 'stale';

/** What the drawer can show: a sessions row, a live row, or a search hit. */
export type AnySession = Partial<Omit<SessionRow, 'status'>> & Partial<Omit<LiveRow, 'status'>> & {
  id: string;
  status?: LiveStatus | null;
};

/** Characters kept from a hold's note (SY-42; the core's `constants::HOLD_NOTE_MAX`, which cuts a
 *  longer one): the note inputs stop there. */
export const HOLD_NOTE_MAX = 200;

const enc = encodeURIComponent;
const t = transport;

export const api = {
  /** The live snapshot; its providers and worktree dirs become the registry (registry.ts). */
  live: () => t.request<LiveResponse>('GET', '/api/live').then((r) => { setRegistry(r); return r; }),
  projects: (cls?: Cls) => t.request<ProjectsResponse>('GET', '/api/projects' + (cls ? `?class=${cls}` : '')),
  project: (key: string) => t.request<ProjectDetail>('GET', `/api/projects/${enc(key)}`),
  sessions: (params: Record<string, string>) =>
    t.request<SessionsResponse>('GET', '/api/sessions?' + new URLSearchParams(params)),
  /** One session for the drawer: its row, its project's class flip and its newest turns; `provider` picks between two agents' sessions with the same id.
   *  Without `prose` the core leaves the turns out and doesn't read them. */
  session: (id: string, provider?: string | null, prose = true) => {
    const q = new URLSearchParams();
    if (provider) q.set('provider', provider);
    if (!prose) q.set('prose', '0');
    const qs = q.toString();
    return t.request<SessionDetail>('GET', `/api/sessions/${enc(id)}${qs ? `?${qs}` : ''}`);
  },
  search: (q: string) => t.request<SearchResponse>('GET', '/api/search?q=' + enc(q)),
  facets: () => t.request<Facets>('GET', '/api/facets'),
  setMeta: (body: MetaRequest) =>
    t.request<MetaResponse>('POST', '/api/meta', body),
  /** The per-project class flip; null clears it and the rule decides again. */
  setOverride: (key: string, cls: Cls | null) => t.request<OkResponse>('POST', '/api/override', { key, class: cls } satisfies OverrideRequest),
  settings: () => t.request<Settings>('GET', '/api/settings'),
  saveSettings: (s: Settings) => t.request<Settings>('PUT', '/api/settings', s),
  // Actions.
  /** Opens a session where it lives, by its ref (`provider:id`). A refusal throws an ApiError whose
   *  body is an ApiErrorBody with a `code` (not_openable, consent_denied, agent_not_found, ...). */
  open: (ref: string) => t.request<OpenResponse>('POST', `/api/sessions/${enc(ref)}/open`),
  /** How a terminal resume is getting on, by the `pending` token its open answered with
   *  (opening.ts). An unknown token throws an ApiError with status 404. */
  openState: (token: string) => t.request<OpenStatus>('GET', `/api/opens/${enc(token)}`).then((r) => r.state),
  /** Sets or clears an archivable session's archive flag, by its ref. A refusal throws an ApiError
   *  whose body is an ApiErrorBody with ccsession's `code` (not_desktop, not_single_flag, ...). */
  archive: (ref: string, archived: boolean) =>
    t.request<OkResponse>('POST', `/api/sessions/${enc(ref)}/archive`, { archived } satisfies ArchiveRequest),
  /** Project page Re-run: starts a summary run through a CLI provider and answers at once with
   *  `running` (the project page polls until it ends). A refusal throws an ApiError whose body
   *  has a `code`: not_enabled, already_running, no_template, summaries_unavailable, ... */
  summarize: (key: string) => t.request<SummaryStatus>('POST', `/api/projects/${enc(key)}/summary`),
  /** Turns summaries on or off for a project (off by default). */
  setSummary: (key: string, enabled: boolean) =>
    t.request<SummaryStatus>('PUT', `/api/projects/${enc(key)}/summary`, { enabled } satisfies SummaryRequest),
  /** Opens the hand-edited config file in the system's default editor. */
  openConfig: () => t.request<OkResponse>('POST', '/api/config/open'),
  /** The plugins found; `reload` has the backend look at the plugin folders again first. */
  plugins: (reload = false) => t.request<PluginsResponse>('GET', reload ? '/api/plugins?reload=1' : '/api/plugins'),
  /** Approves what `hash` names; a 409 means the plugin changed since it was shown. */
  approvePlugin: (id: string, hash: string) =>
    t.request<PluginsResponse>('POST', `/api/plugins/${enc(id)}/approve`, { hash } satisfies PluginApproveRequest),
  revokePlugin: (id: string) => t.request<PluginsResponse>('POST', `/api/plugins/${enc(id)}/revoke`),
};
