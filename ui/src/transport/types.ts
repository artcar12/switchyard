// The transport seam (spec §3, §11): every read and write the UI makes goes through one
// REST-shaped call, request(method, path, body). v1 carries it over Tauri IPC (the `api` command);
// a later HTTP transport (phone view) can implement the same interface without UI changes.

export type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';

export interface Transport {
  /** One API call. `path` has no host, e.g. "/api/live" or "/api/sessions?limit=50". */
  request<T>(method: Method, path: string, body?: unknown): Promise<T>;
  /** Calls `cb` whenever the backend says its data changed (the `changed` event). Returns an unsubscribe. */
  onChanged(cb: (payload: unknown) => void): () => void;
}

/** A failed call. `status` follows HTTP meaning (404 not found, 422 refused, 500 backend error). */
export class TransportError extends Error {
  constructor(public status: number, message: string, public body?: unknown) {
    super(message);
  }
}
