import { useEffect, useState } from 'preact/hooks';
import { api, type AnySession, type Cls, type Meta } from '../api';
import { saveMeta } from '../actions';
import { ClassChip, CopyBtn, PrChip, StatusPill, Star, TagEditor, useEscape } from '../components/ui';
import { ClsToggle, OpenBtn, errorLine, keyOf, projectKeyOf } from '../components/session';
import { clock, dateTime, ago } from '../format';
import { href } from '../router';
import { dataVersion, drawerStore, liveStore, useStore } from '../state';

const EMPTY_META: Meta = { pinned: false, done: false, tags: [], note: '' };

/** Copyable mono value. */
const Mv = ({ v }: { v: string }) => (
  <span class="mv">{v}<CopyBtn text={v} /></span>
);

function Outcome({ s }: { s: AnySession }) {
  if (s.outcome == null) return <span class="faint">not reported</span>;
  if (s.outcome === 'ok') return <span>ok</span>;
  if (s.outcome === 'interrupted') return <span>interrupted</span>;
  return <span class="outcome-err">error · {errorLine(s, clock)}</span>;
}

export function SessionDrawer() {
  const base = useStore(drawerStore);
  useStore(liveStore);
  const ver = useStore(dataVersion);
  const [loaded, setLoaded] = useState<{ row: AnySession; override: Cls | null } | null>(null);
  const [note, setNote] = useState('');
  const close = () => drawerStore.set(null);
  useEscape(!!base, close);

  // The list rows don't carry everything (no single-session route yet), so fill in from the project's rows.
  useEffect(() => {
    if (!base) { setLoaded(null); return; }
    let off = false;
    const key = base.project_key || (base.class ? keyOf(base) : null);
    if (key) {
      api.project(key).then((r) => {
        const row = r.sessions.find((x) => x.id === base.id);
        if (!off && row) setLoaded({ row, override: r.project.override ?? null });
      }).catch(() => {});
    }
    return () => { off = true; };
  }, [base?.id, ver]);

  // Only the row fetched for this session counts (the drawer can switch sessions while a fetch is out).
  const full = loaded && base && loaded.row.id === base.id ? loaded.row : null;
  const override = full ? loaded!.override : null;
  useEffect(() => { setNote(full?.meta?.note ?? base?.meta?.note ?? ''); }, [base?.id, full?.meta?.note]);

  if (!base) return null;
  const liveRow = liveStore.get().data?.sessions.find((x) => x.id === base.id);
  const s: AnySession = { ...base, ...(full || {}), ...(liveRow || {}) };
  if (full?.meta !== undefined) s.meta = full.meta;
  const meta = s.meta || EMPTY_META;
  const status = liveRow ? (liveRow.stale ? 'stale' : liveRow.status) : 'ended';
  const pkey = projectKeyOf(s);
  const branches = [...new Set([s.branch, ...(s.prs || []).map((p) => p.branch)].filter(Boolean))] as string[];

  return (
    <>
      <div class="scrim" onClick={close} />
      <aside class="drawer sheet" role="dialog" aria-modal="true" aria-label="Session">
        <div class="dr-head">
          <div style="display:flex;align-items:center;gap:8px">
            <StatusPill status={status} />
            <ClassChip cls={s.class} />
            {override && <span class="manual" title="The project's class was set by hand">manual</span>}
            {status === 'waiting' && s.waiting_for && <span class="faint xsmall mono">{s.waiting_for}</span>}
            <span style="flex:1" />
            <button class="x-btn" aria-label="Close" onClick={close}>×</button>
          </div>
          <h2>{s.title || '(untitled)'}</h2>
          <div class="repo-line">
            <a href={href('project', pkey)} onClick={close}>{s.project || '(no project)'}</a>
            {s.branch && <><span class="sep">/</span><span>{s.branch}</span></>}
          </div>
          <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px">
            <OpenBtn s={s} sm={false} />
            <Star on={meta.pinned} onToggle={() => saveMeta('session', s.id, { pinned: !meta.pinned }, true)} />
            <span style="flex:1" />
            <ClsToggle pkey={pkey} cls={s.class} override={override} big />
          </div>
        </div>
        <div class="dr-body">
          <dl class="kv">
            <dt>Session ID</dt><dd><Mv v={s.id} /></dd>
            {s.host_session_id && <><dt>Desktop ID</dt><dd><Mv v={s.host_session_id} /></dd></>}
            {s.provider && <><dt>Agent</dt><dd>{s.provider}</dd></>}
            <dt>Account</dt><dd class="mono">{s.account || '—'}</dd>
            {s.kind && <><dt>Kind</dt><dd>{s.kind}</dd></>}
            <dt>Created</dt><dd>{dateTime(s.created)}</dd>
            <dt>Last activity</dt><dd>{dateTime(s.last)} <span class="faint">· {ago(s.last)}</span></dd>
            <dt>Turns</dt><dd>{s.turns ?? '—'}</dd>
            <dt>Outcome</dt><dd><Outcome s={s} /></dd>
            {status === 'error' && s.outcome == null && <><dt>Live error</dt><dd class="outcome-err">{errorLine(s, clock)}</dd></>}
            <dt>Branches</dt><dd>{branches.length ? branches.map((b) => <span key={b} class="badge sm">{b}</span>) : '—'}</dd>
            <dt>PRs</dt><dd>{s.prs?.length ? s.prs.map((p, i) => <PrChip key={i} pr={p} />) : '—'}</dd>
            <dt>Tags</dt>
            <dd><TagEditor tags={meta.tags} onChange={(tags) => saveMeta('session', s.id, { tags }, true)} /></dd>
          </dl>

          <div style="display:flex;flex-direction:column;gap:6px">
            <span class="eyebrow">Note</span>
            <textarea
              class="input"
              rows={3}
              value={note}
              placeholder="A note for yourself"
              onInput={(e) => setNote((e.target as HTMLTextAreaElement).value)}
              onBlur={() => { if (note !== meta.note) saveMeta('session', s.id, { note }); }}
            />
          </div>

          {s.summary && <Block label="Summary" text={s.summary} sum />}
          {s.first_prompt && <Block label="First prompt" text={s.first_prompt} />}
          {s.last_prompt && s.last_prompt !== s.first_prompt && <Block label="Last prompt" text={s.last_prompt} />}
          {s.last_reply && <Block label="Last reply" text={s.last_reply} />}
        </div>
      </aside>
    </>
  );
}

function Block({ label, text, sum }: { label: string; text: string; sum?: boolean }) {
  return (
    <div style="display:flex;flex-direction:column;gap:6px">
      <span class="eyebrow">{label}</span>
      <p class={`text-block${sum ? ' sum' : ''}`}>{text}</p>
    </div>
  );
}
