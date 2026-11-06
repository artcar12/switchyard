#!/usr/bin/env bash
# diff-ccsessiond.sh: Switchyard's Claude Code rows against the oracle, ccsession v0.5.1's
# ccsessiond (spec §4 item 3; SY-13.5). macOS only, phase 2 only. Read-only on the real data.
#
#   scripts/diff-ccsessiond.sh [--use-running] [--port N] [--show-values] [--ts-tolerance MS]
#                              [--settle S] [--keep DIR] [--no-build] [--ccsession DIR]
#                              [--reader rust|ts]
#
# Steps: build `switchyard` (release); start a throwaway oracle (below) and wait until its first
# full index has landed; read the oracle (A: /v1/live + /v1/sessions); run
# `switchyard --once --json` (full index); wait --settle seconds (default 5: two of ccsessiond's 2 s
# index passes) and read the oracle again (B); stop the oracle; normalise and compare. Exit 0 when
# the rows match apart from the documented differences below, 1 when anything else differs, 2 when
# the harness itself failed.
#
# --reader ts reads Switchyard's side with the claude_code TypeScript plugin
# (plugins/first-party/claude_code) in place of the Rust reader: `switchyard --once --json
# --plugin-reader <that dir>` (SY-44.6). The default, rust, is the built-in reader. Everything
# else (the oracle, the normalisations, the exit codes) is the same either way.
#
# Output: counts per side, ids only on one side (8-character prefixes), and per field the number
# of rows that differ (with their id prefixes). --show-values prints full ids and both sides'
# values. That output is real session data: it goes to the terminal only, never into the repo.
# --keep DIR keeps the raw reads (oracle A/B, switchyard) in DIR, which must be outside the repo.
#
# The oracle. ccsessiond is never started, stopped or reconfigured as an installed service. The
# script runs its own copy: `git archive` of the commit pinned in
# crates/core/tests/fixtures/claude/oracle.json (checked against the tag) from --ccsession
# (default ~/Projects/ccsession) into a temp dir, started as `python3 -m ccsession.daemon` from
# there on a free 127.0.0.1 port, with:
#   - XDG_STATE_HOME -> temp dir: the API token (daemon.state_dir) is created there, not in the
#     real ~/.local/state/ccsession;
#   - XDG_CONFIG_HOME -> temp dir and --config <temp>/config.json containing {}: the reader config
#     is ccsession's defaults (claude_dir, projects_root ~/Projects, app_dirs discovered), the same
#     defaults Switchyard reads; the real ~/.config/ccsession/config.json is not read;
#   - PYTHONDONTWRITEBYTECODE=1, so not even bytecode lands outside the temp dir.
# HOME is unchanged, so it reads the real ~/.claude and desktop records, read-only (the daemon
# writes only on archive/open requests, which this script never sends). It is killed and the temp
# dir removed on exit. --use-running instead reads an already-running ccsessiond on --port
# (default 8788) with the real token (~/.local/state/ccsession/token), read-only, after checking
# through /v1/health that it is the pinned version with the default reader config. The pinned
# source is unpacked either way: the comparison uses its reader for N10.
#
# Normalisations, each with its reason and source (claude_code/mod.rs means the "Deliberate
# differences from ccsession" list in crates/core/src/providers/claude_code/mod.rs):
#   N1  Envelopes. Switchyard prints {at, live, sessions}; the oracle serves /v1/live
#       {machine, now, sessions} and /v1/sessions {sessions, removed, cursor, reset}. live is
#       compared with /v1/live's sessions and sessions with /v1/sessions' sessions; at, now,
#       cursor, removed and reset are dropped (read at different moments; cursor is the daemon's
#       change counter). /v1/sessions has no pages: one request without a cursor returns every
#       row. Source: snapshot.v1.json $comment (1); daemon.py `query`.
#   N2  machine moves from the oracle's envelope onto each of its rows (sessions rows take the
#       /v1/live envelope's). It is the real host name, so both sides are compared as placeholders
#       ("<host>" when a row's machine is the oracle's, else "<another host>") and the name itself
#       is never printed, not even with --show-values. Source: snapshot.v1.json $comment (1).
#   N3  Switchyard's account_id is Session v1's account; Switchyard's account (the label) has no
#       oracle counterpart and is dropped. Source: snapshot.v1.json $comment (2).
#   N4  provider and class are new keys, dropped; only provider claude_code rows are compared
#       (opencode and agy have no oracle). Source: snapshot.v1.json $comment (3); spec §4 item 5.
#   N5  Closed rows. A key the oracle leaves out reads as null (Session v1 is open: index rows
#       carry no pid, started, entrypoint, waiting_for). On a live row with no index row, where
#       ccsession leaves out branch, summary, needs_user, the prompts, created, last, turns, prs
#       and project_source, Switchyard's empty values are accepted: null, turns 0, prs [], and
#       project_source by the cwd rule ("cwd" with a project, else "none"). Source:
#       snapshot.v1.json $comment (4); claude_code/mod.rs "A live session with no index row".
#   N6  Order. Rows are matched by id (a live id held by two processes: by id and pid); list order
#       is ignored. Both sort sessions by last, newest first, but break ties differently (Switchyard
#       by provider and id, ccsessiond by its dict order), and live order is directory order in
#       ccsession, sorted in Switchyard. Source: engine/mod.rs `rebuild`; daemon.py `query`;
#       claude_code/mod.rs "Directory listings are sorted".
#   N7  Moments. The two sides read at different moments, so rows that changed between oracle
#       read A (before switchyard) and B (--settle s after it), or that are in only one of A and
#       B, are excluded and counted as "in flux". This also covers a half-written live file or
#       record, which ccsessiond skips for that read and Switchyard reads as its last good content
#       (claude_code/mod.rs "Passing read failures"). Everything else, timestamps included, must
#       match exactly: both read the same files and truncate transcript times to the second the
#       same way. --ts-tolerance MS loosens created, last, started, status_since and resets_at by
#       MS (default 0). Source: SY-13.5 (sides read at different moments).
#   N8  needs_user: Switchyard reads postTurnSummary.needs_action first (a boolean, or text:
#       true when non-blank after strip()), ccsession only needs_user. A difference is accepted
#       when one of the session's desktop records has a needs_action that reads as Switchyard's
#       value and a needs_user equal to the oracle's.
#       Source: claude_code/mod.rs, first item; fixture divergences/needs-action.json.
#   N9  Not normalised: owner ({data_dir, pid}) and every other key are compared as they are, and
#       so are the narrow reads in claude_code/mod.rs "Values ccsession would crash on or coerce"
#       other than N11/N12 (a non-string cwd, timestamp or id; a live file with a bad pid or
#       sessionId). Those would crash or coerce in the oracle; if they ever show up they are
#       reported, to be checked by hand against that list.
#   N10 Stale rows. ccsessiond keeps a row whose transcript, read again, no longer makes one (no
#       turns, no record); Switchyard removes it. A cli row only in the oracle is accepted when its
#       transcript exists and the pinned reader, run over it now, finds no turns. Source:
#       claude_code/mod.rs "A transcript read again"; fixture divergences/stale-row-removed.json.
#   N11 ccsession's created 0 is Switchyard's null, and its negative turns (completedTurns) is
#       Switchyard's 0. Source: claude_code/mod.rs "Values ccsession would crash on or coerce".
#   N12 A lone surrogate escape in ccsession's text is U+FFFD in Switchyard's; the oracle's strings
#       get the same replacement. Source: as N11.
#   N13 Context-led prompts (SY-43). A user prompt whose text leads with closed
#       <system-reminder> or <artifact-view-context> blocks (the desktop app adds them; a session
#       started from another one gets its brief that way) is read past them: it counts as a turn
#       and its own text is the prompt, where ccsession's text rule (no leading `<`) skips it; an
#       interrupt before it no longer makes the outcome interrupted. A difference in first_prompt,
#       last_prompt, turns or outcome is accepted when the pinned reader, run
#       over the session's transcript now, gives the oracle's value, and gives Switchyard's when
#       each such entry's text is first unwrapped by SY-43's rule (ported in
#       diff_ccsessiond.py). Where the transcript alone gives no prompt or turns, the oracle's value
#       is the record's fallback and only Switchyard's side must match. Source: transcript.rs
#       `unwrap_context`; fixture divergences/context-led-prompt.json. (SY-42's prompt rules feed
#       only last_prompt_at, the hold clear, which the oracle has no counterpart for.)
#   N14 Background shells (31c7c09, after SY-13.5). A Bash result whose toolUseResult has a
#       backgroundTaskId starts a background shell from the call's time; it runs, like a
#       background agent, until a final notification for its id or a TaskStop on it, and keeps a
#       live session the live file calls idle busy from the earliest launch (idle from the last
#       end once none runs). ccsession tracks agents only. A difference in a live row's status or
#       status_since is accepted when the oracle has it idle, the pinned reader's facts leave it
#       idle, and ccsession's _lay_over with the facts of a pinned reader that also tracks shells
#       (diff_ccsessiond.py) gives Switchyard's status and status_since. Source: transcript.rs
#       SHELL_TOOL; fixture divergences/background-shell-transcript.json.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/.." && pwd)
ccsession="$HOME/Projects/ccsession"
use_running=0 port="" show=() tol=0 settle=5 keep="" build=1 reader=rust
need() { [ $# -ge 2 ] || { echo "diff-ccsessiond: $1 needs a value" >&2; exit 2; }; }
while [ $# -gt 0 ]; do
  case "$1" in
    --use-running) use_running=1 ;;
    --port) need "$@"; port=$2; shift ;;
    --show-values) show=(--show-values) ;;
    --ts-tolerance) need "$@"; tol=$2; shift ;;
    --settle) need "$@"; settle=$2; shift ;;
    --keep) need "$@"; keep=$2; shift ;;
    --no-build) build=0 ;;
    --ccsession) need "$@"; ccsession=$2; shift ;;
    --reader) need "$@"; reader=$2; shift
      case "$reader" in rust|ts) ;; *) echo "diff-ccsessiond: --reader is rust or ts" >&2; exit 2 ;; esac ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    *) echo "diff-ccsessiond: unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ "$(uname -s)" = Darwin ] || { echo "diff-ccsessiond: macOS only (spec §4 item 3)" >&2; exit 2; }
