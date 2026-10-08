// The live panel window: tiles from the engine snapshot in the DJ Deck or Starship skin, with
// session-tiles' control strip. The skins draw their own dark backgrounds, so the dashboard's
// theme and fonts aren't loaded here.
import { render } from 'preact';
import './panel.css';
import { Panel } from './Panel';

render(<Panel />, document.getElementById('panel')!);
