// Hash routes, so deep links like #settings/<section> work behind any static host.
//   #dashboard  #projects/work  #project/<key>  #sessions?status=error  #search?q=..  #settings/<section>
import { useEffect, useState } from 'preact/hooks';

export type RouteName = 'dashboard' | 'projects' | 'project' | 'sessions' | 'search' | 'settings';
export interface Route {
  name: RouteName;
  arg: string;
  q: URLSearchParams;
}

const NAMES: RouteName[] = ['dashboard', 'projects', 'project', 'sessions', 'search', 'settings'];

function safeDecode(s: string): string {
  try { return decodeURIComponent(s); } catch { return s; } // a malformed %-escape stays as typed
}

export function parse(hash: string): Route {
  const h = hash.replace(/^#\/?/, '');
  const qi = h.indexOf('?');
  const path = qi >= 0 ? h.slice(0, qi) : h;
  const q = new URLSearchParams(qi >= 0 ? h.slice(qi + 1) : '');
  const slash = path.indexOf('/');
  const head = (slash >= 0 ? path.slice(0, slash) : path) as RouteName;
  const arg = slash >= 0 ? safeDecode(path.slice(slash + 1)) : '';
  return { name: NAMES.includes(head) ? head : 'dashboard', arg, q };
}

export function href(name: RouteName, arg?: string, q?: Record<string, string> | URLSearchParams): string {
  let h = '#' + name + (arg ? '/' + encodeURIComponent(arg) : '');
  const qs = q ? new URLSearchParams(q as Record<string, string>).toString() : '';
  if (qs) h += '?' + qs;
  return h;
}

export function navigate(h: string, replace = false) {
  if (replace) history.replaceState(null, '', h);
  else location.hash = h;
  if (replace) window.dispatchEvent(new HashChangeEvent('hashchange'));
}

export function useRoute(): Route {
  const [r, setR] = useState(() => parse(location.hash));
  useEffect(() => {
    const on = () => setR(parse(location.hash));
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return r;
}
