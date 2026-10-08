// Live status: when a live session counts as stale, and when an idle one drops off.
import type { Settings } from '../api';
import { useStore } from '../state';
import { Field, Loading, SaveBar, SectionHead } from './parts';
import { edit, settingsStore, value } from './store';

type Key = 'stale_after_s' | 'hide_idle_after_s';
export const LIVE_KEYS: Key[] = ['stale_after_s', 'hide_idle_after_s'];
export const LIVE_LABELS: Record<Key, string> = { stale_after_s: 'Stale threshold', hide_idle_after_s: 'Hide idle after' };

type Unit = { u: string; mul: number };
const FIELDS: { k: Key; hint: string; units: Unit[]; min: number; max: number }[] = [
  { k: 'stale_after_s', hint: 'A live session shows as stale when its status hasn’t updated for this long.', units: [{ u: 's', mul: 1 }, { u: 'min', mul: 60 }], min: 15, max: 86400 },
  { k: 'hide_idle_after_s', hint: 'Idle sessions quiet for longer drop off the dashboard’s live list. Pinned ones stay; the panel has its own standby slider.', units: [{ u: 'min', mul: 60 }, { u: 'h', mul: 3600 }], min: 60, max: 7 * 86400 },
];

export function fmtSecs(s: unknown): string {
  if (typeof s !== 'number' || !Number.isFinite(s)) return '—';
  if (s >= 3600 && s % 3600 === 0) return `${s / 3600} h`;
  if (s >= 60 && s % 60 === 0) return `${s / 60} min`;
  return `${s} s`;
}

export function LiveStatus() {
  const st = useStore(settingsStore);
  const v = value(st);
  const errs: Partial<Record<Key, string | null>> = {};
  if (v) {
    for (const f of FIELDS) {
      const n = v[f.k];
      errs[f.k] = Number.isInteger(n) && n >= f.min && n <= f.max ? null : `Between ${fmtSecs(f.min)} and ${fmtSecs(f.max)}.`;
    }
  }
  return (
    <section class="panel sec" aria-labelledby="sec-live">
      <SectionHead id="sec-live" title="Live status" same desc="How the panel and dashboard treat quiet sessions." />
      {!v || !st.saved ? <Loading /> : (
        <div class="sec-body">
          <div class="field-row">
            {FIELDS.map((f) => <Dur key={f.k} f={f} v={v} base={st.saved![f.k]} err={errs[f.k] ?? null} />)}
          </div>
        </div>
      )}
      <SaveBar keys={LIVE_KEYS} labels={LIVE_LABELS} errors={Object.values(errs).filter(Boolean) as string[]} />
    </section>
  );
}

function Dur({ f, v, base, err }: { f: (typeof FIELDS)[number]; v: Settings; base: number; err: string | null }) {
  const n = v[f.k];
  // Show in the largest unit that divides the value evenly.
  const unit = [...f.units].reverse().find((u) => Number.isFinite(n) && n % u.mul === 0) || f.units[0];
  const changed = base !== n;
  return (
    <Field label={LIVE_LABELS[f.k]} error={err} hint={changed ? `${f.hint} Was ${fmtSecs(base)}.` : f.hint}>
      <span class={`unit-input${err ? ' bad' : changed ? ' changed' : ''}`}>
        <input inputMode="numeric" aria-label={`${LIVE_LABELS[f.k]} in ${unit.u}`} value={Number.isFinite(n) ? String(n / unit.mul) : ''}
          onChange={(e) => {
            const raw = (e.target as HTMLInputElement).value.trim();
            const x = Number(raw);
            edit(f.k, Number.isFinite(x) && raw !== '' ? Math.round(x * unit.mul) : NaN);
          }} />
        {f.units.length > 1 ? (
          <select aria-label={`${LIVE_LABELS[f.k]} unit`} value={unit.u}
            onChange={(e) => {
              const nu = f.units.find((u) => u.u === (e.target as HTMLSelectElement).value)!;
              if (Number.isFinite(n)) edit(f.k, Math.round((n / unit.mul) * nu.mul));
            }}>
            {f.units.map((u) => <option key={u.u} value={u.u}>{u.u}</option>)}
          </select>
        ) : <span class="u">{unit.u}</span>}
      </span>
    </Field>
  );
}
