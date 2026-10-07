// S3 spike: mock backend for the claude-dash build in ui/dashboard/. Loaded as a classic script
// before the app's module, it answers the app's fetch() calls to /api/* and to the local uplink
// (127.0.0.1:8789) with fake data, so the real dashboard renders with no server. Nothing leaves
// the page. Throwaway.
(function () {
  const MIN = 60_000;
  const now = () => Date.now();
  const MACHINE = 'latitude';
  const meta = (o = {}) => ({ pinned: false, done: false, tags: [], note: '', ...o });

  const projects = [
    ['work', 'switchyard', 14, ['rust', 'ui']],
    ['work', 'atlas-api', 32, ['api']],
    ['work', 'ledger', 9, []],
    ['personal', 'garden-planner', 6, ['side']],
    ['personal', 'dotfiles', 21, []],
  ];

  const titles = [
    'Port the reader to Rust', 'Fix flaky paging test', 'Tray waiting count', 'Plan the CSV import',
    'Wayland window behaviour', 'Seed data for the demo', 'Tidy shell aliases', 'Raised-bed layout grid',
  ];
  const statuses = ['waiting', 'busy', 'idle', 'error', 'busy'];

  function liveRows() {
    const t = now();
    return statuses.map((st, i) => {
      const [cls, project] = projects[i % projects.length];
      return {
        id: `0000000${i}-aaaa-4bbb-8ccc-00000000000${i}`,
        machine: MACHINE,
        account: cls,
        class: cls,
        kind: i % 2 ? 'cli' : 'code',
        project,
        project_key: `${cls}:${project}`,
        branch: i % 2 ? 'main' : `feature/s3-${i}`,
        title: titles[i],
        status: st,
        status_since: t - (i + 1) * 4 * MIN,
        waiting_for: st === 'waiting' ? 'permission prompt' : null,
        last: t - i * 3 * MIN,
        last_prompt: 'Run the tests again and summarise what failed.',
        last_reply: 'Two tests fail on Linux only; both read /proc and expect a trailing newline.',
        summary: cls === 'personal' ? 'Laying out beds on a 30 cm grid; next is the watering schedule.' : null,
        error_kind: st === 'error' ? 'rate_limit' : null,
        api_status: st === 'error' ? 429 : null,
        resets_at: st === 'error' ? t + 40 * MIN : null,
        prs: i === 0 ? [{ number: 12, url: null, repo: project, state: 'open', branch: 'feature/s3-0' }] : [],
        stale: false,
        meta: meta({ pinned: i === 1 }),
        outcome: st === 'error' ? 'error' : 'ok',
      };
    });
  }

  function sessionRows(n = 40) {
    const t = now();
    const rows = [];
    for (let i = 0; i < n; i++) {
      const [cls, project] = projects[i % projects.length];
      rows.push({
        id: `1000${String(i).padStart(4, '0')}-aaaa-4bbb-8ccc-000000000000`,
        machine: MACHINE, account: cls, kind: i % 3 ? 'code' : 'cli', class: cls, project,
        branch: 'main', title: titles[i % titles.length], summary: i % 4 ? null : 'Done; tests pass.',
        needs_user: false, first_prompt: 'Look at the failing build and propose a fix.',
        last_prompt: 'Ship it.', last_reply: 'Committed on the branch.',
        created: t - (i + 1) * 90 * MIN, last: t - i * 70 * MIN, turns: 3 + (i % 9), archived: false,
        prs: [], tickets: [], host_session_id: null, override: null,
        live: i < 5 ? statuses[i] : null, meta: meta(), outcome: 'ok',
      });
    }
    return rows;
  }

  function projectRows() {
    const t = now();
    return projects.map(([cls, project, sessions, tags], i) => ({
      key: `${cls}:${project}`, class: cls, project, sessions,
      first: t - 30 * 24 * 60 * MIN, last: t - i * 50 * MIN,
      machines: { [MACHINE]: sessions }, accounts: { [cls]: sessions },
      tickets: [], prs: [], open_prs: i === 0 ? 1 : 0,
      live: i < 3 ? { busy: 1 } : {},
      latest: { id: `0000000${i}`, title: titles[i], summary: null, last_prompt: 'Ship it.' },
      meta: meta({ tags, pinned: i === 0 }),
      topic: {
        summary: 'Mock summary: the reader port is half done; the panel spike is next.',
        highlights: ['Reader fixtures pass on macOS', 'Linux /proc platform layer drafted'],
        open_items: [{ text: 'Decide the Linux tray fallback', kind: 'decision' }],
        decisions: ['Keep one process for panel and dashboard'],
        updated: t - 3 * 60 * MIN,
      },
    }));
  }

  const settingView = (section, data) => ({
    section, machine: null, rev: 1, current_rev: 1, saved: true, updated: now(), data,
    machines: [{ name: MACHINE, settings_rev: 1, applied: true }], applied: 1,
  });
  const SETTINGS = {
    live_status: { refresh_s: 5, stale_after_s: 120, hide_idle: false },
    classification: { work_repos: ['switchyard', 'atlas-api', 'ledger'], default_class: 'personal', patterns: [] },
    summaries: { enabled: false },
    tags: { tags: ['rust', 'ui', 'api', 'side'] },
  };

  function route(method, url) {
    const u = new URL(url, location.href);
    const p = u.pathname.replace(/^.*?\/api\//, '/api/');
    if (u.host === '127.0.0.1:8789') {
      if (p === '/health') return { machine: MACHINE, version: 'mock' };
      if (p.startsWith('/open/')) return { instance: 'Claude', launched: false };
      return null;
    }
    if (p === '/api/live') {
      return {
        now: now(),
        machines: [{ name: MACHINE, last_seen: now() - 2000, sessions: 5, stale: false }],
        sessions: liveRows(),
        open_items: [{ text: 'Pick the Linux skin fallback', kind: 'decision', since: now() - 26 * 60 * MIN, project_key: 'work:switchyard' }],
        pinned: [],
      };
    }
    if (p === '/api/projects') return { projects: projectRows() };
    if (p.startsWith('/api/projects/')) {
      const key = decodeURIComponent(p.slice('/api/projects/'.length));
      const project = projectRows().find((x) => x.key === key) || projectRows()[0];
      return { project, sessions: sessionRows(12).map((s) => ({ ...s, class: project.class, project: project.project })) };
    }
    if (p === '/api/sessions') { const s = sessionRows(); return { total: s.length, sessions: s }; }
    if (p === '/api/facets') {
      return { machines: [MACHINE], accounts: ['work', 'personal'], projects: projects.map(([c, n]) => [c, n]), tags: SETTINGS.tags.tags };
    }
    if (p === '/api/search') {
      const q = (u.searchParams.get('q') || '').toLowerCase();
      return {
        projects: projectRows().filter((x) => x.project.includes(q)),
        sessions: sessionRows(10).filter((s) => s.title.toLowerCase().includes(q)).map((s) => ({ ...s, snippet: s.title })),
        tickets: [],
      };
    }
    if (p === '/api/settings') {
      return {
        rev: 1,
        sections: Object.fromEntries(Object.entries(SETTINGS).map(([k, v]) => [k, settingView(k, v)])),
        machine_layers: [], machines: [{ name: MACHINE, settings_rev: 1, current: true }],
      };
    }
    if (p.startsWith('/api/settings/')) {
      const sec = p.split('/')[3];
      return settingView(sec, SETTINGS[sec] || {});
    }
    if (p === '/api/summaries/usage') {
      return { month: new Date().toISOString().slice(0, 7), enabled: false, budget: 0, tokens: 0, remaining: 0, by_machine: {}, by_project: {}, runs: [] };
    }
    if (p === '/api/commands') return method === 'POST' ? { ok: true, command: null } : { commands: [] };
    if (p === '/api/meta') return { ok: true, meta: meta() };
    if (p === '/api/override') return { ok: true };
    return undefined;
  }

  const realFetch = window.fetch.bind(window);
  window.fetch = async function (input, init) {
    const url = typeof input === 'string' ? input : input.url;
    const method = (init && init.method) || 'GET';
    const body = route(method, url);
    if (body === undefined && !/\/api\//.test(url)) return realFetch(input, init);
    await new Promise((r) => setTimeout(r, 30));
    if (body == null) return new Response(JSON.stringify({ error: 'not_found' }), { status: 404, headers: { 'content-type': 'application/json' } });
    return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
  };
})();
