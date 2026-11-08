# SY-44.9: provider plugins on the Latitude

Step 5 of `spikes/LATITUDE-SESSION.md`, rerun 2026-11-07 at commit 7ed1023, after the P6 swap: the plugins read and the Rust readers are their shadow. A first run on 2026-11-06 at 710261d, before the swap, was never handed back; this replaces it, and its figures are quoted only where they compare. Paths are reduced to `~`. Counts, timings and kinds only.

## Summary for the parent

- Tests (B), fixtures (C) and shadow on real data (D) are clean: 559 passed, 0 failed, and 0 differences on all three agents.
- Doctor and the app both say the plugin reads for agy, claude_code and opencode, with the Rust reader shadow running (D, G).
- **The Claude live shadow differs after an hour in the app** (G): 91 index passes differ on `resume` (471 field differences), and 14 live passes differ across eleven fields. agy and opencode are clean. A one-shot `plugin shadow` right after is clean for Claude too (47 rows, 0 differ), so this only shows in the app's continuous shadow.
- **Idle CPU, on the `/proc` figures:** the three plugins alone idle at 2.35 to 2.65%, inside 3%. The full shadow idles at 2.37 to 3.40%, two of three rounds over 3%. The baseline (no plugin) was half of the 11-06 run's, so this was a quieter machine; the 11-06 run, pre-swap, had 4.2 to 4.4% and 4.3 to 5.6%. See part E.
- **`scripts/measure-plugin-idle.py` still can't judge 3% on Linux:** procps `ps` prints TIME in whole seconds, so every figure over a 60 s window is a multiple of 1.67%. Part E has both sets; use the `/proc` set.
- **The inotify watch tests still don't run on Linux in the repo:** they're gated to macOS. Ungated, in a throwaway copy, they pass. See part B.
- **One command in part C is still wrong as written:** `crates/core/tests/fixtures/claude` has no cases at its top level. See part C.

## A. Setup

- `git pull origin main`: fast-forwarded to 7ed1023.
- Tools: all present. cargo 1.99.0, curl, unzip, Python 3.12.3, sqlite3 3.50.6 (from the Android SDK platform-tools, not apt), Node v24.14.1, `/usr/bin/time`.
- `scripts/fetch-deno.sh` printed `~/RNProjects/switchyard/target/deno/2.9.8/deno`.
- `SWITCHYARD_DENO` and `CARGO_TARGET_DIR=$PWD/target` set in every shell.

```
Model name: Intel(R) Core(TM) i7-7820HQ CPU @ 2.90GHz
7.0.0-42-generic
nproc 8
Mem: total 31, used 4, free 23, shared 0, buff/cache 4, available 26 (GiB)
AC power, battery Full
powerprofilesctl: balanced
```

## B. Tests

`SWITCHYARD_REQUIRE_DENO=1 cargo test --workspace --locked`: exit 0. 559 passed, 0 failed, 2 ignored. No `FAILED` or `panicked` lines.

Ignored, by the code on every OS: `platform::tests::process_table_read_cost` (a measurement) and `first_full_index_of_a_synthetic_corpus` (writes ~300 MB, by hand).

The Linux AC #3 tests (`platform::linux`, `platform::start`, the Claude owner `linux_*` tests, the XDG path tests in `model::config` and `model::project_classes`, `open::tests::linux_*`) all passed.

**Inotify: no test in the repo exercises it on Linux.** The step says the watch tests run only on Linux; they are gated the other way:

- `crates/core/src/platform/watch.rs:601`: `#[cfg(all(test, target_os = "macos"))]`
- `crates/core/tests/index_on_change.rs:8`: `#![cfg(target_os = "macos")]`

As on 11-06, I extracted HEAD with `git archive` to a throwaway copy, removed both gates, ran the tests there and deleted the copy:

| Test (ungated, throwaway copy) | Result |
|---|---|
| `platform::watch::tests::a_write_under_a_root_is_told_with_its_root_and_a_lost_root_says_so` | ok |
| `platform::watch::tests::a_missing_root_or_a_file_is_refused_with_a_reason` | ok |
| `a_new_session_a_new_turn_a_title_and_an_archive_each_show_within_2_s` (`index_on_change`) | ok, 13.85 s |

