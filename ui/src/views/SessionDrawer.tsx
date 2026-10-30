import { Fragment } from 'preact';
import { useEffect, useRef, useState } from 'preact/hooks';
import { api, HOLD_NOTE_MAX, type AnySession, type Meta, type ProseTurn, type SessionDetail } from '../api';
import { saveMeta } from '../actions';
import { ClassChip, CopyBtn, HoldChip, PrChip, PrVerdict, Star, StatusPill, TagEditor, useEscape } from '../components/ui';
import { ClsToggle, LinkedSession, OpenBtn, ProjectLink, errorLine } from '../components/session';
import { clock, dateTime, ago } from '../format';
import { dataVersion, drawerStore, liveStore, toast, useStore } from '../state';
import { detailKey, drawerLinks, drawerView, isFor, lastUsed, omittedNote, showsLiveError, turnRuns, withRowOf } from './model';
import { providerInfo, providerName, refOf } from '../registry';

const EMPTY_META: Meta = { pinned: false, done: false, tags: [], note: '', updated: null };

/** Copyable mono value. */
const Mv = ({ v }: { v: string }) => (
  <span class="mv">{v}<CopyBtn text={v} /></span>
);

function Outcome({ s }: { s: AnySession }) {
  if (s.outcome === 'error') return <span class="outcome-err">error · {errorLine(s, clock)}</span>;
  return <span>{s.outcome ?? '—'}</span>;
}

