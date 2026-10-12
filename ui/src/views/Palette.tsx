import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { api, type SearchResponse } from '../api';
import { openSession } from '../actions';
import { ClassChip, Hl, SearchIcon, Snippet } from '../components/ui';
import { age } from '../format';
import { href, navigate } from '../router';
import { dataVersion, drawerStore, paletteStore, useStore } from '../state';

type Item =
  | { g: 'Projects'; key: string; p: SearchResponse['projects'][number] }
  | { g: 'Sessions'; key: string; s: SearchResponse['sessions'][number] };

/** Results for `q`, and the query they answer. A new query waits for typing to pause and shows
 *  loading; a data change (`dataVersion`, throttled) refetches the same query quietly, keeping
 *  the results shown until the new ones arrive (or if that fetch fails). */
export function useSearch(q: string) {
  const version = useStore(dataVersion);
  const [found, setFound] = useState<{ of: string; res: SearchResponse } | null>(null);
  const [loading, setLoading] = useState(false);
  const asked = useRef('');
  useEffect(() => {
    const qq = q.trim();
    if (!qq) { asked.current = ''; setFound(null); setLoading(false); return; }
    const fresh = qq !== asked.current;
    asked.current = qq;
    let off = false;
    if (fresh) setLoading(true);
    const t = setTimeout(() => {
      api.search(qq)
        .then((res) => { if (!off) setFound({ of: qq, res }); })
        .catch(() => { if (!off) setFound((f) => (f?.of === qq ? f : { of: qq, res: { projects: [], sessions: [] } })); })
        .finally(() => { if (!off) setLoading(false); });
    }, fresh ? 140 : 0);
    return () => { off = true; clearTimeout(t); };
  }, [q, version]);
  return { res: found?.res ?? null, of: found?.of ?? '', loading };
}

export function flatten(r: SearchResponse | null): Item[] {
  if (!r) return [];
  return [
    ...r.projects.map((p): Item => ({ g: 'Projects', key: 'p:' + p.key, p })),
    // The same id can come from two providers.
    ...r.sessions.map((s): Item => ({ g: 'Sessions', key: 's:' + s.provider + ':' + s.id, s })),
  ];
}

export function activate(it: Item) {
  if (it.g === 'Projects') navigate(href('project', it.p.key));
  // The drawer shows the hit as it is (with its project key) and reads it by id and provider.
  else drawerStore.set(it.s);
}

export function Palette() {
  const open = useStore(paletteStore);
  const [q, setQ] = useState('');
  const [i, setI] = useState(0);
  const inRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const { res, of, loading } = useSearch(open ? q : '');
  const items = flatten(res);
  // The selection as of the last render: a refetch of the same query keeps that hit selected.
  const shown = useRef<{ of: string; key?: string }>({ of: '' });

  useEffect(() => { if (open) setI(0); else setQ(''); }, [open]);
  // Focus as soon as the input is in the DOM, and again next frame in case the opening keystroke steals it.
  useLayoutEffect(() => {
    if (!open) return;
    inRef.current?.focus();
    const id = requestAnimationFrame(() => inRef.current?.focus());
    return () => cancelAnimationFrame(id);
  }, [open]);
  useEffect(() => {
    const at = of === shown.current.of ? items.findIndex((x) => x.key === shown.current.key) : -1;
    setI(Math.max(0, at));
  }, [res]);
  useEffect(() => { shown.current = { of, key: items[i]?.key }; });
  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [i]);

  if (!open) return null;
  const close = () => paletteStore.set(false);
  const cur = items[i];
  const pick = (it: Item, cmd: boolean) => {
    if (cmd && it.g === 'Sessions') {
      openSession(it.s);
      close();
      return;
    }
    close();
    activate(it);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); }
    else if (e.key === 'ArrowDown') { e.preventDefault(); setI((x) => Math.min(items.length - 1, x + 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setI((x) => Math.max(0, x - 1)); }
    else if (e.key === 'Tab' && items.length) {
      // Jump between groups.
      e.preventDefault();
      const groups = [...new Set(items.map((x) => x.g))];
      const gi = groups.indexOf(items[i]?.g);
      const next = groups[(gi + (e.shiftKey ? groups.length - 1 : 1)) % groups.length];
      setI(items.findIndex((x) => x.g === next));
    } else if (e.key === 'Enter' && cur) { e.preventDefault(); pick(cur, e.metaKey || e.ctrlKey); }
  };

  let lastG = '';
  return (
    <div class="pal-wrap" role="dialog" aria-modal="true" aria-label="Search">
      <div class="scrim" style="z-index:0" onClick={close} />
      <div class="pal">
        <div class="pal-in">
          <SearchIcon size={16} />
          <input
            ref={inRef}
            value={q}
            placeholder="Search projects and sessions…"
            aria-label="Search"
            aria-activedescendant={cur ? 'pal-' + i : undefined}
            onInput={(e) => setQ((e.target as HTMLInputElement).value)}
            onKeyDown={onKey}
          />
          <button class="x-btn phone-only" aria-label="Close" onClick={close}>×</button>
        </div>
        <div class="pal-list" ref={listRef} role="listbox">
          {!q.trim() && <div class="pal-group faint small">Type to search titles, prompts, summaries, tags and notes.</div>}
          {q.trim() && !loading && res && !items.length && <div class="pal-group faint small">No matches for "{q}".</div>}
          {items.map((it, idx) => {
            const head = it.g !== lastG ? <div class="pal-group eyebrow" key={'g' + it.g}>{it.g}</div> : null;
            lastG = it.g;
            return [
              head,
              <div
                key={it.key}
                id={'pal-' + idx}
                class="pal-item"
                role="option"
                aria-selected={idx === i}
                onMouseMove={() => idx !== i && setI(idx)}
                onClick={(e) => pick(it, e.metaKey || e.ctrlKey)}
              >
                {it.g === 'Projects' && (
                  <>
                    <span class="pal-ic">P</span>
                    <span class="pal-txt">
                      <span class="a"><Hl text={it.p.project || '(no project)'} q={q} /></span>
                      <span class="b">{it.p.sessions} sessions · {age(it.p.last)}</span>
                    </span>
                    <ClassChip cls={it.p.class} tooling={it.p.tooling} />
                  </>
                )}
                {it.g === 'Sessions' && (
                  <>
                    <span class="pal-ic">S</span>
                    <span class="pal-txt">
                      <span class="a"><Hl text={it.s.title || '(untitled)'} q={q} /></span>
                      <span class="b"><Snippet text={it.s.snippet || ''} /></span>
                    </span>
                    <ClassChip cls={it.s.class} tooling={it.s.tooling} />
                  </>
                )}
              </div>,
            ];
          })}
        </div>
        <div class="pal-foot">
          <span class="desk-only"><b>↑↓</b> move</span>
          <span class="desk-only"><b>Tab</b> next group</span>
          <span class="desk-only"><b>↵</b> open here</span>
          <span class="desk-only"><b>⌘↵</b> open the session</span>
          <span style="flex:1" />
          {q.trim() && <a href={href('search', undefined, { q })} onClick={close}>All results</a>}
        </div>
      </div>
    </div>
  );
}
