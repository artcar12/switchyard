# Release notes

## Unreleased: provider plugins (SY-44.3)

Agents can now be added as plugins: a folder with a `switchyard-plugin.json` manifest and TypeScript code, run by a bundled Deno in a sandbox that reads agent data only through Switchyard. No real agent is a plugin yet; the Claude Code, opencode and agy readers are unchanged.

- Plugins tab (Settings): every plugin found, its state, and for a third-party one what approving it grants. A third-party plugin in `<data folder>/plugins/` stays off until approved, and needs approval again when its folder or any permission it asks for changes.
- `switchyard plugin list | approve | revoke | test | shadow`, and `switchyard doctor` lists the plugins and the plugin runtime.
- Store: approvals live in the store. The store as it was is kept in `switchyard.db.pre-p2`, next to `switchyard.db`.

### Rolling back

The release before this one (the provider registry, below) refuses the newer store. To go back, quit Switchyard and, in its data folder, rename `switchyard.db.pre-p2` to `switchyard.db`, replacing it (delete `switchyard.db-wal` and `switchyard.db-shm` if present). Rename, don't copy, for the same reason as below. The config file needs nothing: this release doesn't change it.

Everything the store kept since the upgrade is lost: plugin approvals, pins, done marks, holds, notes, tags, project summaries and their on/off, work/personal flips and Settings changes.

## Unreleased: provider registry (SY-44.2)

Agents are now described by a registry, and everything the app keeps per session (pins, holds, notes, tags) is keyed by `agent:id`. The first start of this release moves the config file and the store over, keeping copies of both.

- Config: per-agent keys (`claude_dir`, `claude_data_dirs`, `claude_data_root`, `opencode_dir`, `agy_dir`, `provider_paths`, `summary_templates`) move under `plugins.<id>`. The file as it was is kept in `config.json.pre-plugins`. An upgraded install gets `summary_provider: agy`, so its summaries don't change. `switchyard doctor` lists what moved.
- Store: the store as it was is kept in `switchyard.db.pre-plugins`, next to `switchyard.db`.
- Panel: when more than one agent is on, every tile carries an agent tag, Claude Code tiles included.

### Rolling back

The release before this one refuses the moved config file (it rejects unknown keys) and the newer store. To go back, quit Switchyard and, in its data folder:

1. Rename `switchyard.db.pre-plugins` to `switchyard.db`, replacing it (delete `switchyard.db-wal` and `switchyard.db-shm` if present).
2. Rename `config.json.pre-plugins` to `config.json`, replacing it. If there is no `config.json.pre-plugins`, this release didn't change a config file you had: delete `config.json` only if it has a `plugins` key (this release made it); otherwise leave it.

Rename, don't copy: a `.pre-plugins` file left behind is never overwritten, so upgrading again later would take no fresh backup.

Pins, holds, notes and tags made after the upgrade are lost, and so is every change to the config file made since (work repos, class rules, agents turned on or off, program paths the app found).