if [ -n "$keep" ]; then
  case "$keep" in /*) ;; *) keep="$PWD/$keep" ;; esac
  # The nearest existing ancestor, resolved, decides (nothing is created before the check).
  probe=$keep
  while [ ! -d "$probe" ]; do probe=$(dirname "$probe"); done
  case "$(cd "$probe" && pwd -P)/" in
    "$(cd "$repo" && pwd -P)/"*) echo "diff-ccsessiond: --keep must be outside the repo (real data)" >&2; exit 2 ;;
  esac
  mkdir -p "$keep"
fi

py=${PYTHON:-python3}
"$py" -c 'import sys; sys.exit(sys.version_info < (3, 11))' \
  || { echo "diff-ccsessiond: needs Python 3.11+ (ccsession's floor); set PYTHON" >&2; exit 2; }
helper=("$py" -I -B "$here/diff_ccsessiond.py")

tmp=$(mktemp -d "${TMPDIR:-/tmp}/diff-ccsessiond.XXXXXX")
oracle_pid=""
stop_oracle() {
  if [ -n "$oracle_pid" ]; then
    kill "$oracle_pid" 2>/dev/null || true
    wait "$oracle_pid" 2>/dev/null || true
    oracle_pid=""
  fi
}
cleanup() {
  stop_oracle
  if [ -n "$keep" ]; then
    cp "$tmp"/oracle-a.json "$tmp"/oracle-b.json "$tmp"/switchyard.json "$keep"/ 2>/dev/null || true
  fi
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 2' INT TERM

if [ "$build" = 1 ]; then
  cargo build --release --quiet --manifest-path "$repo/Cargo.toml" -p switchyard-cli || exit 2
fi
sy="$repo/target/release/switchyard"
[ -x "$sy" ] || { echo "diff-ccsessiond: $sy not built" >&2; exit 2; }

# The pinned oracle source, unpacked in both modes (compare uses its reader for N10).
pin="$repo/crates/core/tests/fixtures/claude/oracle.json"
tag=$("$py" -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["tag"])' "$pin")
commit=$("$py" -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "$pin")
got=$(git -C "$ccsession" rev-parse "$tag^{commit}" 2>/dev/null) || got=""
[ "$got" = "$commit" ] \
  || { echo "diff-ccsessiond: $ccsession tag $tag is not the pinned commit" >&2; exit 2; }
mkdir -p "$tmp/src" "$tmp/state" "$tmp/config/ccsession"
git -C "$ccsession" archive "$commit" ccsession | tar -x -C "$tmp/src"

if [ "$use_running" = 1 ]; then
  port=${port:-8788}
  token="${XDG_STATE_HOME:-$HOME/.local/state}/ccsession/token"
  "${helper[@]}" wait --port "$port" --token-file "$token" --timeout 5 \
    || { echo "diff-ccsessiond: no ccsessiond answering on 127.0.0.1:$port" >&2; exit 2; }
  "${helper[@]}" check --port "$port" --token-file "$token" --version "$tag" || exit 2
else
  echo '{}' > "$tmp/config/ccsession/config.json"
  port=${port:-$("$py" -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')}
  token="$tmp/state/ccsession/token"
  (cd "$tmp/src" && exec env PYTHONPATH="$tmp/src" PYTHONDONTWRITEBYTECODE=1 \
      XDG_STATE_HOME="$tmp/state" XDG_CONFIG_HOME="$tmp/config" \
      "$py" -m ccsession.daemon --config "$tmp/config/ccsession/config.json" --port "$port" \
      >"$tmp/oracle.log" 2>&1) &
  oracle_pid=$!
  # The full index is in when the daemon's transcript count reaches this (ccsession's glob; cowork
  # transcripts come on top, so it is a lower bound).
  shopt -s nullglob
  transcripts=("${CLAUDE_CONFIG_DIR:-$HOME/.claude}"/projects/*/*.jsonl)
  shopt -u nullglob
  echo "oracle: ccsessiond $tag (${commit:0:7}) on 127.0.0.1:$port, waiting for its index (${#transcripts[@]} transcripts)" >&2
  if ! "${helper[@]}" wait --port "$port" --token-file "$token" --pid "$oracle_pid" \
      --expect-transcripts "${#transcripts[@]}" --timeout 300; then
    sed 's/^/  oracle: /' "$tmp/oracle.log" | tail -20 >&2
    exit 2
  fi
