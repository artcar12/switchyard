import { useEffect, useState } from 'preact/hooks';
import { api, type Cls, type Project } from '../api';
import { saveMeta } from '../actions';
import { Empty, Skel, Star, StatusPill, Switch } from '../components/ui';
import { ago } from '../format';
import { href, navigate } from '../router';
import { dataVersion, useStore } from '../state';

type Sort = 'recent' | 'name' | 'sessions';

export function Projects({ cls }: { cls: Cls }) {
  const ver = useStore(dataVersion);
  const [all, setAll] = useState<Project[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [sort, setSort] = useState<Sort>('recent');
  const [tag, setTag] = useState('');
  const [showDone, setShowDone] = useState(false);

  useEffect(() => {
    let off = false;
    api.projects().then((r) => { if (!off) { setAll(r.projects); setErr(null); } }).catch((e) => !off && setErr(e.message));
    return () => { off = true; };
  }, [ver]);

  const count = (c: Cls) => (all || []).filter((p) => p.class === c && (showDone || !p.meta?.done)).length;
  const tags = [...new Set((all || []).filter((p) => p.class === cls).flatMap((p) => p.meta?.tags || []))].sort();
  let list = (all || []).filter((p) => p.class === cls && (showDone || !p.meta?.done) && (!tag || p.meta?.tags.includes(tag)));
  list = [...list].sort((a, b) => {
    const pa = a.meta?.pinned ? 0 : 1, pb = b.meta?.pinned ? 0 : 1;
    if (pa !== pb) return pa - pb;
    if (sort === 'name') return (a.project || '~').localeCompare(b.project || '~');
    if (sort === 'sessions') return b.sessions - a.sessions;
    return (b.last || 0) - (a.last || 0);
  });

  return (
    <div class="page">
      <div class="page-head desk-only"><h1>Projects</h1></div>
      <div style="display:flex;flex-wrap:wrap;align-items:center;gap:10px">
        <div class="tabs" role="tablist">
          {(['work', 'personal'] as Cls[]).map((c) => (
            <button key={c} role="tab" aria-selected={c === cls} onClick={() => navigate(href('projects', c), true)}>
              {c === 'work' ? 'Work' : 'Personal'} <span class="n">{all ? count(c) : ''}</span>
            </button>
          ))}
        </div>
        <span style="flex:1" />
        <select class="input" value={tag} aria-label="Filter by tag" onChange={(e) => setTag((e.target as HTMLSelectElement).value)}>
          <option value="">All tags</option>
          {tags.map((t) => <option key={t} value={t}>#{t}</option>)}
        </select>
        <div class="seg" role="group" aria-label="Sort">
          {(['recent', 'name', 'sessions'] as Sort[]).map((s) => (
            <button key={s} aria-pressed={sort === s} onClick={() => setSort(s)}>{s === 'recent' ? 'Recent' : s === 'name' ? 'Name' : 'Sessions'}</button>
          ))}
        </div>
        <Switch on={showDone} onToggle={() => setShowDone(!showDone)} label="Show done" />
      </div>
      {err ? (
        <Empty title="Couldn't load projects"><span class="d">{err}</span></Empty>
      ) : !all ? (
        <div class="grid-cards">{[0, 1, 2, 3].map((i) => <div key={i} class="card proj-card"><Skel w="50%" h={16} /><Skel w="80%" /><Skel w="70%" /></div>)}</div>
      ) : !list.length ? (
        <Empty title={tag ? `No ${cls} projects tagged #${tag}` : `No ${cls} projects yet`} />
      ) : (
        <div class="grid-cards">{list.map((p) => <ProjectCard key={p.key} p={p} />)}</div>
      )}
    </div>
  );
}

function ProjectCard({ p }: { p: Project }) {
  const pinned = !!p.meta?.pinned;
  const t = p.topic;
  const open = t?.open_items?.length ?? t?.open_count ?? 0;
  const decisions = t?.open_items?.filter((i) => i.kind === 'decision').length ?? t?.decision_count ?? 0;
  const accounts = Object.keys(p.accounts || {});
  const summary = t?.summary || p.latest?.summary || p.latest?.last_prompt;
  const go = () => navigate(href('project', p.key));
  return (
    <div class="card proj-card" role="link" tabIndex={0} onClick={go} onKeyDown={(e) => e.key === 'Enter' && go()} style={p.meta?.done ? 'opacity:.7' : undefined}>
      <div style="display:flex;align-items:center;gap:8px">
        <a class="name" href={href('project', p.key)} style="flex:1;min-width:0" onClick={(e) => e.stopPropagation()}>{p.project || '(no project)'}</a>
        {p.meta?.done && <span class="pill ended sm">done</span>}
        <Star on={pinned} onToggle={() => saveMeta('project', p.key, { pinned: !pinned }, true)} />
      </div>
      <div class="xsmall muted" style="display:flex;flex-wrap:wrap;gap:4px 10px">
        <span>{ago(p.last)}</span>
        <span>{p.sessions} session{p.sessions === 1 ? '' : 's'}</span>
        {accounts.length > 0 && <span class="mono">{accounts.join(', ')}</span>}
        {p.open_prs > 0 && <span>{p.open_prs} open PR{p.open_prs === 1 ? '' : 's'}</span>}
      </div>
      {Object.keys(p.live).length > 0 && (
        <div style="display:flex;gap:6px;flex-wrap:wrap">
          {Object.entries(p.live).map(([st, n]) => <StatusPill key={st} status={st as never} sm label={`${n} ${st}`} />)}
        </div>
      )}
      {summary && <p class="clamp3">{summary}</p>}
      {(open > 0 || (p.meta?.tags.length ?? 0) > 0) && (
        <div style="display:flex;flex-wrap:wrap;gap:6px;align-items:center">
          {open > 0 && <span class="small muted">{open} open item{open === 1 ? '' : 's'}</span>}
          {decisions > 0 && <span class="reason decision">{decisions} decision{decisions === 1 ? '' : 's'}</span>}
          {(p.meta?.tags || []).map((t) => <span key={t} class="tag">#{t}</span>)}
        </div>
      )}
    </div>
  );
}
