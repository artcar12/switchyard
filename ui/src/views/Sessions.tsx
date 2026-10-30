import type { ComponentChildren } from 'preact';
import { useEffect, useMemo, useState } from 'preact/hooks';
import { api, type Facets, type SessionRow } from '../api';
import { reclassify, saveMeta } from '../actions';
import { ClassChip, Empty, PrChip, PrVerdict, SearchIcon, Skel, StatusPill, useEscape } from '../components/ui';
import { ClsToggle, OpenBtn, ProjectLink } from '../components/session';
import { age, ago } from '../format';
import { lastUsed } from './model';
import { href, navigate } from '../router';
import { dataVersion, drawerStore, liveStore, toast, useStore } from '../state';
import { refOf } from '../registry';

const PAGE = 50;
const DAY = 86_400_000;

// Every filter lives in the URL, so a filtered view can be bookmarked or linked from the dashboard.
const FILTER_KEYS = ['class', 'tooling', 'status', 'outcome', 'account', 'project', 'when', 'tag', 'archived', 'pinned'] as const;
type FKey = (typeof FILTER_KEYS)[number];
const LABEL: Record<FKey, string> = {
  class: 'Class', tooling: 'Tooling', status: 'Status', outcome: 'Outcome', account: 'Account', project: 'Project',
  when: 'Date', tag: 'Tag', archived: 'Archived', pinned: 'Pinned',
};
const WHEN: Record<string, [string, number]> = { '24h': ['Last 24 hours', DAY], '7d': ['Last 7 days', 7 * DAY], '30d': ['Last 30 days', 30 * DAY] };
const STATUSES = ['waiting', 'busy', 'idle', 'error', 'unknown', 'ended'];
const OUTCOMES = ['ok', 'error', 'interrupted'];

function display(k: FKey, v: string): string {
  if (k === 'when') return WHEN[v]?.[0] || v;
  if (k === 'archived') return v === '1' ? 'only' : 'hidden';
  if (k === 'pinned') return 'yes';
  if (k === 'tooling') return v === '1' ? 'only' : 'hidden';
  return v;
}

function toParams(q: URLSearchParams): Record<string, string> {
  const p: Record<string, string> = {};
  for (const k of ['q', 'class', 'tooling', 'status', 'outcome', 'account', 'project', 'tag', 'archived', 'pinned', 'sort']) {
    const v = q.get(k);
    if (v) p[k] = v;
  }
  const w = q.get('when');
  if (w && WHEN[w]) p.from = String(Date.now() - WHEN[w][1]);
  p.limit = String(PAGE);
  p.offset = String((Math.max(1, Number(q.get('page') || 1)) - 1) * PAGE);
  return p;
}