fi

"${helper[@]}" fetch --port "$port" --token-file "$token" --out "$tmp/oracle-a.json" || exit 2
# The full index: `--once --json` waits for it once the CLI has --prime-only (its fast path);
# before that it needs --full.
sy_args=(--once --json)
"$sy" --help 2>/dev/null | grep -q -- '--prime-only' || sy_args+=(--full)
if [ "$reader" = ts ]; then sy_args+=(--plugin-reader "$repo/plugins/first-party/claude_code"); fi
start=$(date +%s)
"$sy" "${sy_args[@]}" > "$tmp/switchyard.json" 2> "$tmp/switchyard.err" \
  || { cat "$tmp/switchyard.err" >&2; exit 2; }
echo "switchyard ($reader reader): --once --json took $(( $(date +%s) - start )) s" \
     "($(wc -l < "$tmp/switchyard.err" | tr -d ' ') stderr lines)" >&2
sleep "$settle"
"${helper[@]}" fetch --port "$port" --token-file "$token" --out "$tmp/oracle-b.json" || exit 2
stop_oracle

set +e
"${helper[@]}" compare --oracle-a "$tmp/oracle-a.json" --oracle-b "$tmp/oracle-b.json" \
  --switchyard "$tmp/switchyard.json" --oracle-src "$tmp/src" --ts-tolerance "$tol" \
  ${show[@]+"${show[@]}"}
rc=$?
set -e
[ "$rc" -le 1 ] || exit 2
exit "$rc"
