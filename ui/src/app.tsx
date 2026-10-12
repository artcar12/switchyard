import { useEffect } from 'preact/hooks';
import { href, navigate, useRoute, type Route } from './router';
import {
  drawerStore, liveStore, loadedProject, paletteStore, projectStore, refreshLive, setTheme, startLive, themeStore, toastStore, useStore, type Theme,
} from './state';
import { clock, ago } from './format';
import { openConfigFile } from './settings/store';
import { SearchIcon } from './components/ui';
import { Dashboard } from './views/Dashboard';
import { Projects } from './views/Projects';
import { ProjectDetail } from './views/ProjectDetail';
import { Sessions } from './views/Sessions';
import { SearchPage } from './views/Search';
import { Settings } from './views/Settings';
import { SessionDrawer } from './views/SessionDrawer';
import { Palette } from './views/Palette';

function waitingCount(): number {
  const d = liveStore.get().data;
  return d ? d.sessions.filter((s) => !s.stale && s.status === 'waiting').length : 0;
}

const NAV: { name: Route['name']; arg?: string; label: string; icon: string }[] = [
  { name: 'dashboard', label: 'Dashboard', icon: 'M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM9 9h5v5H9z' },
  { name: 'projects', arg: 'work', label: 'Work', icon: 'M2 5h12v8H2zM6 5V3h4v2' },
  { name: 'projects', arg: 'personal', label: 'Personal', icon: 'M8 8a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM2.5 14c.6-2.8 2.9-4.5 5.5-4.5s4.9 1.7 5.5 4.5' },
  { name: 'sessions', label: 'Sessions', icon: 'M2 3h12M2 6.5h12M2 10h12M2 13.5h8' },
  { name: 'settings', label: 'Settings', icon: 'M8 10.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM8 1v2M8 13v2M1 8h2M13 8h2M3 3l1.4 1.4M11.6 11.6 13 13M3 13l1.4-1.4M11.6 4.4 13 3' },
];

const Icon = ({ d }: { d: string }) => (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);

function isCurrent(route: Route, name: Route['name'], arg?: string) {
  if (name === 'projects') {
    const cls = route.name === 'projects' ? route.arg || 'work' : route.name === 'project' ? loadedProject(route.arg)?.class : '';
    return (route.name === 'projects' || route.name === 'project') && cls === arg;
  }
  return route.name === name;
}

const THEME_NEXT: Record<Theme, Theme> = { system: 'light', light: 'dark', dark: 'system' };

function Sidebar({ route }: { route: Route }) {
  useStore(liveStore);
  useStore(projectStore);
  const theme = useStore(themeStore);
  const live = liveStore.get();
  const n = waitingCount();
  return (
    <aside class="side">
      <div class="brand"><span class="brand-name">Switchyard</span></div>
      <button class="search-btn" onClick={() => paletteStore.set(true)}>
        <SearchIcon /><span>Search</span><span class="kbd">⌘K</span>
      </button>
      <nav class="nav" aria-label="Main">
        {NAV.map((it) => (
          <a key={it.label} href={href(it.name, it.arg)} aria-current={isCurrent(route, it.name, it.arg) ? 'page' : undefined}>
            <Icon d={it.icon} />
            <span class="lbl">{it.label}</span>
            {it.name === 'dashboard' && n > 0 && <span class="count-badge" title={`${n} waiting`}>{n}</span>}
          </a>
        ))}
      </nav>
      <div class="side-foot">
        <div class="row">
          <span>{live.lastOk ? `Updated ${clock(live.lastOk)}` : 'Connecting…'}</span>
          <button class="theme-btn" onClick={() => setTheme(THEME_NEXT[theme])} title="Theme">
            {theme === 'system' ? 'System' : theme === 'light' ? 'Light' : 'Dark'}
          </button>
        </div>
      </div>
    </aside>
  );
}

const TABS: { name: Route['name']; arg?: string; label: string; icon: string }[] = [
  { name: 'dashboard', label: 'Home', icon: NAV[0].icon },
  { name: 'projects', arg: 'work', label: 'Projects', icon: NAV[1].icon },
  { name: 'sessions', label: 'Sessions', icon: NAV[3].icon },
  { name: 'search', label: 'Search', icon: 'M7 12A5 5 0 1 0 7 2a5 5 0 0 0 0 10zM11 11l3.5 3.5' },
  { name: 'settings', label: 'Settings', icon: NAV[4].icon },
];

