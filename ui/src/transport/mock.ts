// Dev-only transport for a plain browser: an empty snapshot, so every page shows its empty state.
// Writes are kept in memory for the tab's lifetime; nothing is sent anywhere.
import type {
  Facets, LiveResponse, Meta, MetaResponse, OkResponse, OpenResponse, ProjectsResponse, SearchResponse,
  SessionsResponse, Settings,
} from '../api';
import { DEFAULT_SETTINGS } from '../settings/defaults';
import { TransportError, type Method, type Transport } from './types';

export function mockTransport(): Transport {
  let settings: Settings = { ...DEFAULT_SETTINGS };
  const listeners = new Set<(p: unknown) => void>();
  const changed = () => listeners.forEach((l) => l({ source: 'mock' }));

  const route = (method: Method, path: string, body: unknown): unknown => {
    const p = path.split('?')[0].replace(/^\/api(?=\/)/, '');
    if (method === 'GET') {
      if (p === '/live') return { now: Date.now(), sessions: [], open_items: [], pinned: [] } satisfies LiveResponse;
      if (p === '/projects') return { projects: [] } satisfies ProjectsResponse;
      if (p.startsWith('/projects/')) throw new TransportError(404, 'No such project');
      if (p === '/sessions') return { total: 0, sessions: [] } satisfies SessionsResponse;
      if (p === '/search') return { projects: [], sessions: [] } satisfies SearchResponse;
      if (p === '/facets') return { accounts: [], providers: [], projects: [], tags: [] } satisfies Facets;
      if (p === '/settings') return settings;
    }
    if (method === 'PUT' && p === '/settings') {
      settings = { ...settings, ...(body as Partial<Settings>) };
      changed();
      return settings;
    }
    if (method === 'POST') {
      if (p === '/meta') {
        const b = body as Partial<Meta>;
        return { ok: true, meta: { pinned: !!b.pinned, done: !!b.done, tags: b.tags || [], note: b.note || '', updated: Date.now() } } satisfies MetaResponse;
      }
      if (p === '/override') return { ok: true } satisfies OkResponse;
      if (/^\/sessions\/[^/]+\/open$/.test(p)) return { ok: false, error: 'preview', detail: 'Open works in the app, not in the browser preview.' } satisfies OpenResponse;
      if (/^\/sessions\/[^/]+\/archive$/.test(p)) throw new TransportError(501, 'Archive works in the app, not in the browser preview.');
      if (/^\/projects\/[^/]+\/summary$/.test(p)) throw new TransportError(501, 'Summaries run in the app, not in the browser preview.');
      if (p === '/config/open') throw new TransportError(501, 'The config file opens from the app, not from the browser preview.');
    }
    throw new TransportError(404, `${method} ${path}: not in the dev mock`);
  };

  return {
    async request<T>(method: Method, path: string, body?: unknown): Promise<T> {
      return structuredClone(route(method, path, body)) as T;
    },
    onChanged(cb) {
      listeners.add(cb);
      return () => { listeners.delete(cb); };
    },
  };
}