export function Sessions({ q }: { q: URLSearchParams }) {
  const ver = useStore(dataVersion);
  useStore(liveStore);
  const [rows, setRows] = useState<SessionRow[] | null>(null);
  const [total, setTotal] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  const [facets, setFacets] = useState<Facets | null>(null);
  const [panel, setPanel] = useState(false);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [qText, setQText] = useState(q.get('q') || '');
  const qs = q.toString();

  const set = (patch: Record<string, string | null>, keepPage = false) => {
    const n = new URLSearchParams(q);
    for (const [k, v] of Object.entries(patch)) (v ? n.set(k, v) : n.delete(k));
    if (!keepPage) n.delete('page');
    navigate(href('sessions', undefined, n), true);
  };

  useEffect(() => { api.facets().then(setFacets).catch(() => {}); }, [ver]);
  useEffect(() => { setQText(q.get('q') || ''); }, [q.get('q')]);
  useEffect(() => {
    let off = false;
    api.sessions(toParams(q)).then((r) => {
      if (off) return;
      setRows(r.sessions);
      setTotal(r.total);
      setErr(null);
    }).catch((e) => !off && setErr(e.message));
    return () => { off = true; };
  }, [qs, ver]);
  useEffect(() => { setSel(new Set()); }, [qs]);

  // Debounced free-text search.
  useEffect(() => {
    if (qText === (q.get('q') || '')) return;
    const t = setTimeout(() => set({ q: qText.trim() || null }), 300);
    return () => clearTimeout(t);
  }, [qText]);

  const liveMap = useMemo(() => {
    const m = new Map<string, { status: string; stale: boolean }>();
    for (const s of liveStore.get().data?.sessions || []) m.set(refOf(s), { status: s.status, stale: s.stale });
    return m;
  }, [liveStore.get().data]);
  const statusOf = (r: SessionRow) => {
    const l = liveMap.get(refOf(r));
    return l ? (l.stale ? 'stale' : l.status) : r.status || 'ended';
  };

  const shown = rows;

  const sort = q.get('sort') || '-last';
  const page = Math.max(1, Number(q.get('page') || 1));
  const pages = Math.max(1, Math.ceil(total / PAGE));
  const active = FILTER_KEYS.filter((k) => q.get(k));

  const Th = ({ f, label, r }: { f: string; label: string; r?: boolean }) => {
    const on = sort.replace('-', '') === f;
    return (
      <th
        class={`sortable${on ? ' sorted' : ''}${r ? ' r' : ''}`}
        aria-sort={on ? (sort.startsWith('-') ? 'descending' : 'ascending') : undefined}
        onClick={() => set({ sort: on && sort.startsWith('-') ? f : '-' + f })}
      >
        {label}{on ? (sort.startsWith('-') ? ' ↓' : ' ↑') : ''}
      </th>
    );
  };

  const toggleSel = (id: string) => setSel((p) => { const n = new Set(p); n.has(id) ? n.delete(id) : n.add(id); return n; });
  const selected = (shown || []).filter((r) => sel.has(refOf(r)));

  const bulk = async (what: 'pin' | 'unpin' | 'work' | 'personal' | 'tag', tag?: string) => {
    for (const r of selected) {
      if (what === 'pin' || what === 'unpin') await saveMeta('session', refOf(r), { pinned: what === 'pin' }, true);
      else if (what === 'tag' && tag) await saveMeta('session', refOf(r), { tags: [...new Set([...(r.meta?.tags || []), tag])] }, true);
    }
    if (what === 'work' || what === 'personal') {
      // The class is per project: flip each selected session's project once.
      // Sessions without a project have nothing to flip.
      const keys = new Set(selected.map((r) => r.project_key).filter((k): k is string => !!k));
      for (const k of keys) await reclassify(k, what, true);
    }
    toast(`Updated ${selected.length} session${selected.length === 1 ? '' : 's'}`);
    setSel(new Set());
  };

  return (
    <div class="sess-page">
      <div class="sess-top">
        <div class="page-head">
          <h1 class="desk-only">Sessions</h1>
          <span class="faint small">{rows ? `${total.toLocaleString()} session${total === 1 ? '' : 's'}` : ''}</span>
        </div>
        <div style="display:flex;gap:8px;align-items:center">
          <label class="input-wrap" style="flex:1;max-width:520px">
            <SearchIcon />
            <input
              value={qText}
              placeholder="Search titles, prompts, summaries…"
              aria-label="Search sessions"
              onInput={(e) => setQText((e.target as HTMLInputElement).value)}
            />
          </label>
          <button class="btn" onClick={() => setPanel(true)} aria-expanded={panel}>
            Filters{active.length ? ` · ${active.length}` : ''}
          </button>
        </div>
        {active.length > 0 && (
          <div class="filter-chips">
            {active.map((k) => (
              <span key={k} class="fchip">
                <span class="k">{LABEL[k]}</span><span class="v">{display(k, q.get(k)!)}</span>
                <button aria-label={`Remove ${LABEL[k]} filter`} onClick={() => set({ [k]: null })}>×</button>
              </span>
            ))}
            <button class="linkish" onClick={() => set(Object.fromEntries(FILTER_KEYS.map((k) => [k, null])))}>Clear all</button>
          </div>
        )}
        {selected.length > 0 && <BulkBar n={selected.length} onDo={bulk} onClear={() => setSel(new Set())} />}
      </div>

      {err ? (
        <div style="padding:0 28px"><Empty title="Couldn't load sessions"><span class="d">{err}</span></Empty></div>
      ) : !shown ? (
        <div style="padding:0 28px;display:flex;flex-direction:column;gap:10px">{[0, 1, 2, 3, 4].map((i) => <Skel key={i} w="100%" h={30} />)}</div>
      ) : !shown.length ? (
        <div style="padding:0 28px">
          <Empty title={active.length || q.get('q') ? 'No sessions match' : 'No sessions yet'}>
            <span class="d">{active.length || q.get('q') ? 'Try fewer filters.' : 'Sessions show up here once Switchyard has read them.'}</span>
            {active.length > 0 && <button class="btn" onClick={() => set(Object.fromEntries(FILTER_KEYS.map((k) => [k, null])))}>Clear filters</button>}
          </Empty>
        </div>
      ) : (
        <>
          <div class="table-wrap desk-only">
            <table class="sessions">
              <thead>
                <tr>
                  <th style="width:30px">
                    <input
                      type="checkbox"
                      class="cb"
                      aria-label="Select all on this page"
                      checked={selected.length === shown.length}
                      onChange={() => setSel(selected.length === shown.length ? new Set() : new Set(shown.map(refOf)))}
                    />
                  </th>
                  <th>Status</th>
                  <Th f="title" label="Title" />
                  <th>Class</th>
                  <Th f="project" label="Project" />
                  <th>Branch</th>
                  <Th f="account" label="Account" />
                  <th>PRs</th>
                  <Th f="turns" label="Turns" r />
                  <Th f="created" label="Created" r />
                  <Th f="last" label="Last" r />
                  <th />
                </tr>
              </thead>
              <tbody>
                {shown.map((r) => {
                  const pinned = !!r.meta?.pinned;
                  return (
                    <tr key={refOf(r)} class={sel.has(refOf(r)) ? 'sel' : ''} onClick={() => drawerStore.set(r)}>
                      <td onClick={(e) => e.stopPropagation()}>
                        <input type="checkbox" class="cb" aria-label="Select" checked={sel.has(refOf(r))} onChange={() => toggleSel(refOf(r))} />
                      </td>
                      <td><StatusPill status={statusOf(r) as never} sm /></td>
                      <td class="title-cell">
                        <div class="in">
                          <span class="t" title={r.title || ''}>{r.title || '(untitled)'}</span>
                          {(r.meta?.tags || []).slice(0, 2).map((t) => <span key={t} class="tg">#{t}</span>)}
                          {r.outcome && r.outcome !== 'ok' && <span class={`tg${r.outcome === 'error' ? ' outcome-err' : ''}`}>{r.outcome}</span>}
                        </div>
                      </td>
                      <td>{r.project_key ? <ClsToggle pkey={r.project_key} cls={r.class} tooling={r.tooling} /> : <ClassChip cls={r.class} tooling={r.tooling} />}</td>
                      <td class="m"><ProjectLink pkey={r.project_key} onClick={(e) => e.stopPropagation()}>{r.project || '—'}</ProjectLink></td>
                      <td class="m" style="max-width:130px;overflow:hidden;text-overflow:ellipsis">{r.branch || '—'}</td>
                      <td class="m">{r.account}</td>
                      <td><span style="display:inline-flex;gap:4px;align-items:center">{(r.prs || []).slice(0, 1).map((p, i) => <PrChip key={i} pr={p} />)}{(r.prs?.length || 0) > 1 && <span class="faint xsmall">+{r.prs!.length - 1}</span>}<PrVerdict finished={r.pr_finished} /></span></td>
                      <td class="r">{r.turns ?? '—'}</td>
                      <td class="r faint">{age(r.created)}</td>
                      <td class="r" title={ago(lastUsed(r))}>{age(lastUsed(r))}</td>
                      <td onClick={(e) => e.stopPropagation()}>
                        <span class="row-acts">
                          <button class={pinned ? 'on' : ''} aria-label={pinned ? 'Unpin' : 'Pin'} aria-pressed={pinned} onClick={() => saveMeta('session', refOf(r), { pinned: !pinned }, true)}>
                            {pinned ? '★' : '☆'}
                          </button>
                        </span>
                        <OpenBtn s={r} />
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <div class="phone-list phone-only">
            {shown.map((r) => (
              <div key={refOf(r)} class="phone-row" onClick={() => drawerStore.set(r)}>
                <div class="l1">
                  <StatusPill status={statusOf(r) as never} sm />
                  <span class="t">{r.title || '(untitled)'}</span>
                  <span class="faint xsmall">{age(lastUsed(r))}</span>
                </div>
                <div class="l2">{r.project || '—'}{r.branch ? ` / ${r.branch}` : ''}{r.account ? ` · ${r.account}` : ''}</div>
                <div class="l3">
                  <ClassChip cls={r.class} tooling={r.tooling} />
                  {(r.prs || []).slice(0, 2).map((p, i) => <PrChip key={i} pr={p} />)}
                  <PrVerdict finished={r.pr_finished} />
                  {(r.meta?.tags || []).map((t) => <span key={t} class="tag">#{t}</span>)}
                  {r.meta?.pinned && <span aria-label="Pinned">★</span>}
                </div>
              </div>
            ))}
          </div>
          <div class="pager">
            <span>{(page - 1) * PAGE + 1}–{Math.min(total, page * PAGE)} of {total.toLocaleString()}</span>
            <span style="flex:1" />
            <button class="btn sm" disabled={page <= 1} onClick={() => set({ page: String(page - 1) }, true)}>Previous</button>
            <span>Page {page} of {pages}</span>
            <button class="btn sm" disabled={page >= pages} onClick={() => set({ page: String(page + 1) }, true)}>Next</button>
          </div>
        </>
      )}

      {panel && <FilterPanel q={q} facets={facets} set={set} close={() => setPanel(false)} total={total} />}
    </div>
  );
}

function BulkBar({ n, onDo, onClear }: { n: number; onDo: (w: 'pin' | 'unpin' | 'work' | 'personal' | 'tag', t?: string) => void; onClear: () => void }) {
  const [tag, setTag] = useState('');
  return (
    <div class="bulk" role="toolbar" aria-label="Bulk actions">
      <b>{n} selected</b>
      <span class="sep" />
      <button onClick={() => onDo('pin')}>Pin</button>
      <button onClick={() => onDo('unpin')}>Unpin</button>
      <span class="sep" />
      <button onClick={() => onDo('work')} title="Sets the class of each selected session's project">Projects: Work</button>
      <button onClick={() => onDo('personal')} title="Sets the class of each selected session's project">Projects: Personal</button>
      <span class="sep" />
      <input
        value={tag}
        placeholder="tag"
        aria-label="Tag to add"
        onInput={(e) => setTag((e.target as HTMLInputElement).value)}
        onKeyDown={(e) => { if (e.key === 'Enter' && tag.trim()) { onDo('tag', tag.trim()); setTag(''); } }}
      />
      <button disabled={!tag.trim()} onClick={() => { onDo('tag', tag.trim()); setTag(''); }}>Add tag</button>
      <span style="flex:1" />
      <button onClick={onClear}>Clear</button>
    </div>
  );
}

function FilterPanel({ q, facets, set, close, total }: {
  q: URLSearchParams; facets: Facets | null; set: (p: Record<string, string | null>) => void; close: () => void; total: number;
}) {
  useEscape(true, close);
  const Opt = ({ k, v, label, mono }: { k: FKey; v: string; label?: string; mono?: boolean }) => {
    const on = q.get(k) === v;
    return (
      <button class={`fopt${mono ? ' mono' : ''}`} aria-pressed={on} onClick={() => set({ [k]: on ? null : v })}>
        {label || v}
      </button>
    );
  };
  const Group = ({ title, children }: { title: string; children: ComponentChildren }) => (
    <div class="fgroup"><span class="eyebrow">{title}</span><div class="fopts">{children}</div></div>
  );
  const cls = q.get('class');
  const projects = (facets?.projects || []).filter(([c]) => !cls || c === cls);
  return (
    <>
      <div class="scrim" onClick={close} />
      <aside class="drawer narrow sheet" role="dialog" aria-modal="true" aria-label="Filters">
        <div class="dr-head" style="flex-direction:row;align-items:center">
          <h2 style="font-size:16px;flex:1">Filters</h2>
          <button class="x-btn" aria-label="Close" onClick={close}>×</button>
        </div>
        <div class="dr-body">
          <div class="fgroups">
            <Group title="Class"><Opt k="class" v="work" label="Work" /><Opt k="class" v="personal" label="Personal" /></Group>
            <Group title="Tooling"><Opt k="tooling" v="1" label="Tooling only" /><Opt k="tooling" v="0" label="Hide tooling" /></Group>
            <Group title="Status">{STATUSES.map((s) => <Opt key={s} k="status" v={s} />)}</Group>
            <Group title="Outcome">{OUTCOMES.map((s) => <Opt key={s} k="outcome" v={s} />)}</Group>
            <Group title="Date">{Object.entries(WHEN).map(([k, [l]]) => <Opt key={k} k="when" v={k} label={l} />)}</Group>
            <Group title="Account">{(facets?.accounts || []).map((m) => <Opt key={m} k="account" v={m} mono />)}</Group>
            <div class="fgroup">
              <span class="eyebrow">Project</span>
              <select
                class="input"
                value={q.get('project') || ''}
                aria-label="Project"
                onChange={(e) => set({ project: (e.target as HTMLSelectElement).value || null })}
              >
                <option value="">Any project</option>
                {projects.map(([c, p]) => <option key={p} value={p}>{p} · {c}</option>)}
              </select>
            </div>
            <Group title="Tag">
              {facets?.tags.length ? facets.tags.map((t) => <Opt key={t} k="tag" v={t} label={`#${t}`} />) : <span class="faint small">No tags yet</span>}
            </Group>
            <Group title="Archived"><Opt k="archived" v="0" label="Hide archived" /><Opt k="archived" v="1" label="Only archived" /></Group>
            <Group title="Pinned"><Opt k="pinned" v="1" label="Pinned only" /></Group>
          </div>
          <div style="display:flex;gap:8px">
            <button class="btn" onClick={() => set(Object.fromEntries(FILTER_KEYS.map((k) => [k, null])))}>Reset</button>
            <span style="flex:1" />
            <button class="btn primary" onClick={close}>Show {total.toLocaleString()}</button>
          </div>
        </div>
      </aside>
    </>
  );
}
