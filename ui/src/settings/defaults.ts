import type { Settings } from '../api';

/** What the UI shows before the backend answers, and what the dev mock starts with. */
export const DEFAULT_SETTINGS: Settings = {
  skin: 'dj_deck',
  overlay: false,
  animations: true,
  tile_size: 'medium',
  text_size: 100,
  font: 'skin',
  autostart: false,
  stale_after_s: 90,
  hide_idle_after_s: 1800,
};
