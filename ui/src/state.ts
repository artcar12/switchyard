// Small app-wide stores. Views subscribe with useStore; nothing here needs a framework beyond hooks.
import { useEffect, useState } from 'preact/hooks';
import { api, type AnySession, type Cls, type LiveResponse } from './api';
import { transport } from './transport';

type Listener = () => void;
export interface Store<T> {
  get(): T;
  set(v: T | ((prev: T) => T)): void;
  subscribe(l: Listener): () => void;
}

export function createStore<T>(init: T): Store<T> {
  let value = init;
  const listeners = new Set<Listener>();
  return {
    get: () => value,
    set(v) {
      value = typeof v === 'function' ? (v as (p: T) => T)(value) : v;
      listeners.forEach((l) => l());
    },
    subscribe(l) {
      listeners.add(l);
      return () => listeners.delete(l);
    },
  };
}

export function useStore<T>(s: Store<T>): T {
  const [, setTick] = useState(0);
  useEffect(() => s.subscribe(() => setTick((n) => n + 1)), [s]);
  return s.get();
}

// ---- live data: refetched when the backend sends `changed`, plus a slow refresh that keeps
// relative times ("6m ago") current and covers a missed event.
export interface LiveState {
  data: LiveResponse | null;
  error: string | null;
  lastOk: number | null;
}
export const liveStore = createStore<LiveState>({ data: null, error: null, lastOk: null });
export const SLOW_REFRESH_MS = 30_000;
/** Index views (projects, sessions, drawer) refetch at most this often on `changed`. */
const DATA_THROTTLE_MS = 1000;

// A burst of `changed` events starts overlapping fetches; only the newest one's answer is used.
let liveSeq = 0;
export async function refreshLive() {
  const mine = ++liveSeq;
  try {
    const data = await api.live();
    if (mine === liveSeq) liveStore.set({ data, error: null, lastOk: Date.now() });
  } catch (e) {
    if (mine === liveSeq) liveStore.set((p) => ({ ...p, error: (e as Error).message || 'unreachable' }));
  }
}

let started = false;
let bumpTimer: number | undefined;
export function startLive() {
  if (started) return;
  started = true;
  refreshLive();
  transport.onChanged(() => {
    refreshLive();
    if (bumpTimer === undefined) {
      bumpTimer = window.setTimeout(() => { bumpTimer = undefined; dataVersion.set((n) => n + 1); }, DATA_THROTTLE_MS);
    }
  });
  const tick = () => { if (document.visibilityState === 'visible') refreshLive(); };
  window.setInterval(tick, SLOW_REFRESH_MS);
  document.addEventListener('visibilitychange', tick);
}

// ---- bumped after any write so views refetch their data
export const dataVersion = createStore(0);
export function bump() {
  dataVersion.set((n) => n + 1);
  refreshLive();
}

// ---- the project the project page has loaded (nav highlight, title, back target)
export interface OpenProject { key: string; project: string | null; class: Cls }
export const projectStore = createStore<OpenProject | null>(null);
/** The loaded project, if it is the one with this key. */
export function loadedProject(key: string): OpenProject | null {
  const p = projectStore.get();
  return p && p.key === key ? p : null;
}

// ---- overlays
export const drawerStore = createStore<AnySession | null>(null);
export const paletteStore = createStore(false);

// ---- toasts
export interface Toast { id: number; text: string; err?: boolean }
export const toastStore = createStore<Toast[]>([]);
let toastId = 0;
export function toast(text: string, err = false) {
  const id = ++toastId;
  toastStore.set((t) => [...t.slice(-2), { id, text, err }]);
  window.setTimeout(() => toastStore.set((t) => t.filter((x) => x.id !== id)), err ? 6000 : 2500);
}

// ---- theme: light or dark, kept in the app's local storage (shared by its windows)
export type Theme = 'system' | 'light' | 'dark';
const THEME_KEY = 'switchyard.theme';
function readTheme(): Theme {
  try {
    const t = localStorage.getItem(THEME_KEY);
    if (t === 'light' || t === 'dark' || t === 'system') return t;
  } catch { /* storage blocked */ }
  return 'system';
}
export const themeStore = createStore<Theme>(readTheme());
export function applyTheme(t: Theme) {
  const root = document.documentElement;
  if (t === 'system') root.removeAttribute('data-theme');
  else root.setAttribute('data-theme', t);
}
export function setTheme(t: Theme) {
  themeStore.set(t);
  applyTheme(t);
  try { localStorage.setItem(THEME_KEY, t); } catch { /* storage blocked */ }
}
/** Follow theme changes made in another window of the app. */
export function followTheme() {
  window.addEventListener('storage', (e) => {
    if (e.key !== THEME_KEY) return;
    const t = readTheme();
    themeStore.set(t);
    applyTheme(t);
  });
}
export function effectiveDark(t: Theme) {
  return t === 'dark' || (t === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
}
