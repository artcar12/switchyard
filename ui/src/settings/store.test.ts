import { describe, expect, it } from 'vitest';
import type { Settings } from '../api';
import { APPEARANCE_KEYS } from './Appearance';
import { DEFAULT_SETTINGS } from './defaults';
import { LIVE_KEYS } from './LiveStatus';
import { changedKeys, isDirty, saveBody, value, type SettingsState } from './store';

const SAVED: Settings = { ...DEFAULT_SETTINGS, skin: 'dj_deck', animations: false, stale_after_s: 90 };
const state = (draft: Partial<Settings>): SettingsState => ({ saved: SAVED, draft, loadError: null, saving: false, saveError: null });

describe('the settings tabs', () => {
  it('cover every stored setting between them, each once', () => {
    const keys = [...APPEARANCE_KEYS, ...LIVE_KEYS].sort();
    expect(keys).toEqual(Object.keys(DEFAULT_SETTINGS).sort());
  });

  it('show the stored values with the edits on top, and know which changed', () => {
    const s = state({ skin: 'starship', stale_after_s: 90, autostart: true });
    expect(value(s)).toEqual({ ...SAVED, skin: 'starship', autostart: true });
    expect(changedKeys(s).sort()).toEqual(['autostart', 'skin']);
    expect(isDirty(state({ stale_after_s: 90 }))).toBe(false);
    expect(value({ ...s, saved: null })).toBeNull();
  });

  it('save one tab as the whole object with only that tab’s edits', () => {
    const draft: Partial<Settings> = { skin: 'starship', autostart: true, stale_after_s: 300, hide_idle_after_s: 7200 };
    expect(saveBody(SAVED, draft, [...APPEARANCE_KEYS])).toEqual({ ...SAVED, skin: 'starship', autostart: true });
    expect(saveBody(SAVED, draft, LIVE_KEYS)).toEqual({ ...SAVED, stale_after_s: 300, hide_idle_after_s: 7200 });
    // Nothing edited: the stored object as it is.
    expect(saveBody(SAVED, {}, LIVE_KEYS)).toEqual(SAVED);
  });
});