function Tabbar({ route }: { route: Route }) {
  useStore(liveStore);
  const n = waitingCount();
  return (
    <nav class="tabbar" aria-label="Main">
      {TABS.map((t) => {
        const cur = t.name === 'projects' ? route.name === 'projects' || route.name === 'project' : route.name === t.name;
        return (
          <a key={t.label} href={href(t.name, t.arg)} aria-current={cur ? 'page' : undefined}>
            <Icon d={t.icon} />
            {t.label}
            {t.name === 'dashboard' && n > 0 && <span class="count-badge">{n}</span>}
          </a>
        );
      })}
    </nav>
  );
}

function titleFor(route: Route): string {
  switch (route.name) {
    case 'projects': return route.arg === 'personal' ? 'Personal' : 'Work';
    case 'project': {
      const p = loadedProject(route.arg);
      return p ? p.project || '(no project)' : 'Project';
    }
    case 'sessions': return 'Sessions';
    case 'search': return 'Search';
    case 'settings': return 'Settings';
    default: return 'Dashboard';
  }
}

function Topbar({ route }: { route: Route }) {
  useStore(projectStore);
  const back = route.name === 'project';
  return (
    <header class="topbar">
      {back && (
        <button class="back" onClick={() => (history.length > 1 ? history.back() : navigate(href('projects', loadedProject(route.arg)?.class)))} aria-label="Back">
          ‹
        </button>
      )}
      <span class="title" style="flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{titleFor(route)}</span>
      <button class="icon-btn" aria-label="Search" onClick={() => paletteStore.set(true)}><SearchIcon size={18} /></button>
    </header>
  );
}

function Offline() {
  const live = useStore(liveStore);
  if (!live.error) return null;
  return (
    <div class="offline" role="status">
      <span class="ring" />
      {live.lastOk ? (
        <span><b>Offline:</b> data is stale since {clock(live.lastOk)} ({ago(live.lastOk)})</span>
      ) : (
        <span><b>Can't reach the backend.</b> {live.error}</span>
      )}
      <button onClick={() => refreshLive()}>Retry</button>
    </div>
  );
}

/** The config file has problems: the backend keeps the last config that checked out (the defaults at
 * startup) until it's fixed. */
function ConfigProblem() {
  const live = useStore(liveStore);
  const problem = live.data?.config_error;
  if (!problem) return null;
  return (
    <div class="config-problem" role="alert">
      <span><b>config.json has problems and wasn't applied:</b> {problem}</span>
      <button onClick={() => openConfigFile()}>Open config file</button>
    </div>
  );
}

/** The shared project-classes file (~/.config/project-classes.json) has problems: the backend keeps
 * the last classification that checked out, and refuses class flips, until it's fixed. */
function ClassesProblem() {
  const live = useStore(liveStore);
  const problem = live.data?.classes_error;
  if (!problem) return null;
  return (
    <div class="config-problem" role="alert">
      <span><b>project-classes.json has problems; the last good classification stays:</b> {problem}</span>
    </div>
  );
}

function Toasts() {
  const toasts = useStore(toastStore);
  return (
    <div class="toast-stack" aria-live="polite">
      {toasts.map((t) => <div key={t.id} class={`toast${t.err ? ' err' : ''}`}>{t.text}</div>)}
    </div>
  );
}

function View({ route }: { route: Route }) {
  switch (route.name) {
    case 'projects': return <Projects cls={route.arg === 'personal' ? 'personal' : 'work'} />;
    case 'project': return <ProjectDetail key={route.arg} pkey={route.arg} />;
    case 'sessions': return <Sessions q={route.q} />;
    case 'search': return <SearchPage q={route.q.get('q') || ''} />;
    case 'settings': return <Settings section={route.arg} />;
    default: return <Dashboard />;
  }
}

export function App() {
  const route = useRoute();
  useEffect(() => {
    startLive();
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        paletteStore.set((v) => !v);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  useEffect(() => {
    document.title = `${titleFor(route)} · Switchyard`;
  }, [route]);
  // Overlays belong to the page they were opened on.
  const path = route.name + '/' + route.arg;
  useEffect(() => {
    drawerStore.set(null);
  }, [path]);
  return (
    <div class="shell">
      <Sidebar route={route} />
      <div class="main">
        <Topbar route={route} />
        <Offline />
        <ConfigProblem />
        <ClassesProblem />
        <main class="scroll" id="main">
          <View route={route} />
        </main>
        <Tabbar route={route} />
      </div>
      <SessionDrawer />
      <Palette />
      <Toasts />
    </div>
  );
}
