// Appearance: the panel's skin, tile size, text size, font, animations, (macOS) overlay mode and start at login,
// stored by the backend; the dashboard's light/dark theme, kept in the app's local storage. The
// panel's own skin menu changes the skin, tile size, text size and font too (panel/Strip.tsx).
// Below them, the guide to the panel's source tags (TagGuide.tsx).
import type { PanelFont, Skin } from '../api';
import { FONTS, TEXT_SIZES, TILE_SIZES } from '../panel/appearance';
import { Switch } from '../components/ui';
import { setTheme, themeStore, useStore, type Theme } from '../state';
import { Field, Loading, SaveBar, SectionHead } from './parts';
import { edit, settingsStore, value } from './store';
import { TagGuide } from './TagGuide';

const SKINS: [Skin, string][] = [['dj_deck', 'DJ Deck'], ['starship', 'Starship']];
export const APPEARANCE_KEYS = ['skin', 'tile_size', 'text_size', 'font', 'animations', 'overlay', 'autostart'] as const;
const LABELS = { skin: 'Skin', tile_size: 'Tile size', text_size: 'Text size', font: 'Font', animations: 'Animations', overlay: 'Overlay', autostart: 'Start at login' };

export function Appearance() {
  const st = useStore(settingsStore);
  const theme = useStore(themeStore);
  const v = value(st);
  return (
    <>
      <section class="panel sec" aria-labelledby="sec-panel">
        <SectionHead id="sec-panel" title="Panel" desc="How the live panel looks and sits on screen." />
        {!v ? <Loading /> : (
          <div class="sec-body">
            <Field label="Skin">
              <div class="seg" role="group" aria-label="Skin">
                {SKINS.map(([k, l]) => <button key={k} aria-pressed={v.skin === k} onClick={() => edit('skin', k)}>{l}</button>)}
              </div>
            </Field>
            <Field label="Tile size" hint="Medium is the skin's own size. Small fits more tiles in the panel, large is easier to read at a glance; the text keeps its size.">
              <div class="seg" role="group" aria-label="Tile size">
                {TILE_SIZES.map((t) => <button key={t.id} aria-pressed={v.tile_size === t.id} onClick={() => edit('tile_size', t.id)}>{t.name}</button>)}
              </div>
            </Field>
            <Field label="Text size" hint="The text on the panel's tiles and control strip, from the skin's own sizes. Long titles wrap or truncate inside the tile.">
              <div class="seg" role="group" aria-label="Text size">
                {TEXT_SIZES.map((n) => <button key={n} aria-pressed={v.text_size === n} onClick={() => edit('text_size', n)}>{n}%</button>)}
              </div>
            </Field>
            <Field label="Font" hint="Skin default keeps each skin's own fonts. Geist ships with Switchyard; System, Serif and Monospace are this computer's own. A font that's missing falls back to the skin's.">
              <select class="input" aria-label="Font" value={v.font} onChange={(e) => edit('font', (e.target as HTMLSelectElement).value as PanelFont)}>
                {FONTS.map((f) => <option key={f.id} value={f.id}>{f.name}</option>)}
              </select>
            </Field>
            <Field label="Animations" hint="The skins' blinking and moving lights. Off stops every animation; it starts off on Linux, where they cost far more CPU.">
              <Switch on={v.animations} onToggle={() => edit('animations', !v.animations)} label={v.animations ? 'On' : 'Off'} />
            </Field>
            <Field label="Overlay" hint="macOS: the panel floats above other windows on every Space and doesn't take focus. Linux shows a normal window.">
              <Switch on={v.overlay} onToggle={() => edit('overlay', !v.overlay)} label={v.overlay ? 'On' : 'Off'} />
            </Field>
            <Field label="Start at login" hint="Starts Switchyard, with its tray icon and panel, when you log in.">
              <Switch on={v.autostart} onToggle={() => edit('autostart', !v.autostart)} label={v.autostart ? 'On' : 'Off'} />
            </Field>
          </div>
        )}
        <SaveBar keys={[...APPEARANCE_KEYS]} labels={LABELS} />
      </section>

      <TagGuide />

      <section class="panel sec" aria-labelledby="sec-theme">
        <SectionHead id="sec-theme" title="Theme" desc="Light or dark for the dashboard and the panel." />
        <div class="sec-body">
          <div class="field">
            <div class="seg" role="group" aria-label="Theme">
              {(['system', 'light', 'dark'] as Theme[]).map((t) => (
                <button key={t} aria-pressed={theme === t} onClick={() => setTheme(t)}>{t[0].toUpperCase() + t.slice(1)}</button>
              ))}
            </div>
            <span class="faint xsmall">System follows this device's light or dark setting.</span>
          </div>
        </div>
      </section>
    </>
  );
}
