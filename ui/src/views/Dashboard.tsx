import type { LiveRow, LiveResponse, OpenItem } from '../api';
import { saveMeta } from '../actions';
import { AccountBadge, ClassChip, Empty, PrChip, Skel, Star, StatusPill } from '../components/ui';
import { OpenBtn, ProjectLink, errorLine } from '../components/session';
import { ago, clock, toMs, waitAge } from '../format';
import { href } from '../router';
import { drawerStore, liveStore, useStore } from '../state';

type Need =
  | { kind: 'wait'; since: number | null; s: LiveRow }
  | { kind: 'err'; since: number | null; s: LiveRow }
  | { kind: 'decision' | 'task'; since: number | null; it: OpenItem };

const projName = (key: string) => {
  const p = key.split(':').slice(1).join(':');
  return p === '-' ? '(no project)' : p;
};

function needs(d: LiveResponse): Need[] {
  const out: Need[] = [];
  for (const s of d.sessions) {
    if (s.stale) continue;
    if (s.status === 'waiting') out.push({ kind: 'wait', since: s.status_since ?? s.last ?? null, s });
    else if (s.status === 'error') out.push({ kind: 'err', since: s.status_since ?? s.last ?? null, s });
  }
  for (const it of d.open_items) {
    out.push({ kind: it.kind === 'decision' ? 'decision' : 'task', since: toMs(it.since), it });
  }
  // Longest wait first; open items with no date go last, decisions ahead of other items.
  const rank = { wait: 0, err: 0, decision: 1, task: 2 } as const;
  return out.sort((a, b) => {
    if (a.since != null && b.since != null) return a.since - b.since;
    if (a.since != null) return -1;
    if (b.since != null) return 1;
    return rank[a.kind] - rank[b.kind];
  });
}

function Counts({ d }: { d: LiveResponse }) {
  const live = d.sessions.filter((s) => !s.stale);
  const n = (st: string) => live.filter((s) => s.status === st).length;
  const items: [string, number, string][] = [
    ['waiting', n('waiting'), 'var(--wait)'],
    ['busy', n('busy'), 'var(--busy)'],
    ['idle', n('idle'), 'var(--idle)'],
    ['error', n('error'), 'var(--err)'],
  ];
  return (
    <div class="counts" aria-label="Live sessions">
      {items.map(([k, v, c]) => (
        <a key={k} href={href('sessions', undefined, { status: k })} style="display:inline-flex;align-items:center;gap:6px">
          <span class="cd" style={{ borderColor: c, background: v ? c : 'transparent' }} />
          <b>{v}</b> {k}
        </a>
      ))}
    </div>
  );
}

function NeedRow({ n, now }: { n: Need; now: number }) {
  const waited = n.since != null ? waitAge(Math.max(0, now - n.since)) : '';
  if (n.kind === 'wait' || n.kind === 'err') {
    const s = n.s;
    return (
      <div class="need">
        <div class="age"><b>{waited || '—'}</b><span>{n.kind === 'wait' ? 'waiting' : 'in error'}</span></div>
        <div class="who">
          <button class="need-title" onClick={() => drawerStore.set(s)}>{s.title || s.project || s.id.slice(0, 8)}</button>
          <div class="repo-line">
            <ClassChip cls={s.class} />
            <ProjectLink pkey={s.project_key}>{s.project || '(no project)'}</ProjectLink>
            {s.branch && <><span class="sep">/</span><span>{s.branch}</span></>}
            <AccountBadge account={s.account} sm />
          </div>
        </div>
        <div class="what">
          {n.kind === 'wait' ? (
            <>
              <span class="reason wait">waiting</span>
              <code class="detail">{s.waiting_for || 'input'}</code>
            </>
          ) : (
            <>
              <span class="reason err">error</span>
              <span class="detail outcome-err">{errorLine(s, clock)}</span>
            </>
          )}
        </div>
        <div class="act"><OpenBtn s={s} /></div>
      </div>
    );
  }
  const it = n.it;
  return (
    <div class="need">
      <div class="age"><b>{waited || '—'}</b><span>{waited ? 'open' : 'open item'}</span></div>
      <div class="who">
        <a class="need-title" href={href('project', it.project_key)}>{projName(it.project_key)}</a>
        <div class="repo-line">
          <ClassChip cls={it.project_key.split(':')[0] as 'work' | 'personal'} />
          {it.waiting_on && <span>waiting on {it.waiting_on}</span>}
        </div>
      </div>
      <div class="what">
        <span class={`reason ${n.kind}`}>{n.kind === 'decision' ? 'decision needed' : 'open item'}</span>
        <span class="detail" title={it.text}>{it.text}</span>
      </div>
      <div class="act"><a class="btn sm" href={href('project', it.project_key)}>View</a></div>
    </div>
  );
}

