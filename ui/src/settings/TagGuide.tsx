// The dashboard's guide to the panel's source tags (SY-23), on the Appearance tab beside the panel's
// other settings: the tags the panel shows now, in their colours, with what each stands for, and
// what each kind of tag means and when it shows. The panel hands over what it shows (panel/legend.ts).
import { useEffect, useState } from 'preact/hooks';
import { guideLegend, LEGEND_KEY, readLegend } from '../panel/legend';
import { TAG_COLOURS_NOTE, TAG_KINDS } from '../panel/model';
import { tagPalette } from '../panel/skins';
import { liveStore, useStore } from '../state';
import { SectionHead } from './parts';
import { settingsStore, value } from './store';

export function TagGuide() {
  const [published, setPublished] = useState(readLegend);
  useEffect(() => {
    const changed = (e: StorageEvent) => { if (e.key === LEGEND_KEY || e.key === null) setPublished(readLegend()); };
    window.addEventListener('storage', changed);
    return () => window.removeEventListener('storage', changed);
  }, []);
  const live = useStore(liveStore).data?.sessions ?? [];
  const skin = value(useStore(settingsStore))?.skin ?? 'dj_deck';
  const { entries, palette, fromPanel } = guideLegend(published, live, tagPalette(skin));
  return (
    <section class="panel sec" aria-labelledby="sec-tags">
      <SectionHead id="sec-tags" title="Panel tags" desc="What the short coloured tags on the panel's tiles mean." />
      <div class="sec-body">
        <div class="field">
          <div class="field-l"><h3>On the tiles now</h3></div>
          {entries.length ? (
            <ul class="tag-guide">
              {entries.map((e) => (
                <li key={`${e.tag.kind}:${e.tag.source}`}>
                  <span class="srctag" style={{ '--tc': palette[e.tag.slot % palette.length] }}>{e.tag.text}</span>
                  <span><b>{e.name}</b><span class="faint xsmall">{e.detail}</span></span>
                </li>
              ))}
            </ul>
          ) : (
            <span class="muted small">No tile has a tag: its sessions all come from one desktop instance, one account and one agent.</span>
          )}
          <span class="faint xsmall">
            {fromPanel
              ? 'As the panel shows them; the panel also lists them under the TAGS button in its control strip.'
              : 'Worked out from the live sessions, as the panel hasn’t reported its own tags; dormant and offline tiles can add more there.'}
          </span>
        </div>
        <div class="field">
          <div class="field-l"><h3>Kinds of tag</h3></div>
          <dl class="tag-kinds">
            {TAG_KINDS.map((k) => <div key={k.kind}><dt>{k.title}</dt><dd class="muted small">{k.text}</dd></div>)}
          </dl>
          <span class="faint xsmall">{TAG_COLOURS_NOTE}</span>
        </div>
      </div>
    </section>
  );
}
