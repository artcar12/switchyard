import { render } from 'preact';
import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import './styles.css';
import { App } from './app';
import { applyTheme, followTheme, themeStore } from './state';

applyTheme(themeStore.get());
followTheme();
render(<App />, document.getElementById('app')!);
