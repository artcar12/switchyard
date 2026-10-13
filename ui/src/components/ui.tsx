import type { ComponentChildren } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import type { Cls, Meta, Pr, RowStatus } from '../api';
import { snippetParts } from '../snippet';
import { toast } from '../state';

export function StatusPill({ status, sm, label }: { status: RowStatus | null | undefined; sm?: boolean; label?: string }) {
  const s = status || 'ended';
  return (
    <span class={`pill ${s}${sm ? ' sm' : ''}`}>
      <span class="d" aria-hidden="true" />
      {label ?? s}
    </span>
  );
}

export function ClassChip({ cls, tooling }: { cls: Cls | null | undefined; tooling?: boolean | null }) {
  if (!cls) return null;
  return (
    <>
      <span class={`cls ${cls}`}>{cls === 'work' ? 'Work' : 'Personal'}</span>
      {tooling && <ToolingMark />}
    </>
  );
}

/** The session is held (SY-42): marked as waiting on something Switchyard can't see, with what
 *  when the hold has a note. Nothing when it isn't held. */
export function HoldChip({ meta }: { meta: Meta | null | undefined }) {
  if (meta?.held_at == null) return null;
  const note = meta.hold_note;
  return <span class="held-chip" title={note ? `Held: ${note}` : 'Held'}>held{note ? ` · ${note}` : ''}</span>;
}

/** The project is internal tooling: work, but finished only once its PR is merged (spec §2). */
export function ToolingMark() {
  return <span class="cls tooling" title="Tooling: counts as work; finished only once its PR is merged">Tooling</span>;
}

/** Whether the work is finished by its PRs, as the core decides it (`pr_finished`): a work
 *  project's once a PR is open or merged, a tooling or personal project's only once merged.
 *  Nothing when no PR is open or merged. */
export function PrVerdict({ finished }: { finished: boolean | null | undefined }) {
  if (finished == null) return null;
  return finished ? (
    <span class="verdict done" title="Finished: its PR is open or merged as this project's class requires">finished</span>
  ) : (
    <span class="verdict waiting" title="Still open: a tooling or personal project counts as finished only once its PR is merged">awaiting merge</span>
  );
}

export function prLabel(pr: Pr): string {
  const gitlab = /gitlab|merge_requests/i.test(pr.url || '') || /gitlab/i.test(pr.repo || '');
  return pr.number != null ? `${gitlab ? '!' : '#'}${pr.number}` : 'PR';
}

export function PrChip({ pr }: { pr: Pr }) {
  const st = (pr.state || '').toLowerCase();
  const cls = st === 'open' || st === 'opened' ? 'open' : st === 'merged' ? 'merged' : st === 'closed' ? 'closed' : 'unknown';
  const body = (
    <>
      <span class="d" aria-hidden="true" />
      {prLabel(pr)} {st && <span class="s">{st === 'opened' ? 'open' : st}</span>}
    </>
  );
  return pr.url ? (
    <a class={`pr ${cls}`} href={pr.url} target="_blank" rel="noreferrer" onClick={(e) => e.stopPropagation()}>{body}</a>
  ) : (
    <span class={`pr ${cls}`}>{body}</span>
  );
}

export function AccountBadge({ account, sm }: { account?: string | null; sm?: boolean }) {
  if (!account) return null;
  return <span class={`badge${sm ? ' sm' : ''}`}>{account}</span>;
}

export function Star({ on, onToggle, label }: { on: boolean; onToggle: () => void; label?: string }) {
  return (
    <button
      class={`star${on ? ' on' : ''}`}
      aria-pressed={on}
      aria-label={label || (on ? 'Unpin' : 'Pin')}
      title={on ? 'Pinned' : 'Pin'}
      onClick={(e) => { e.stopPropagation(); onToggle(); }}
    >
      {on ? '★' : '☆'}
    </button>
  );
}

export function Switch({ on, onToggle, label }: { on: boolean; onToggle: () => void; label: ComponentChildren }) {
  return (
    <button class="switch" role="switch" aria-checked={on} onClick={onToggle}>
      <span class="track"><span class="knob" /></span>
      {label}
    </button>
  );
}

/** Tag chips with remove buttons and an inline "+ tag" input. */
export function TagEditor({ tags, onChange, compact }: { tags: string[]; onChange: (t: string[]) => void; compact?: boolean }) {
  const [adding, setAdding] = useState(false);
  const [v, setV] = useState('');
  const ref = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (!adding) return;
    ref.current?.focus();
    const id = requestAnimationFrame(() => ref.current?.focus());
    return () => cancelAnimationFrame(id);
  }, [adding]);
  const commit = () => {
    const t = v.trim().replace(/^#/, '');
    setV('');
    setAdding(false);
    if (t && !tags.includes(t)) onChange([...tags, t]);
  };
  return (
    <span style="display:inline-flex;flex-wrap:wrap;align-items:center;gap:6px" onClick={(e) => e.stopPropagation()}>
      {tags.map((t) => (
        <span class="tag" key={t}>
          #{t}
          <button aria-label={`Remove tag ${t}`} onClick={() => onChange(tags.filter((x) => x !== t))}>×</button>
        </span>
      ))}
      {adding ? (
        <input
          ref={ref}
          class="tag-input"
          value={v}
          placeholder="tag"
          maxLength={40}
          onInput={(e) => setV((e.target as HTMLInputElement).value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') commit();
            if (e.key === 'Escape') { setV(''); setAdding(false); }
          }}
          onBlur={commit}
        />
      ) : (
        <button class="tag-add" onClick={() => setAdding(true)}>{compact ? '+' : '+ tag'}</button>
      )}
    </span>
  );
}

export function CopyBtn({ text }: { text: string }) {
  return (
    <button
      onClick={async (e) => {
        e.stopPropagation();
        try {
          await navigator.clipboard.writeText(text);
          toast('Copied');
        } catch {
          toast('Copy failed', true);
        }
      }}
    >
      Copy
    </button>
  );
}

export function Empty({ title, children }: { title: string; children?: ComponentChildren }) {
  return (
    <div class="empty">
      <span class="t">{title}</span>
      {children}
    </div>
  );
}

export function Skel({ w, h = 12, r }: { w: string | number; h?: number; r?: number }) {
  return <div class="skel" style={{ width: w, height: h, borderRadius: r ?? 4 }} />;
}

/** Closes on Escape. */
export function useEscape(on: boolean, close: () => void) {
  useEffect(() => {
    if (!on) return;
    const h = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
  }, [on, close]);
}

/** Renders a search snippet, its matches marked (see snippet.ts). */
export function Snippet({ text }: { text: string }) {
  return <>{snippetParts(text).map((p, i) => (p.mark ? <mark key={i}>{p.text}</mark> : p.text))}</>;
}

/** Highlights q inside text. */
export function Hl({ text, q }: { text: string; q: string }) {
  const needle = q.trim().toLowerCase();
  if (!needle) return <>{text}</>;
  const i = text.toLowerCase().indexOf(needle);
  if (i < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, i)}
      <mark>{text.slice(i, i + needle.length)}</mark>
      {text.slice(i + needle.length)}
    </>
  );
}

export const SearchIcon = ({ size = 13 }: { size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
    <circle cx="7" cy="7" r="5" />
    <line x1="11" y1="11" x2="14.5" y2="14.5" />
  </svg>
);
