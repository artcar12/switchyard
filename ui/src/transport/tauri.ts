// Tauri IPC transport: the `api` command carries method, path and body; the `changed` event
// tells the UI to refetch.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { TransportError, type Method, type Transport } from './types';

/** The command's error, whatever shape the backend gives it, as a TransportError. */
function toError(e: unknown): TransportError {
  if (e instanceof TransportError) return e;
  if (typeof e === 'string') return new TransportError(500, e);
  if (e && typeof e === 'object') {
    const o = e as { status?: unknown; message?: unknown; error?: unknown; detail?: unknown };
    const status = typeof o.status === 'number' ? o.status : 500;
    const msg = [o.message, o.detail, o.error].find((x) => typeof x === 'string') as string | undefined;
    return new TransportError(status, msg || JSON.stringify(e), e);
  }
  return new TransportError(500, String(e));
}

function isEnvelope(x: unknown): x is { status: number; body: unknown } {
  if (!x || typeof x !== 'object') return false;
  const keys = Object.keys(x);
  return keys.length === 2 && typeof (x as { status?: unknown }).status === 'number' && keys.includes('body');
}

export function tauriTransport(): Transport {
  return {
    async request<T>(method: Method, path: string, body?: unknown): Promise<T> {
      let res: unknown;
      try {
        res = await invoke('api', { method, path, body: body ?? null });
      } catch (e) {
        throw toError(e);
      }
      // The core answers with an HTTP-style envelope, { status, body }; unwrap it if the command
      // passes it through (a bare body is taken as-is).
      if (isEnvelope(res)) {
        if (res.status >= 400) throw toError({ status: res.status, ...(res.body && typeof res.body === 'object' ? res.body : { error: String(res.body) }) });
        return res.body as T;
      }
      return res as T;
    },
    onChanged(cb) {
      let off: (() => void) | null = null;
      let done = false;
      listen('changed', (ev) => cb(ev.payload))
        .then((un) => { if (done) un(); else off = un; })
        .catch(() => { /* no event bridge: the UI falls back to its slow refresh */ });
      return () => {
        done = true;
        off?.();
      };
    },
  };
}
