// The dashboard's guide to the panel's source tags (SY-23), on the Appearance tab beside the panel's
// other settings: the tags the panel gives out, in their colours, with what each stands for and
// whether a tile shows it now, and what each kind of tag means and when it shows. The panel reports
// what it shows, with a timestamp (panel/legend.ts).
import { useEffect, useState } from 'preact/hooks';
import { guideLegend, LEGEND_KEY, LEGEND_STALE_MS, readLegend } from '../panel/legend';
import { TAG_COLOURS_NOTE, TAG_COUNTED, TAG_KINDS } from '../panel/model';
import { tagPalette } from '../panel/skins';
import { liveStore, useStore } from '../state';
import { SectionHead } from './parts';
import { settingsStore } from './store';

/** "14:02", or with the date when it isn't today. */
function when(at: number, now: number): string {
  const d = new Date(at);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === new Date(now).toDateString() ? time : `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })} ${time}`;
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
  const g = guideLegend(published, live, tagPalette(skin), now);
  const minutes = Math.round(LEGEND_STALE_MS / 60_000);
  return (
    <section class="panel sec" aria-labelledby="sec-tags">
      <SectionHead id="sec-tags" title="Panel tags" desc="What the short coloured tags on the panel's tiles mean." />
      <div class="sec-body">
        <div class="field">
          <div class="field-l"><h3>Tags now</h3></div>
          {g.stale && g.at !== null && (
            <span class="tag-guide-stale" role="status">
              The panel last reported its tags at {when(g.at, now)}, more than {minutes} minutes ago, so this list may be out
              of date: the panel isn't running or has stopped updating.
            </span>
          )}
          {g.entries.length ? (
            <ul class="tag-guide">
              {g.entries.map((e) => (
                <li key={`${e.tag.kind}:${e.tag.source}`} class={e.onTile ? undefined : 'off'}>
                  <span class="srctag" style={{ '--tc': g.palette[e.tag.slot % g.palette.length] }}>{e.tag.text}</span>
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
                ? 'The panel gives no tags: every session it counts comes from one desktop instance, one account and one agent.'
                : 'No live session gets a tag: they all come from one desktop instance, one account and one agent. The panel also counts dormant and pinned sessions, which can add tags there.'}
            </span>
          )}
          <span class="faint xsmall">
            {g.fromPanel
              ? `As the panel reported them at ${when(g.at!, now)}. The panel lists them under TAGS in its control strip too.`
              : 'Worked out from the live sessions, as the panel hasn’t reported its tags; dormant and pinned sessions can add more there.'}
          </span>
        </div>
        <div class="field">
          <div class="field-l"><h3>Kinds of tag</h3></div>
          <dl class="tag-kinds">
            {TAG_KINDS.map((k) => <div key={k.kind}><dt>{k.title}</dt><dd class="muted small">{k.text}</dd></div>)}
          </dl>
          <span class="faint xsmall">{TAG_COUNTED} {TAG_COLOURS_NOTE}</span>
        </div>
      </div>
    </section>
  );
}
