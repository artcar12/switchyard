const MIN = 60_000, HOUR = 3_600_000, DAY = 86_400_000;

/** "now", "40s ago", "6m ago", "2h ago", "3d ago", "Oct 4" */
export function ago(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return '—';
  const d = Math.max(0, now - ms);
  if (d < 10_000) return 'now';
  if (d < MIN) return `${Math.round(d / 1000)}s ago`;
  if (d < HOUR) return `${Math.round(d / MIN)}m ago`;
  if (d < DAY) return `${Math.round(d / HOUR)}h ago`;
  if (d < 7 * DAY) return `${Math.round(d / DAY)}d ago`;
  return shortDate(ms, now);
}

/** compact age for tables: "now", "6m", "2h", "Oct 4" */
export function age(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return '—';
  const d = Math.max(0, now - ms);
  if (d < MIN) return 'now';
  if (d < HOUR) return `${Math.round(d / MIN)}m`;
  if (d < DAY) return `${Math.round(d / HOUR)}h`;
  return shortDate(ms, now);
}

/** "6 min", "1 h 20 min", "3 d" */
export function dur(ms: number | null | undefined): string {
  if (ms == null || ms < 0) return '';
  if (ms < MIN) return '<1 min';
  if (ms < HOUR) return `${Math.round(ms / MIN)} min`;
  if (ms < DAY) {
    const h = Math.floor(ms / HOUR), m = Math.round((ms % HOUR) / MIN);
    return m ? `${h} h ${m} min` : `${h} h`;
  }
  return `${Math.round(ms / DAY)} d`;
}

/** "6m", "1h", "2d" for the Needs-you age column */
export function waitAge(ms: number): string {
  if (ms < HOUR) return `${Math.max(1, Math.round(ms / MIN))}m`;
  if (ms < DAY) return `${Math.round(ms / HOUR)}h`;
  return `${Math.round(ms / DAY)}d`;
}

export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}

export function shortDate(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return d.toLocaleDateString([], sameYear ? { month: 'short', day: 'numeric' } : { month: 'short', day: 'numeric', year: 'numeric' });
}

export function dateTime(ms: number | null | undefined): string {
  if (!ms) return '—';
  return `${shortDate(ms)}, ${clock(ms)}`;
}

/** "Today · Sun Oct 5", "Sat Oct 4" */
export function dayLabel(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const label = d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' });
  return new Date(now).toDateString() === d.toDateString() ? `Today · ${label}` : label;
}

/** Topic and open-item dates come as epoch ms or ISO strings. */
export function toMs(v: number | string | null | undefined): number | null {
  if (v == null || v === '') return null;
  if (typeof v === 'number') return v;
  const t = Date.parse(v);
  return Number.isNaN(t) ? null : t;
}

export function tokens(n: number | undefined): string {
  if (!n) return '';
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k tokens` : `${n} tokens`;
}