export function SessionDrawer() {
  const base = useStore(drawerStore);
  const liveData = useStore(liveStore).data;
  const ver = useStore(dataVersion);
  const [detail, setDetail] = useState<SessionDetail | null>(null);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [note, setNote] = useState('');
  const close = () => drawerStore.set(null);
  useEscape(!!base, close);
  const liveRow = base ? liveData?.sessions.find((x) => x.id === base.id && (!base.provider || x.provider === base.provider)) : undefined;
  // Only the detail fetched for this session counts (the drawer can switch sessions while a fetch is out).
  const mine = base && isFor(detail, base) ? detail : null;
  const key = base ? detailKey(base.id, base.provider, liveRow, mine?.session) : null;
  // The key the held turns were read for.
  const readFor = useRef<string | null>(null);

  // The full row, the project's flip and the session's turns (GET /api/sessions/{id}), read again
  // only when this session's own row moves: each read goes through its transcript.
  useEffect(() => {
    setLoadErr(null);
    if (!base) { setDetail(null); readFor.current = null; return; }
    if (key === readFor.current) return;
    let off = false;
    const live = liveRow;
    api.session(base.id, base.provider).then((d) => {
      if (off) return;
      // A live session's key comes from its live row; another's from the row just read.
      readFor.current = live ? key : detailKey(base.id, base.provider, undefined, d.session);
      setDetail(d);
    }).catch((e) => { if (!off) setLoadErr((e as Error).message || 'failed'); });
    return () => { off = true; };
  }, [key]);

  // Any other data change (meta, the project's flip): the row without its turns.
  useEffect(() => {
    if (!base || !ver) return;
    let off = false;
    api.session(base.id, base.provider, false).then((d) => { if (!off) setDetail((held) => withRowOf(held, d)); })
      .catch(() => { /* the held detail stays */ });
    return () => { off = true; };
  }, [ver]);

  useEffect(() => { setNote(mine?.session.meta?.note ?? base?.meta?.note ?? ''); }, [base?.id, mine?.session.meta?.note]);

  if (!base) return null;
  const { s, status } = drawerView(base, mine, liveRow);
  const override = mine?.override ?? null;
  const meta = s.meta || EMPTY_META;
  const pkey = s.project_key ?? null;
  // The meta key: `provider:id` (a search hit or a row always has its provider).
  const ref = s.provider ? refOf({ provider: s.provider, id: s.id }) : s.id;
  // Fields the provider labels for showing as they are (ProviderInfo.ext_labels).
  const ext = (providerInfo(s.provider)?.ext_labels ?? [])
    .map(([field, label]) => [label, (s as Record<string, unknown>)[field]] as const)
    .filter(([, v]) => typeof v === 'string' && v !== '');
  const links = drawerLinks(s, mine);
  const branches = [...new Set([s.branch, ...(s.prs || []).map((p) => p.branch)].filter(Boolean))] as string[];

  return (
    <>
      <div class="scrim" onClick={close} />
      <aside class="drawer sheet" role="dialog" aria-modal="true" aria-label="Session">
        <div class="dr-head">
          <div style="display:flex;align-items:center;gap:8px">
            <StatusPill status={status} />
            <ClassChip cls={s.class} tooling={s.tooling} />
            <HoldChip meta={meta} />
            {override && <span class="manual" title="The project's class was set by hand">manual</span>}
            {status === 'waiting' && s.waiting_for && <span class="faint xsmall mono">{s.waiting_for}</span>}
            <span style="flex:1" />
            <button class="x-btn" aria-label="Close" onClick={close}>×</button>
          </div>
          <h2>{s.title || '(untitled)'}</h2>
          <div class="repo-line">
            <ProjectLink pkey={pkey} onClick={close}>{s.project || '(no project)'}</ProjectLink>
            {s.branch && <><span class="sep">/</span><span>{s.branch}</span></>}
          </div>
          <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px">
            <OpenBtn s={s} sm={false} />
            <Star on={meta.pinned} onToggle={() => saveMeta('session', ref, { pinned: !meta.pinned }, true)} />
            <span style="flex:1" />
            {pkey && <ClsToggle pkey={pkey} cls={s.class} override={override} big />}
          </div>
        </div>
        <div class="dr-body">
          <dl class="kv">
            <dt>Session ID</dt><dd><Mv v={s.id} /></dd>
            {ext.map(([label, v]) => <Fragment key={label}><dt>{label}</dt><dd><Mv v={v as string} /></dd></Fragment>)}
            {s.provider && <><dt>Agent</dt><dd>{providerName(s.provider)}</dd></>}
            {(links.parent || links.missing) && (
              <>
                <dt>Started from</dt>
                <dd>{links.parent ? <LinkedSession l={links.parent} /> : <span class="faint">a session Switchyard doesn’t have (gone, or not read yet)</span>}</dd>
              </>
            )}
            <dt>Account</dt><dd class="mono">{s.account || '—'}</dd>
            {s.kind && <><dt>Kind</dt><dd>{s.kind}</dd></>}
            <dt>Created</dt><dd>{dateTime(s.created)}</dd>
            <dt>Last activity</dt><dd>{dateTime(lastUsed(s))} <span class="faint">· {ago(lastUsed(s))}</span></dd>
            <dt>Turns</dt><dd>{s.turns ?? '—'}</dd>
            <dt>Outcome</dt><dd><Outcome s={s} /></dd>
            {showsLiveError(status, s) && <><dt>Error</dt><dd class="outcome-err">{errorLine(s, clock)}</dd></>}
            <dt>Branches</dt><dd>{branches.length ? branches.map((b) => <span key={b} class="badge sm">{b}</span>) : '—'}</dd>
            <dt>PRs</dt><dd>{s.prs?.length ? <>{s.prs.map((p, i) => <PrChip key={i} pr={p} />)} <PrVerdict finished={s.pr_finished} /></> : '—'}</dd>
            <dt>Tags</dt>
            <dd><TagEditor tags={meta.tags} onChange={(tags) => saveMeta('session', ref, { tags }, true)} /></dd>
          </dl>

          {links.children.length > 0 && (
            <div style="display:flex;flex-direction:column;gap:6px" aria-label="Sessions it started">
              <span class="eyebrow">Sessions it started · {links.children.length}</span>
              {links.children.map((c) => <LinkedSession key={`${c.provider}:${c.id}`} l={c} />)}
            </div>
          )}

          <HoldEditor id={ref} meta={meta} />

          <div style="display:flex;flex-direction:column;gap:6px">
            <span class="eyebrow">Note</span>
            <textarea
              class="input"
              rows={3}
              value={note}
              placeholder="A note for yourself"
              onInput={(e) => setNote((e.target as HTMLTextAreaElement).value)}
              onBlur={() => { if (note !== meta.note) saveMeta('session', ref, { note }); }}
            />
          </div>

          {s.summary && <Block label="Summary" text={s.summary} sum />}
          <Conversation detail={mine} loadErr={loadErr} s={s} />
        </div>
      </aside>
    </>
  );
}

