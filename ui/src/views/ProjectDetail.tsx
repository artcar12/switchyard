import { useEffect, useRef, useState } from 'preact/hooks';
import { api, ApiError, type Meta, type ProjectDetail as ProjectDetailData, type SummaryStatus, type Topic } from '../api';
import { saveMeta } from '../actions';
import { Empty, PrChip, PrVerdict, Skel, Star, StatusPill, TagEditor } from '../components/ui';
import { ClsToggle } from '../components/session';
import { ago, clock, dateTime, toMs } from '../format';
import { href } from '../router';
import { bump, dataVersion, drawerStore, liveStore, loadedProject, projectStore, toast, useStore } from '../state';
import { SUMMARY_POLL_MS, branchCounts, lastUsed, refusal, summaryView, timeline } from './model';
import { refOf } from '../registry';

export function ProjectDetail({ pkey }: { pkey: string }) {
  const ver = useStore(dataVersion);
  useStore(liveStore);
  const [data, setData] = useState<ProjectDetailData | null>(null);
  const [err, setErr] = useState<{ status: number; msg: string } | null>(null);
  const [note, setNote] = useState<string | null>(null);
  // A summary start or switch on its way; `tick` refetches while a run is in progress.
  const [busy, setBusy] = useState(false);
  // The last Re-run or switch refusal, with its code, until the next one of those works.
  const [refused, setRefused] = useState<{ code: string | null; text: string } | null>(null);
  const [tick, setTick] = useState(0);
  const wasRunning = useRef(false);

  // Another project: drop the last one's page and run state.
  useEffect(() => {
    setData(null);
    setNote(null);
    setRefused(null);
    wasRunning.current = false;
  }, [pkey]);

  useEffect(() => {
    let off = false;
    api.project(pkey).then((r) => {
      if (off) return;
      setData(r);
      setErr(null);
      projectStore.set({ key: r.project.key, project: r.project.project, class: r.project.class });
    })
      .catch((e) => !off && setErr({ status: e instanceof ApiError ? e.status : 0, msg: e.message }));
    return () => { off = true; };
  }, [pkey, ver, tick]);

  // While a summary run is in progress, ask again now and then (its end also sends `changed`);
  // say so once it has ended.
  const sumRunning = !!data?.summary.running;
  useEffect(() => {
    if (wasRunning.current && !sumRunning && data) {
      if (data.summary.failure) toast(`Summary failed: ${data.summary.failure.error}`, true);
      else toast('Summary updated');
    }
    // A run started (here or in another window) or ended: an older refusal no longer applies.
    if (sumRunning || wasRunning.current) setRefused(null);
    wasRunning.current = sumRunning;
    if (!sumRunning) return;
    const t = setTimeout(() => setTick((n) => n + 1), SUMMARY_POLL_MS);
    return () => clearTimeout(t);
  }, [data]);

  const p = data?.project;

  if (err) {
    return (
      <div class="page narrow">
        <Empty title={err.status === 404 ? 'No such project' : "Couldn't load the project"}>
          <span class="d">{err.msg}</span>
          <a class="btn" href={href('projects', loadedProject(pkey)?.class)}>Back to projects</a>
        </Empty>
      </div>
    );
  }
  if (!data || !p) {
    return (
      <div class="page">
        <Skel w={240} h={22} />
        <div class="proj-grid"><div class="panel" style="padding:16px;display:flex;flex-direction:column;gap:10px"><Skel w="90%" /><Skel w="70%" /><Skel w="80%" /></div><div class="panel" style="height:200px" /></div>
      </div>
    );
  }

  const meta: Meta = p.meta || { pinned: false, done: false, tags: [], note: '', updated: null };
  const topic = p.topic;
  const noteVal = note ?? meta.note;
  const liveById = new Map((liveStore.get().data?.sessions || []).map((s) => [refOf(s), s]));

  const sv = summaryView(data.summary, topic);
  const withSummary = (summary: SummaryStatus) => setData((d) => (d ? { ...d, summary } : d));
  const rerun = async () => {
    setBusy(true);
    try {
      withSummary(await api.summarize(p.key));
      setRefused(null);
    } catch (e) {
      const r = refusal(e);
      // Started from another window: follow that run. Other refusals show with their code; the
      // ones kept as the last failure (no_template, ...) show there after the refetch.
      if (r.code !== 'already_running') {
        setRefused(r);
        toast(`Re-run refused: ${r.text}`, true);
      }
      setTick((n) => n + 1);
    } finally {
      setBusy(false);
    }
  };
  const toggle = async () => {
    setBusy(true);
    try {
      withSummary(await api.setSummary(p.key, !data.summary.enabled));
      setRefused(null);
      bump();
    } catch (e) {
      const r = refusal(e);
      setRefused(r);
      toast(`Couldn't change the summary switch: ${r.text}`, true);
    } finally {
      setBusy(false);
    }
  };

  // Sessions over time: grouped by day, newest first.
  const days = timeline(data.sessions);
  const branches = branchCounts(data.sessions);

  return (
    <div class="page">
      <div style="display:flex;flex-direction:column;gap:10px">
        <a class="linkish desk-only" href={href('projects', p.class)}>‹ {p.class === 'work' ? 'Work' : 'Personal'} projects</a>
        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px 12px">
          <h1 style="font-size:22px;overflow-wrap:anywhere">{p.project || p.key}</h1>
          <ClsToggle pkey={p.key} cls={p.class} override={p.override} big tooling={p.tooling} />
          {meta.done && <span class="pill ended">done</span>}
          <Star on={meta.pinned} onToggle={() => saveMeta('project', p.key, { pinned: !meta.pinned }, true)} />
          <span style="flex:1" />
          <button class={`btn${meta.done ? '' : ' primary'}`} onClick={() => saveMeta('project', p.key, { done: !meta.done })}>
            {meta.done ? 'Reopen' : 'Mark done'}
          </button>
        </div>
        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:6px 14px" class="small muted">
          <span>{p.sessions} sessions</span>
          <span>first {dateTime(p.first)}</span>
          <span>last {ago(p.last)}</span>
          <span class="mono">{Object.entries(p.accounts || {}).map(([a, n]) => `${a} (${n})`).join(', ')}</span>
          <TagEditor tags={meta.tags} onChange={(tags) => saveMeta('project', p.key, { tags }, true)} />
        </div>
      </div>

      <div class="proj-grid">
        <div style="display:flex;flex-direction:column;gap:18px;min-width:0">
          <section class="panel">
            <div class="panel-head">
              <h2>Summary</h2>
              <span class="faint xsmall">{sv.line}</span>
              <span style="flex:1" />
              <label class="small" style="display:flex;align-items:center;gap:6px" title="Summaries send this project's recent sessions to a CLI agent">
                <input type="checkbox" checked={data.summary.enabled} disabled={busy} onChange={toggle} />
                Summaries
              </label>
              <button class="btn sm" onClick={rerun} disabled={busy || !sv.canRun}>{data.summary.running ? 'Running…' : 'Re-run'}</button>
            </div>
            <div style="padding:14px 16px;display:flex;flex-direction:column;gap:14px">
              {refused && refused.code !== data.summary.failure?.code && (
                <span class="xsmall outcome-err">Refused: {refused.text}</span>
              )}
              {sv.failure && <span class="xsmall outcome-err">Last run failed: {sv.failure}</span>}
              {topic ? <TopicBody t={topic} /> : (
                <span class="muted small">{p.latest?.summary || 'No summary has been made for this project yet.'}</span>
              )}
            </div>
          </section>

          <section class="panel">
            <div class="panel-head"><h2>Timeline</h2><span class="faint xsmall">{data.sessions.length} sessions</span></div>
            <div style="padding:0 16px 10px">
              {days.map(([label, rows]) => (
                <div key={label} class="timeline-day">
                  <div class="eyebrow">{label}</div>
                  {rows.map((s) => {
                    const lv = liveById.get(refOf(s));
                    const st = lv ? (lv.stale ? 'stale' : lv.status) : s.status;
                    return (
                      <div key={refOf(s)} class="tl-item">
                        <div class="tl-rail"><span class={`d ${st || ''}`} /><span class="l" /></div>
                        <div class="tl-body" role="button" tabIndex={0} onClick={() => drawerStore.set(s)} onKeyDown={(e) => e.key === 'Enter' && drawerStore.set(s)}>
                          <span class="tt">{s.title || '(untitled)'}</span>
                          {st && <StatusPill status={st} sm />}
                          {s.meta?.pinned && <span aria-label="Pinned">★</span>}
                          {(s.prs || []).slice(0, 2).map((pr, i) => <PrChip key={i} pr={pr} />)}
                          <PrVerdict finished={s.pr_finished} />
                          <div class="meta">
                            <span>{lastUsed(s) ? clock(lastUsed(s)!) : '—'}</span>
                            {s.account && <span>{s.account}</span>}
                            {s.branch && <span>{s.branch}</span>}
                            {s.turns != null && <span>{s.turns} turns</span>}
                            {(s.meta?.tags || []).map((t) => <span key={t}>#{t}</span>)}
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              ))}
            </div>
          </section>
        </div>

        <aside style="display:flex;flex-direction:column;gap:14px;min-width:0">
          <section class="panel">
            <div class="panel-head"><h2>Notes</h2></div>
            <div style="padding:12px;display:flex;flex-direction:column;gap:8px">
              <textarea class="input" rows={5} value={noteVal} placeholder="Notes for this project" onInput={(e) => setNote((e.target as HTMLTextAreaElement).value)} />
              <div style="display:flex;gap:8px;align-items:center">
                <span class="faint xsmall">{meta.updated ? `saved ${ago(meta.updated)}` : ''}</span>
                <span style="flex:1" />
                <button class="btn sm" disabled={noteVal === meta.note} onClick={async () => { if (await saveMeta('project', p.key, { note: noteVal })) setNote(null); }}>Save</button>
              </div>
            </div>
          </section>
          <section class="panel">
            <div class="panel-head"><h2>Branches</h2></div>
            <div style="padding:12px;display:flex;flex-direction:column;gap:6px">
              {branches.length ? branches.map(([b, n]) => (
                <div key={b} style="display:flex;gap:8px;align-items:center" class="small">
                  <span class="mono" style="flex:1;min-width:0;overflow-wrap:anywhere">{b}</span><span class="faint">{n}</span>
                </div>
              )) : <span class="faint small">None</span>}
            </div>
          </section>
          {p.prs.length > 0 && (
            <section class="panel">
              <div class="panel-head"><h2>Pull requests</h2></div>
              <div style="padding:12px;display:flex;flex-wrap:wrap;gap:6px;align-items:center">{p.prs.map((pr, i) => <PrChip key={i} pr={pr} />)}<PrVerdict finished={p.pr_finished} /></div>
            </section>
          )}
        </aside>
      </div>
    </div>
  );
}

function TopicBody({ t }: { t: Topic }) {
  return (
    <>
      {t.summary && <p class="text-block sum" style="margin:0">{t.summary}</p>}
      {!!t.highlights?.length && (
        <div style="display:flex;flex-direction:column;gap:6px">
          <span class="eyebrow">Highlights</span>
          <ul style="margin:0;padding-left:18px;display:flex;flex-direction:column;gap:4px">{t.highlights.map((h, i) => <li key={i}>{h}</li>)}</ul>
        </div>
      )}
      {!!t.open_items?.length && (
        <div style="display:flex;flex-direction:column;gap:4px">
          <span class="eyebrow">Open items</span>
          {t.open_items.map((it, i) => (
            <div key={i} class={`open-item${it.kind === 'decision' ? ' mine' : ''}`}>
              <span class="box" aria-hidden="true" />
              <span style="flex:1 1 240px">{it.text}</span>
              {it.kind === 'decision' && <span class="reason decision">decision</span>}
              {it.waiting_on && <span class="faint xsmall">waiting on {it.waiting_on}</span>}
              {toMs(it.since) && <span class="faint xsmall">since {ago(toMs(it.since))}</span>}
              {(it.sessions ?? []).slice(0, 3).map((s, j) => (
                <button key={`${s.provider}:${s.id}`} class="btn sm" title="Show the session this item came from" onClick={() => drawerStore.set({ id: s.id, provider: s.provider })}>
                  {j === 0 ? 'Session' : `Session ${j + 1}`}
                </button>
              ))}
            </div>
          ))}
        </div>
      )}
      {!!t.decisions?.length && (
        <div style="display:flex;flex-direction:column;gap:6px">
          <span class="eyebrow">Decisions</span>
          <ul style="margin:0;padding-left:18px;display:flex;flex-direction:column;gap:4px">
            {t.decisions.map((d, i) => <li key={i}>{d}</li>)}
          </ul>
        </div>
      )}
    </>
  );
}
