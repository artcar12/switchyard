// The dashboard's guide to the panel's source tags (SY-23), on the Appearance tab beside the panel's
// other settings: the tags the panel gives out, in their colours, with what each stands for and
// whether a tile shows it now, and what each kind of tag means and when it shows. The panel reports
// what it shows, with a timestamp (panel/legend.ts).
import { useEffect, useState } from 'preact/hooks';
import { chipInk, guideLegend, LEGEND_KEY, readLegend } from '../panel/legend';
import { TAG_COLOURS_NOTE, TAG_COUNTED, tagKinds } from '../panel/model';
import { skinDef } from '../panel/skins';
import { liveStore, useStore } from '../state';
import { SectionHead } from './parts';
import { settingsStore } from './store';

/** "14:02", or with the date when it isn't today. */
function when(at: number, now: number): string {
  const d = new Date(at);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === new Date(now).toDateString() ? time : `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })} ${time}`;
}

/** A tag filled with its skin colour, in black or white text, whichever reads on it: the palettes
 *  are made for each skin's tiles, not for the dashboard's background. */
function TagChip({ text, tc }: { text: string; tc: string }) {
  return <span class="srctag" style={{ '--tc': tc, '--ti': chipInk(tc) }}>{text}</span>;
}

export function TagGuide() {
  const [published, setPublished] = useState(readLegend);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const changed = (e: StorageEvent) => {
      if (e.key === LEGEND_KEY || e.key === null) { setPublished(readLegend()); setNow(Date.now()); }
    };
    window.addEventListener('storage', changed);
    // Ages the report while the page is open, so a panel that stopped reporting shows as stale.
    const id = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => { window.removeEventListener('storage', changed); window.clearInterval(id); };
  }, []);
  const live = useStore(liveStore).data?.sessions ?? [];
  // The saved skin, the one the panel draws in; an unsaved pick here hasn't reached it.
  const skin = useStore(settingsStore).saved?.skin ?? 'dj_deck';
  const g = guideLegend(published, live, skinDef(skin).tags, now);
  return (
    <section class="panel sec" aria-labelledby="sec-tags">
      <SectionHead id="sec-tags" title="Panel tags" desc="What the short coloured tags on the panel's tiles mean." />
      <div class="sec-body">
        <div class="field">
          <div class="field-l"><h3>Tags now</h3></div>
          {g.stale && g.at !== null && (
            <span class="tag-guide-stale" role="status">
              The panel's report is {Math.round(Math.abs(now - g.at) / 60_000)} minutes old (from {when(g.at, now)}), so this list
              may be out of date: the panel is closed, hidden or not running. It reports again as soon as it is shown.
            </span>
          )}
          {g.entries.length ? (
            <ul class="tag-guide">
              {g.entries.map((e) => (
                <li key={`${e.tag.kind}:${e.tag.provider}:${e.tag.source}`} class={e.onTile ? undefined : 'off'}>
                  <TagChip text={e.tag.text} tc={g.palette[e.tag.slot % g.palette.length]} />
                  <span>
                    <b>{e.name}</b>
                    <span class="faint xsmall">{e.detail}</span>
                    {!e.onTile && <span class="faint xsmall">Not on a tile right now: only hidden or dormant sessions have it.</span>}
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <span class="muted small">
              {g.fromPanel
                ? 'The panel gives no tags: the sessions it counts come from at most one desktop instance, at most one account and at most one agent.'
                : 'No live session gets a tag: the live sessions come from at most one desktop instance, at most one account and at most one agent. The panel also counts dormant and pinned sessions, which can add tags there.'}
            </span>
          )}
          <span class="faint xsmall">
            {g.fromPanel
              ? `As the panel reported them at ${when(g.at!, now)}.${g.entries.length ? ' The panel lists them under TAGS in its control strip too.' : ''}`
              : 'Worked out from the live sessions only, as the panel hasn’t reported its tags: dormant and pinned sessions can add more on the panel, and its colours can differ.'}
          </span>
        </div>
        <div class="field">
          <div class="field-l"><h3>Kinds of tag</h3></div>
          <dl class="tag-kinds">
            {tagKinds().map((k) => <div key={`${k.kind}:${k.title}`}><dt>{k.title}</dt><dd class="muted small">{k.text}</dd></div>)}
          </dl>
          <span class="faint xsmall">{TAG_COUNTED} {TAG_COLOURS_NOTE}</span>
        </div>
      </div>
    </section>
  );
}
