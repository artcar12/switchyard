# Release notes

## Unreleased: provider registry (SY-44.2)

Agents are now described by a registry, and everything the app keeps per session (pins, holds, notes, tags) is keyed by `agent:id`. The first start of this release moves the config file and the store over, keeping copies of both.

- Config: per-agent keys (`claude_dir`, `claude_data_dirs`, `claude_data_root`, `opencode_dir`, `agy_dir`, `provider_paths`, `summary_templates`) move under `plugins.<id>`. The file as it was is kept in `config.json.pre-plugins`. An upgraded install gets `summary_provider: agy`, so its summaries don't change. `switchyard doctor` lists what moved.
- Store: the store as it was is kept in `switchyard.db.pre-plugins`, next to `switchyard.db`.
- Panel: when more than one agent is on, every tile carries an agent tag, Claude Code tiles included.

### Rolling back

The release before this one refuses the moved config file (it rejects unknown keys) and the newer store. To go back, quit Switchyard and, in its data folder:

1. Replace `switchyard.db` with `switchyard.db.pre-plugins` (delete `switchyard.db-wal` and `switchyard.db-shm` if present).
2. Replace `config.json` with `config.json.pre-plugins`. If there is no `config.json.pre-plugins`, the install had no config file before this release: delete `config.json`.

Pins, holds, notes and tags made after the upgrade are lost.