The gates could go. That's a code change, so it's left to the parent.

## C. Fixtures through the plugins

`cargo build --release --locked -p switchyard-cli`: ok.

| Command `--fixtures` | Last line |
|---|---|
| `plugins/test/fixtures/agy` | 7 cases, 0 failed |
| `crates/core/tests/fixtures/opencode` | 12 cases, 0 failed |
| `plugins/test/fixtures/opencode` | 1 cases, 0 failed |
| `crates/core/tests/fixtures/claude` (as written) | **exit 1**, see below |
| `crates/core/tests/fixtures/claude/reader` (my correction) | 24 cases, 0 failed |
| `crates/core/tests/fixtures/claude/divergences` (my correction) | 5 cases, 0 failed |

Every case was `ok`. The command as written fails with:

```
switchyard plugin test: no cases in crates/core/tests/fixtures/claude (each is a folder with expected.json, or an X.sql and X.expected.json pair, or a Claude reader case X.json)
```

The folder holds `reader/`, `divergences/`, `sessions/`, `schema/`; I pointed the command at the two the spec names for `switchyard plugin test` ("reader and divergences"). Either the step or the runner needs the fix.

## D. Real data on this machine

`switchyard doctor` (before the app had run on this build):

```
providers: read with the defaults (no config file)
process table: 323 processes
provider claude_code: 33 sessions, 2 live; 37 transcripts, 29 desktop records
provider claude_code: skipped 0 transcript lines, 0 live files, 0 desktop records
provider opencode: 10 sessions, 0 live
provider agy: 40 sessions, 0 live
index claude_code: on change, 3 folders can be watched
index opencode: on change, 1 folder can be watched
index agy: on change, 1 folder can be watched
index <each> in the app: watching its folders, a fallback index every 60 s
plugin runtime: deno at ~/RNProjects/switchyard/target/deno/2.9.8/deno
plugins: no third-party ones
plugin agy / claude_code / opencode: reader: its rows are served and written to the store
plugin agy / claude_code / opencode: the plugin reads; the built-in Rust reader runs beside it as its shadow (the rollback: plugins.<id>.reader: "rust") (going by this shell's deno: the app hasn't recorded what it reads)
plugin agy / claude_code / opencode shadow: counts are from when the Rust reader read (the app starts them again when it next runs)
```

`switchyard plugin shadow --of <id> plugins/first-party/<id>`:

```
claude_code: 33 rows on both sides, 0 only in claude_code, 0 only in the plugin, 0 differ
agy:         40 rows on both sides, 0 only in agy, 0 only in the plugin, 0 differ
opencode:    10 rows on both sides, 0 only in opencode, 0 only in the plugin, 0 differ
```

