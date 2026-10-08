// The live panel window. Phase 1: an empty shell (a title bar and an empty tile area);
// the tiles, the control strip and the DJ Deck and Starship skins come in phase 3.
import { render } from 'preact';
import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import '../styles.css';
import './panel.css';
import { applyTheme, followTheme, themeStore } from '../state';
import { Panel } from './Panel';

applyTheme(themeStore.get());
followTheme();
render(<Panel />, document.getElementById('panel')!);
