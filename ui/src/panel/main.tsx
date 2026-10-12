// The live panel window: tiles from the engine snapshot in the chosen skin (skins/), with
// session-tiles' control strip. The skins draw their own backgrounds, so the dashboard's theme
// styles aren't loaded here; its light/dark choice is (data-theme on the root, followed across
// windows), for the skins that have both (Classic). Its Geist fonts are, for the font setting
// (SY-29): only declared, so the files load only when that font is picked.
import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import { render } from 'preact';
import './panel.css';
import './skins/styles';
import './legend.css';
import { Panel } from './Panel';
import { applyTheme, followTheme, themeStore } from '../state';

applyTheme(themeStore.get());
followTheme();

render(<Panel />, document.getElementById('panel')!);
