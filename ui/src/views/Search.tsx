import { useEffect, useState } from 'preact/hooks';
import { ClassChip, Empty, Hl, SearchIcon, Snippet } from '../components/ui';
import { age } from '../format';
import { href, navigate } from '../router';
import { activate, flatten, useSearch } from './Palette';

type Group = 'all' | 'Projects' | 'Sessions';

export function SearchPage({ q }: { q: string }) {
  const [text, setText] = useState(q);
  const [group, setGroup] = useState<Group>('all');
  const [cls, setCls] = useState<'' | 'work' | 'tooling' | 'personal'>('');
  const { res, loading } = useSearch(q);
  useEffect(() => setText(q), [q]);
  useEffect(() => {
    if (text === q) return;
    const t = setTimeout(() => navigate(href('search', undefined, text.trim() ? { q: text } : undefined), true), 250);
    return () => clearTimeout(t);
  }, [text]);

  const items = flatten(res).filter((it) => {
    if (group !== 'all' && it.g !== group) return false;
    if (!cls) return true;
    const hit = it.g === 'Projects' ? it.p : it.s;
    // Tooling is work: Work keeps it, Tooling keeps only it.
    return cls === 'tooling' ? !!hit.tooling : hit.class === cls;
  });
  const n = (g: Group) => flatten(res).filter((it) => g === 'all' || it.g === g).length;

  return (
    <div class="page narrow">
      <h1 class="desk-only">Search</h1>
      <label class="big-search">
        <SearchIcon size={16} />
        <input value={text} placeholder="Search projects and sessions…" aria-label="Search" onInput={(e) => setText((e.target as HTMLInputElement).value)} autoFocus />
      </label>
      <div style="display:flex;flex-wrap:wrap;gap:8px;align-items:center">
        {(['all', 'Projects', 'Sessions'] as Group[]).map((g) => (
          <button key={g} class="chip-btn" aria-pressed={group === g} onClick={() => setGroup(g)}>
            {g === 'all' ? 'All' : g}{res ? ` ${n(g)}` : ''}
          </button>
        ))}
        <span style="flex:1" />
        <div class="seg" role="group" aria-label="Class">
          {(['', 'work', 'tooling', 'personal'] as const).map((c) => (
            <button key={c || 'any'} aria-pressed={cls === c} onClick={() => setCls(c)}>{c === '' ? 'Any' : c === 'work' ? 'Work' : c === 'tooling' ? 'Tooling' : 'Personal'}</button>
          ))}
        </div>
      </div>
      {!q.trim() ? (
        <Empty title="Search everything"><span class="d">Titles, prompts, summaries, branches, tags and notes. ⌘K opens this from anywhere.</span></Empty>
      ) : loading && !res ? (
        <span class="faint">Searching…</span>
      ) : !items.length ? (
        <Empty title={`No matches for "${q}"`} />
      ) : (
        <div class="panel">
          {items.map((it) => (
            <div key={it.key} class="result" role="link" tabIndex={0} onClick={() => activate(it)} onKeyDown={(e) => e.key === 'Enter' && activate(it)}>
              {it.g === 'Projects' && (
                <>
                  <div style="display:flex;gap:8px;align-items:center"><span class="eyebrow">Project</span><ClassChip cls={it.p.class} tooling={it.p.tooling} /></div>
                  <b><Hl text={it.p.project || '(no project)'} q={q} /></b>
                  <span class="faint xsmall">{it.p.sessions} sessions · last {age(it.p.last)}</span>
                </>
              )}
              {it.g === 'Sessions' && (
                <>
                  <div style="display:flex;gap:8px;align-items:center">
                    <span class="eyebrow">Session</span><ClassChip cls={it.s.class} tooling={it.s.tooling} />
                    <span class="faint xsmall mono">{it.s.project || '—'} · {age(it.s.last)}</span>
                  </div>
                  <b><Hl text={it.s.title || '(untitled)'} q={q} /></b>
                  <span class="small muted"><Snippet text={it.s.snippet || ''} /></span>
                </>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
