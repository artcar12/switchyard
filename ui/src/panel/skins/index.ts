// The panel's skins, ported from session-tiles (Sources/SessionTiles/Skins). One entry per skin, in
// menu order; the skin menu, the dashboard's Appearance settings, the panel and the contract test
// (appearance.test.ts) all read this list.
//
// Adding a skin: <id>.tsx exporting its SkinDef (shared.tsx), <id>.css (loaded by panel/main.tsx
// from this folder), one entry below, and its id in the Rust `Skin` enum
// (crates/core/src/model/settings.rs; then regenerate the TS bindings). The skin contract is at the
// top of panel.css.
import type { Skin } from '../../api';
import { classic } from './classic';
import { cyberpunk } from './cyberpunk';
import { djDeck } from './dj_deck';
import { medievalHall } from './medieval_hall';
import { retroArcade } from './retro_arcade';
import { reactor } from './reactor';
import type { SkinDef } from './shared';
import { starship } from './starship';

// Keyed by id so a Rust `Skin` variant without an entry here (or an entry for an id the bindings
// don't have) fails to compile; the list is in key order.
export const SKIN_BY_ID = {
  dj_deck: djDeck,
  starship,
  classic,
  medieval_hall: medievalHall,
  retro_arcade: retroArcade,
  cyberpunk,
  reactor,
} satisfies Record<Skin, SkinDef>;

export const SKINS: SkinDef[] = Object.values(SKIN_BY_ID);

/** The skin to draw for a stored id: the first one (DJ Deck) for an id this build doesn't know. */
export const skinDef = (id: Skin): SkinDef => SKINS.find((s) => s.id === id) ?? SKINS[0];

export { tooltip, type SkinDef } from './shared';