All three agents have data here. Linux desktop-beta records (AC #3): the Claude desktop beta is still installed (`claude-desktop` 4.4212.0, deb) and signed in (this session runs inside it). Doctor shows it: 29 desktop records, 0 skipped.

## E. Idle CPU

Machine state: AC, `balanced`. Nothing else was started, but the Claude desktop app with this session stayed open throughout. `cargo build --release --locked -p switchyard-core --example plugin_idle`: ok.

### As instructed: don't use these figures

`ps` on Linux gives whole seconds, so these are all multiples of 1.67%. A Deno 0.00% here isn't Deno failing to start (its RSS shows it running) but under 1 s of CPU in the window; by the step's rule those rounds don't count.

```
 18:51:00 up 23 min,  1 user,  load average: 4.85, 3.50, 1.67
case               round  engine %  deno %  total %  engine RSS MB  deno RSS MB
claude_code,agy,opencode alone     1      3.33    1.67     5.00           24.1        161.3
no plugin              1      1.67    0.00     1.67           11.8          0.0
claude_code,agy,opencode alone     2      0.00    1.67     1.67           23.9        167.5
no plugin              2      0.00    0.00     0.00           11.8          0.0
claude_code,agy,opencode alone     3      0.00    1.67     1.67           24.0        209.4
no plugin              3      0.00    0.00     0.00           11.8          0.0
 18:57:30 up 29 min,  1 user,  load average: 1.80, 2.25, 1.70

 18:57:30 up 29 min,  1 user,  load average: 1.80, 2.25, 1.70
case               round  engine %  deno %  total %  engine RSS MB  deno RSS MB
all shadow             1      1.67    0.00     1.67           50.7        234.2
no plugin              1      1.67    0.00     1.67           11.8          0.0
all shadow             2      3.33    1.67     5.00           60.0        255.0
no plugin              2      0.00    0.00     0.00           11.9          0.0
all shadow             3      1.67    1.67     3.33           50.8        250.4
no plugin              3      0.00    0.00     0.00           12.0          0.0
 19:10:31 up 42 min,  1 user,  load average: 2.29, 2.49, 2.16
```

### Rerun with `/proc`: use these

A scratch copy of the script, not committed. The only change: each process's CPU comes from `/proc/<pid>/stat` utime+stime (10 ms ticks) instead of `ps` TIME. Same flags as the step, run straight after the first set.

```
 19:10:31 up 42 min,  1 user,  load average: 2.29, 2.49, 2.16
case               round  engine %  deno %  total %  engine RSS MB  deno RSS MB
claude_code,agy,opencode alone     1      1.55    0.83     2.38           23.5        210.9
no plugin              1      0.87    0.00     0.87           11.4          0.0
claude_code,agy,opencode alone     2      1.73    0.92     2.65           24.0        201.5
no plugin              2      0.78    0.00     0.78           11.6          0.0
claude_code,agy,opencode alone     3      1.57    0.78     2.35           23.6        188.9
no plugin              3      0.85    0.00     0.85           11.4          0.0
 19:17:01 up 49 min,  1 user,  load average: 2.67, 2.70, 2.37

 19:17:01 up 49 min,  1 user,  load average: 2.67, 2.70, 2.37
case               round  engine %  deno %  total %  engine RSS MB  deno RSS MB
all shadow             1      2.02    1.38     3.40           50.6        236.9
no plugin              1      0.78    0.00     0.78           11.4          0.0
all shadow             2      1.62    0.75     2.37           41.7        231.3
no plugin              2      0.73    0.00     0.73           11.4          0.0
all shadow             3      2.02    1.15     3.17           51.6        233.0
no plugin              3      0.75    0.00     0.75           11.2          0.0
 19:30:02 up  1:02,  1 user,  load average: 2.81, 2.59, 2.54
```

Deno ran in every plugin round. Plugins alone: inside 3% in all three rounds. Full shadow: over 3% in rounds 1 and 3. The extra cost over no plugin is about 1.5 to 1.9% (alone) and 1.6 to 2.6% (shadow).

Compared with the 11-06 `/proc` run (pre-swap, same flags except the shadow run there added `--together`): alone 4.21 to 4.44%, shadow 4.28 to 5.56%, baseline 1.36 to 1.61%. Today's baseline is about half that (0.73 to 0.87%), and doctor showed 2 live Claude sessions against 5, so less agent activity explains at least part of the drop; nothing here separates that from any code change.

## F. Full index time

After one warm-up run. Seconds:

| Run | Built-in real / user / sys | `--plugin-reader claude_code` real / user / sys |
|---|---|---|
| 1 | 0.61 / 0.56 / 0.05 | 1.69 / 1.83 / 0.37 |
| 2 | 0.58 / 0.53 / 0.05 | 1.80 / 1.96 / 0.37 |
| 3 | 0.58 / 0.53 / 0.05 | 1.73 / 1.84 / 0.38 |

This machine has 37 transcripts, so these say little about a large corpus.

## G. Live, in the app

- `npm ci`: ok. `npm run tauri build -- --debug`: ok, no missing system packages.
- Started 19:32 from a shell with `SWITCHYARD_DENO` set: `target/debug/switchyard-app`.
- Every `[plugins]` line in the app log (timestamps and pid dropped). No line says the Rust reader reads, a plugin can't run, or there's no shadow thread:

```
[plugins] agy: Reader
[plugins] claude_code: Reader
[plugins] opencode: Reader
[plugins] agy: the plugin reads; Rust reader shadow running, counts in ~/.local/share/com.artcar12.switchyard/shadow/agy.json
[plugins] claude_code: the plugin reads; Rust reader shadow running, counts in ~/.local/share/com.artcar12.switchyard/shadow/claude_code.json
[plugins] opencode: the plugin reads; Rust reader shadow running, counts in ~/.local/share/com.artcar12.switchyard/shadow/opencode.json
[engine] primed in 1469 ms: 8 live, 85 sessions
```

- Early `switchyard doctor`, once the app was up: each `plugin <id>:` line says `reader: its rows are served and written to the store`, and `the plugin reads; the built-in Rust reader runs beside it as its shadow`. Each `plugin <id> shadow:` line said `no counts yet`. Doctor also prints the 11-06 counts as `kept from when the Rust reader read`, all clean.

- Arthur used Claude as usual from 19:32 to 20:24 local (0.9 h by the counts). The app stayed up; the log has no other `[plugins]` lines and no errors or panics.
- `switchyard doctor` afterwards, the current `plugin <id> shadow:` lines verbatim:

```
plugin agy shadow: clean over 0.9 h run since 2026-11-08 00:32 UTC (updated 2026-11-08 01:24 UTC), the Rust reader shadowing the plugin: index 53 settled of 55 passes, 0 differ (only rust 0, only plugin 0, duplicates 0), most rows 40; live 6253 settled of 6255 passes, 0 differ (only rust 0, only plugin 0, duplicates 0), most rows 0; prose 40 checked, 0 differ (errors: plugin 0, rust 0); manifest same; plugin errors 0, rust errors 0, panics 0
plugin claude_code shadow: DIFFERS over 0.9 h run since 2026-11-08 00:32 UTC (updated 2026-11-08 01:24 UTC), the Rust reader shadowing the plugin: index 101 settled of 737 passes, 91 differ (only rust 0, only plugin 0, duplicates 0; fields: resume 471), most rows 47; live 5490 settled of 6197 passes, 14 differ (only rust 0, only plugin 0, duplicates 0; fields: branch 3, created 3, first_prompt 3, host_session_id 3, last 11, last_message 8, last_prompt 3, last_reply 6, needs_user 3, summary 3, turns 3), most rows 9; prose 199 checked, 0 differ (errors: plugin 0, rust 0); manifest same; plugin errors 0, rust errors 0, panics 0
plugin opencode shadow: clean over 0.9 h run since 2026-11-08 00:32 UTC (updated 2026-11-08 01:24 UTC), the Rust reader shadowing the plugin: index 1561 settled of 1563 passes, 0 differ (only rust 0, only plugin 0, duplicates 0), most rows 10; live 6253 settled of 6255 passes, 0 differ (only rust 0, only plugin 0, duplicates 0), most rows 0; prose 10 checked, 0 differ (errors: plugin 0, rust 0); manifest same; plugin errors 0, rust errors 0, panics 0
```

(Doctor also repeats each agent's 11-06 counts as `kept from when the Rust reader read`, all clean; not repeated here.)

- **The Claude shadow differs.** Index: 91 of 101 settled passes differ, on `resume` only (471 field differences, so a few rows per pass), and only 101 of 737 passes settled. Live: 14 of 5490 settled passes differ, across eleven fields, mostly `last` and `last_message`. No rows only on one side, no duplicates, no errors or panics, prose all equal. The counts file (`shadow/claude_code.json`) holds the same counts and field names and nothing finer, so which way `resume` differs isn't recorded.
- The one-shot comparison from part D, rerun straight after the hour, is clean: `claude_code: 47 rows on both sides, 0 only in claude_code, 0 only in the plugin, 0 differ` (agy 40 and opencode 10, also 0 differ). So the `resume` difference shows only in the app's continuous shadow, not in a single read of the same data.
- In the 11-06 run (pre-swap, plugin as the shadow) the same 0.6 h of use was clean on every field.

Arthur, asked whether the app's tiles looked right and whether anything was missing: "Looked right"

## H. Hand back

- Departures from the step: the corrected Claude fixture paths (C), the ungated watch tests in a throwaway copy (B), and the `/proc` rerun from a scratch script (E). The test log went to `/tmp/sy-test.log` as written. No repo code changed.
- `~/.claude/skills/working-standard/` doesn't exist on this machine, so that standard wasn't read. The step's own rules were followed; Backlog wasn't touched.