function LiveCard({ s, now }: { s: LiveRow; now: number }) {
  const pinned = !!s.meta?.pinned;
  const activity = s.summary || s.last_reply || s.last_prompt;
  return (
    <div class="card live-card">
      <div class="top">
        <StatusPill status={s.status} />
        <ClassChip cls={s.class} />
        {s.status === 'waiting' && s.waiting_for && <span class="faint xsmall mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{s.waiting_for}</span>}
        {s.status === 'error' && <span class="xsmall outcome-err">{errorLine(s, clock)}</span>}
        <span style="flex:1" />
        <Star on={pinned} onToggle={() => saveMeta('session', s.id, { pinned: !pinned }, true)} />
      </div>
      <button class="title" onClick={() => drawerStore.set(s)}>{s.title || '(untitled)'}</button>
      <div class="repo-line">
        <ProjectLink pkey={s.project_key}>{s.project || '(no project)'}</ProjectLink>
        {s.branch && <><span class="sep">/</span><span>{s.branch}</span></>}
        {(s.prs || []).slice(0, 3).map((p, i) => <PrChip key={i} pr={p} />)}
      </div>
      {activity && <p class="clamp2">{activity}</p>}
      <div class="card-foot">
        <AccountBadge account={s.account} sm />
        <span class="faint xsmall">{ago(s.last ?? s.status_since, now)}</span>
        <span style="flex:1" />
        <OpenBtn s={s} />
      </div>
    </div>
  );
}

export function Dashboard() {
  const live = useStore(liveStore);
  const d = live.data;
  if (!d) {
    return (
      <div class="page">
        <div class="page-head"><h1 class="desk-only">Dashboard</h1></div>
        {live.error ? (
          <Empty title="No live data"><span class="d">The backend didn't answer: {live.error}</span></Empty>
        ) : (
          <>
            <Skel w={320} h={14} />
            <div class="panel"><div style="padding:16px;display:flex;flex-direction:column;gap:12px"><Skel w="60%" /><Skel w="80%" /><Skel w="40%" /></div></div>
            <div class="grid-cards">{[0, 1, 2].map((i) => <div key={i} class="card live-card"><Skel w="40%" /><Skel w="80%" h={16} /><Skel w="60%" /></div>)}</div>
          </>
        )}
      </div>
    );
  }
  const now = live.lastOk && d.now ? d.now + (Date.now() - live.lastOk) : Date.now();
  const list = needs(d);
  return (
    <div class="page">
      <div class="page-head">
        <h1 class="desk-only">Dashboard</h1>
        <Counts d={d} />
      </div>

      <section class="panel" aria-label="Needs you">
        <div class="needs-head">
          <span class="needs-label">Needs you · {list.length}</span>
          <span class="small" style="color:var(--wait-ink)">Longest wait first</span>
        </div>
        {list.length ? list.map((n, i) => <NeedRow key={i} n={n} now={now} />) : (
          <div class="need"><span class="muted">Nothing is waiting on you.</span></div>
        )}
      </section>

      <section style="display:flex;flex-direction:column;gap:10px" aria-label="Live sessions">
        <div class="section-head">
          <span class="n">Live sessions</span>
          <span class="faint small">{d.sessions.filter((s) => !s.stale).length} live</span>
          <span class="rule" />
        </div>
        {d.sessions.length ? (
          <div class="grid-cards">{d.sessions.map((s) => <LiveCard key={s.id} s={s} now={now} />)}</div>
        ) : (
          <Empty title="No live sessions"><span class="d">Sessions from Claude Code, opencode and agy show up here while they run.</span></Empty>
        )}
      </section>
    </div>
  );
}
