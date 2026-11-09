Test plugins for the plugin host's own tests (SY-44.3). Synthetic only: they read what a test
writes under their `data_dir` setting.

- `sy_test`: a configurable plugin. `<data_dir>/control.json` (`{"mode": ...}`) picks what each
  call does: `ok` (rows from `<data_dir>/sessions/*.json`, live rows from `<data_dir>/live.json`,
  prose from `<data_dir>/prose/<id>.jsonl`), `error` (throws), `crash` (kills its Worker),
  `hang` (spins), `probes` (tries what a plugin must not be able to do and reports each result as
  a row). `"only": [ids]` makes `index` an incremental pass with just those rows (`[]`: one that
  found no change). Its `resume` gives none for a `code` row, as Claude's. Its `owner` answers each owner value's `data_dir` with the Worker's count of `owner`
  calls as the pid.
- `sy_escape`: imports a file from outside its folder; the host refuses to load it.
- `sy_future`: speaks protocol 2; the host marks it incompatible.
- `sy_rogue`: hostile: its `live` answers other plugins' calls by guessing request ids and says their Workers exited, its `index` answers with a BigInt, and its `prose` floods the host with large reads. Other plugins must be unharmed.

`fixtures/sy_test/` holds `switchyard plugin test` cases for `sy_test`; `fixtures/agy/` and
`fixtures/opencode/` hold cases for the first-party plugins. opencode's status cases are its R1
pairs in `crates/core/tests/fixtures/opencode`, which `plugin test` reads as they are.