/** Hold or unhold the session (SY-42), with an optional note on what it waits on. Hold is a fresh
 *  hold (a blank note keeps one the session has, as from the CLI); a held session takes a new
 *  note with Save, which keeps its hold time. */
function HoldEditor({ id, meta }: { id: string; meta: Meta }) {
  const held = meta.held_at != null;
  const stored = meta.hold_note ?? '';
  const [note, setNote] = useState(stored);
  useEffect(() => { setNote(stored); }, [id, stored]);
  const hold = () => saveMeta('session', id, { held: true, ...(note.trim() ? { hold_note: note } : {}) });
  // Quiet: the reply says whether the hold was still there (it may have cleared itself since).
  const save = async () => {
    const m = await saveMeta('session', id, { hold_note: note }, true);
    if (m) toast(m.held_at != null ? 'Saved' : 'Not held any more');
  };
  const enter = held ? (note !== stored ? save : null) : hold;
  return (
    <div style="display:flex;flex-direction:column;gap:6px">
      <span class="eyebrow">Hold{held && <span class="faint"> · since {ago(meta.held_at)}</span>}</span>
      <div style="display:flex;align-items:center;gap:6px">
        <input
          class="input"
          style="flex:1;min-width:0"
          value={note}
          aria-label="What the session waits on"
          placeholder={held ? 'No note' : 'What it waits on (optional)'}
          onInput={(e) => setNote((e.target as HTMLInputElement).value)}
          maxLength={HOLD_NOTE_MAX}
          onKeyDown={(e) => { if (e.key === 'Enter' && enter) enter(); }}
        />
        {held && note !== stored && <button class="btn sm" onClick={save}>Save</button>}
        {held
          ? <button class="btn sm" onClick={() => saveMeta('session', id, { held: false })}>Unhold</button>
          : <button class="btn sm primary" onClick={hold}>Hold</button>}
      </div>
    </div>
  );
}

/** The session's turns from its provider; until they come (or if they can't be read), the
 *  prompts and reply the row carries. */
function Conversation({ detail, loadErr, s }: { detail: SessionDetail | null; loadErr: string | null; s: AnySession }) {
  const fallback = (
    <>
      {s.first_prompt && <Block label="First prompt" text={s.first_prompt} />}
      {s.last_prompt && s.last_prompt !== s.first_prompt && <Block label="Last prompt" text={s.last_prompt} />}
      {s.last_reply && <Block label="Last reply" text={s.last_reply} />}
    </>
  );
  if (!detail) {
    return (
      <>
        {loadErr && <span class="faint xsmall">Couldn't load the conversation: {loadErr}</span>}
        {fallback}
      </>
    );
  }
  if (detail.prose_error || !detail.prose.length) {
    return (
      <>
        <span class="faint xsmall">{detail.prose_error ? `The conversation couldn't be read: ${detail.prose_error}` : 'No conversation to show.'}</span>
        {fallback}
      </>
    );
  }
  const omitted = omittedNote(detail.prose_omitted);
  return (
    <div style="display:flex;flex-direction:column;gap:10px" aria-label="Conversation">
      <span class="eyebrow">Conversation</span>
      {omitted && <span class="faint xsmall">{omitted}</span>}
      {turnRuns(detail.prose).map((run, i) => <Run key={i} run={run} />)}
    </div>
  );
}

function Run({ run }: { run: ProseTurn[] }) {
  const user = run[0].role === 'user';
  const at = run[0].at;
  return (
    <div style="display:flex;flex-direction:column;gap:4px">
      <span class="faint xsmall">{user ? 'You' : 'Agent'}{at ? ` · ${clock(at)}` : ''}</span>
      {run.map((t, i) => (
        <p key={i} class={`text-block${user ? '' : ' sum'}`}>
          {t.text}
          {t.clipped && <span class="faint xsmall"> (cut)</span>}
        </p>
      ))}
    </div>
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
