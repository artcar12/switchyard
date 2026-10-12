// The live panel window: tiles from the engine snapshot in the chosen skin (skins/), with
// session-tiles' control strip. The skins draw their own backgrounds, so the dashboard's theme
// isn't loaded here. Its Geist fonts are, for the font setting (SY-29): only declared, so
// the files load only when that font is picked.
import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import { render } from 'preact';
import './panel.css';
import './skins/styles';
import { Panel } from './Panel';

render(<Panel />, document.getElementById('panel')!);
