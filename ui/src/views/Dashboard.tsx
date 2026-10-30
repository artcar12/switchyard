import { useEffect, useState } from 'preact/hooks';
import type { LiveRow, LiveResponse, OpenItem } from '../api';
import { saveMeta } from '../actions';
import { AccountBadge, ClassChip, Empty, HoldChip, PrChip, PrVerdict, Skel, Star, StatusPill } from '../components/ui';
import { LinkedSession, OpenBtn, ProjectLink, errorLine } from '../components/session';
import { ago, clock, waitAge } from '../format';
import { href } from '../router';
import { loadSettings, settingsStore } from '../settings/store';
import { dataVersion, drawerStore, liveStore, useStore } from '../state';
import { itemSession, lastUsed, needs, shownLive, type Need, type ProjectNeed } from './model';
import { providerList, refOf } from '../registry';
import { childCounts, childText } from '../panel/model';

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
            <ClassChip cls={s.class} tooling={s.tooling} />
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
  return <ProjectNeedRow p={n.p} waited={waited} />;
}

/** An open item's text: a button opening its newest session when it names one. */
function ItemText({ it }: { it: OpenItem }) {
  const s = itemSession(it);
  if (!s) return <span class="detail" title={it.text}>{it.text}</span>;
  return <button class="detail item-link" title={`${it.text}\nOpens the session it came from`} onClick={() => drawerStore.set(s)}>{it.text}</button>;
}

/** One summarised project's open items: the first decision (else the first item) on the row,
 *  the rest behind a toggle. */
function ProjectNeedRow({ p, waited }: { p: ProjectNeed; waited: string }) {
  const [open, setOpen] = useState(false);
  const top = p.top;
  const more = p.items.length - 1;
  const count = `${p.items.length} open item${p.items.length === 1 ? '' : 's'}`;
  return (
    <>
      <div class="need">
        <div class="age"><b>{waited || '—'}</b><span>{waited ? 'open' : 'open item'}</span></div>
        <div class="who">
          <a class="need-title" href={href('project', p.key)}>{p.key}</a>
          <div class="repo-line">
            <span>{count}{p.decisions ? ` · ${p.decisions} decision${p.decisions === 1 ? '' : 's'}` : ''}</span>
            {top.waiting_on && <><span class="sep">·</span><span>waiting on {top.waiting_on}</span></>}
          </div>
        </div>
        <div class="what">
          <span class={`reason ${top.kind}`}>{top.kind === 'decision' ? 'decision needed' : 'open item'}</span>
          <ItemText it={top} />
        </div>
        <div class="act">
          {more > 0 && (
            <button class="btn sm ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
              {open ? 'Hide' : `+${more} more`}
            </button>
          )}
          <a class="btn sm" href={href('project', p.key)}>View</a>
        </div>
      </div>
      {open && (
        <div class="need-items">
          {p.items.slice(1).map((it, i) => (
            <div key={i} class="need-item">
              <span class={`reason ${it.kind}`}>{it.kind === 'decision' ? 'decision' : 'task'}</span>
              <ItemText it={it} />
              {it.waiting_on && <span class="faint xsmall">waiting on {it.waiting_on}</span>}
            </div>
          ))}
        </div>
      )}
    </>
  );
}

/** A live card (SY-45 adds the session that started it, and its busy and waiting children). */
function LiveCard({ s, now, kids }: { s: LiveRow; now: number; kids: string | null }) {
  const pinned = !!s.meta?.pinned;
  const activity = s.summary || s.last_reply || s.last_prompt;
  return (
    <div class="card live-card">
      <div class="top">
        <StatusPill status={s.status} />
        <ClassChip cls={s.class} tooling={s.tooling} />
        <HoldChip meta={s.meta} />
        {kids && <span class="kids-chip" title="Sessions it started that are busy or waiting">{kids}</span>}
        {s.status === 'waiting' && s.waiting_for && <span class="faint xsmall mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{s.waiting_for}</span>}
        {s.status === 'error' && <span class="xsmall outcome-err">{errorLine(s, clock)}</span>}
        <span style="flex:1" />
        <Star on={pinned} onToggle={() => saveMeta('session', refOf(s), { pinned: !pinned }, true)} />
      </div>
      <button class="title" onClick={() => drawerStore.set(s)}>{s.title || '(untitled)'}</button>
      {s.parent && <div class="parent-line"><span class="faint xsmall">Started from</span><LinkedSession l={s.parent} /></div>}
      <div class="repo-line">
        <ProjectLink pkey={s.project_key}>{s.project || '(no project)'}</ProjectLink>
        {s.branch && <><span class="sep">/</span><span>{s.branch}</span></>}
        {(s.prs || []).slice(0, 3).map((p, i) => <PrChip key={i} pr={p} />)}
        <PrVerdict finished={s.pr_finished} />
      </div>
      {activity && <p class="clamp2">{activity}</p>}
      <div class="card-foot">
        <AccountBadge account={s.account} sm />
        <span class="faint xsmall">{ago(lastUsed(s) ?? s.status_since, now)}</span>
        <span style="flex:1" />
        <OpenBtn s={s} />
      </div>
    </div>
  );
}

export function Dashboard() {
  const live = useStore(liveStore);
  const ver = useStore(dataVersion);
  // The Live status tab's "hide idle after" applies to the live list.
  const hideIdleS = useStore(settingsStore).saved?.hide_idle_after_s;
  useEffect(() => { loadSettings(); }, [ver]);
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
  const { shown, hidden } = shownLive(d.sessions, now, hideIdleS);
  const kids = childCounts(d.sessions.filter((s) => !s.stale));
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
        {list.length ? list.map((n) => <NeedRow key={n.kind === 'project' ? `p:${n.p.key}` : `${n.kind}:${n.s.provider}:${n.s.id}`} n={n} now={now} />) : (
          <div class="need"><span class="muted">Nothing is waiting on you.</span></div>
        )}
      </section>

      <section style="display:flex;flex-direction:column;gap:10px" aria-label="Live sessions">
        <div class="section-head">
          <span class="n">Live sessions</span>
          <span class="faint small">
            {d.sessions.filter((s) => !s.stale).length} live
            {hidden > 0 && <> · <a href={href('settings', 'live')} title="Live status settings">{hidden} quiet idle hidden</a></>}
          </span>
          <span class="rule" />
        </div>
        {shown.length ? (
          <div class="grid-cards">{shown.map((s) => <LiveCard key={refOf(s)} s={s} now={now} kids={childText(kids.get(refOf(s)) ?? { busy: 0, waiting: 0 })} />)}</div>
        ) : hidden ? (
          <Empty title="Only quiet idle sessions"><span class="d">Idle sessions quiet for longer than the Live status setting are hidden.</span></Empty>
        ) : (
          <Empty title="No live sessions"><span class="d">{providerList() ? `Sessions from ${providerList()} show up here while they run.` : 'Sessions show up here while they run.'}</span></Empty>
        )}
      </section>
    </div>
  );
}
