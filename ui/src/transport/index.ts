// Picks the transport once at load: Tauri IPC inside the app, the dev mock in a plain browser
// (`npm run dev`), so the pages render made-up sessions (or, with ?mock=empty, their empty states)
// without a backend.
import { mockTransport } from './mock';
import { tauriTransport } from './tauri';
import type { Transport } from './types';

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const transport: Transport = inTauri ? tauriTransport() : mockTransport();

export { TransportError, type Method, type Transport } from './types';
