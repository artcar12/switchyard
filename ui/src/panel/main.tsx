// The live panel window: tiles from the engine snapshot in the DJ Deck or Starship skin, with
// session-tiles' control strip. The skins draw their own dark backgrounds, so the dashboard's
// theme isn't loaded here. Its Geist fonts are, for the font setting (SY-29): only declared, so
// the files load only when that font is picked.
import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import { render } from 'preact';
import './panel.css';
import './legend.css';
import { Panel } from './Panel';

render(<Panel />, document.getElementById('panel')!);
