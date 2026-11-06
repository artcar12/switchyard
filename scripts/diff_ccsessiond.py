#!/usr/bin/env python3
"""Helper for scripts/diff-ccsessiond.sh: talks to the oracle ccsessiond and compares its rows with
`switchyard --once --json --full`. The normalisations are listed in diff-ccsessiond.sh's header;
each one below names its number there (N1..N12).

  diff_ccsessiond.py wait    --port P --token-file F [--pid PID] [--expect-transcripts N] [--timeout S]
  diff_ccsessiond.py check   --port P --token-file F --version V
  diff_ccsessiond.py fetch   --port P --token-file F --out FILE
  diff_ccsessiond.py compare --oracle-a A --oracle-b B --switchyard S --oracle-src DIR
                             [--show-values] [--ts-tolerance MS]

Standard library only. Reads; never writes outside the paths it is given. By default it prints
field names, counts and 8-character id prefixes, never titles, prompts, paths or other values;
--show-values prints full ids and both sides' values (to the terminal only). Exit codes: 0 clean,
1 undocumented differences, 2 the helper itself failed.
"""
import argparse
import glob
import json
import os
import re
import sys
import time
import urllib.request

# ccsessiond's INDEX_POLL (daemon.py), for the wait.
INDEX_POLL = 2.0
TS_KEYS = ("created", "last", "started", "status_since", "resets_at")
# Every key of a Session v1 row as Switchyard writes it after N3/N4 (schema snapshot.v1.json's
# required keys, minus provider/class, with account_id renamed to account and the label dropped).
ROW_KEYS = ("id", "machine", "account", "instance", "kind", "project", "project_source", "cwd",
            "branch", "title", "summary", "needs_user", "first_prompt", "last_prompt", "last_reply",
            "created", "last", "turns", "archived", "dormant", "outcome", "error_kind", "api_status",
            "resets_at", "prs", "host_session_id", "entrypoint", "pid", "started", "status_since",
            "waiting_for", "status", "owner")
# N5: what Switchyard writes for a key ccsession leaves out of a live row with no index row.
LIVE_ONLY_DEFAULTS = {"turns": 0, "prs": []}
LONE_SURROGATE = re.compile("[\ud800-\udfff]")
# The reader config the oracle must run with (ccsession's defaults, which Switchyard reads too).
DEFAULT_READER = {"app_dirs_discovered": True, "min_path_mentions": 3}


class HarnessError(Exception):
    pass


# ---------------------------------------------------------------- HTTP

def get(port, token, path, timeout=30):
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}",
                                 headers={"Authorization": f"Bearer {token}",
                                          "Host": f"127.0.0.1:{port}"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.load(r)


def token_of(path):
    with open(path) as f:
        return f.read().strip()


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except PermissionError:
        return True
    except OSError:
        return False


def cmd_wait(a):
    """Until /v1/live answers, then (with --expect-transcripts) until the daemon's first full index
    scan has landed: health.counts.transcripts reaches the transcript count. prime() reads only the
    live sessions' transcripts; the full scan runs in the index loop right after. With --pid, stops
    as soon as that process (the oracle) has exited."""
    deadline = time.monotonic() + a.timeout
    token = None
    while True:
        if a.pid and not alive(a.pid):
            raise HarnessError("the oracle exited before answering")
        try:
            token = token or token_of(a.token_file)
            get(a.port, token, "/v1/live", timeout=5)
            break
        except (OSError, ValueError):
            if time.monotonic() > deadline:
                raise HarnessError("the oracle didn't answer /v1/live in time")
            time.sleep(0.2)
    if a.expect_transcripts is None:
        return 0
    while True:
        if a.pid and not alive(a.pid):
            raise HarnessError("the oracle exited during its first index scan")
        h = get(a.port, token, "/v1/health")
        n = (h.get("counts") or {}).get("transcripts", 0)
        if n >= a.expect_transcripts:
            # One more index pass, so rows the full scan applied are settled.
            time.sleep(INDEX_POLL + 0.5)
            return 0
        if time.monotonic() > deadline:
            raise HarnessError(f"the oracle's index has {n} of {a.expect_transcripts} transcripts "
                               f"after {a.timeout:.0f} s")
        time.sleep(0.5)


def cmd_check(a):
    """--use-running: the running daemon must be the pinned version with the default reader config
    (claude_dir and projects_root as Switchyard's defaults, app dirs discovered)."""
    h = get(a.port, token_of(a.token_file), "/v1/health")
    problems = []
    if h.get("ccsession") != a.version.lstrip("v"):
        problems.append(f"it is ccsession {h.get('ccsession')}, not {a.version}")
    cfg = h.get("config") or {}
    home = os.path.expanduser("~")
    want = dict(DEFAULT_READER,
                claude_dir=os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(home, ".claude"),
                projects_root=os.path.join(home, "Projects"))
    for k, v in want.items():
        if cfg.get(k) != v:
            problems.append(f"its reader config {k} isn't the default")
    if problems:
        raise HarnessError("the running ccsessiond can't be the oracle: " + "; ".join(problems))
    return 0


def cmd_fetch(a):
    """/v1/live and /v1/sessions into one file. /v1/sessions has no pages in v0.5.1: without a
    cursor one response holds every row (the cursor is a change counter, not a page token)."""
    token = token_of(a.token_file)
    live = get(a.port, token, "/v1/live")
    sessions = get(a.port, token, "/v1/sessions")
    with open(a.out, "w") as f:
        json.dump({"live": live, "sessions": sessions, "fetched_ms": int(time.time() * 1000)}, f)
    return 0


# ---------------------------------------------------------------- normalise

def fffd(v):
    """N12: a lone surrogate in ccsession's text is U+FFFD in Switchyard's."""
    if isinstance(v, str):
        return LONE_SURROGATE.sub("�", v)
    if isinstance(v, list):
        return [fffd(x) for x in v]
    if isinstance(v, dict):
        return {k: fffd(x) for k, x in v.items()}
    return v


def norm_oracle(rows, machine):
    """N2, N5, N12 for oracle rows: machine onto every row; absent keys as null (Session v1 is
    open), remembered in _absent."""
    out = []
    for r in rows:
        if not isinstance(r, dict) or not isinstance(r.get("id"), str):
            raise HarnessError("an oracle row has no string id")
        n = {k: fffd(r.get(k)) for k in ROW_KEYS}
        n["machine"] = "<host>"  # N2: the real name is never printed
        n["_absent"] = sorted(k for k in ROW_KEYS if k not in r and k != "machine")
        out.append(n)
    return out


def norm_switchyard(rows, machine):
    """N2, N3, N4 for Switchyard rows: claude_code only; account_id is Session v1's account; the
    label, provider and class are dropped; machine is a placeholder saying whether it is the
    oracle's."""
    out = []
    for r in rows:
        if r.get("provider") != "claude_code":
            continue
        n = {k: r.get(k) for k in ROW_KEYS}
        n["account"] = r.get("account_id")
        n["machine"] = "<host>" if r.get("machine") == machine else "<another host>"
        out.append(n)
    return out


def keyed(rows):
    """N6: by id; a repeated id (two live processes on one session) gets its pid too."""
    count = {}
    for r in rows:
        count[r["id"]] = count.get(r["id"], 0) + 1
    return {(r["id"] if count[r["id"]] == 1 else f"{r['id']}@{r.get('pid')}"): r for r in rows}


def strip(r):
    return {k: v for k, v in r.items() if not k.startswith("_")}


# ---------------------------------------------------------------- real files (N8, N10)

def app_support():
    return os.path.join(os.path.expanduser("~"), "Library", "Application Support")


def post_turn_summaries():
    """cliSessionId -> [postTurnSummary] of every desktop record (read-only); an id can have a
    record under more than one instance."""
    out = {}
    for base in sorted(glob.glob(os.path.join(app_support(), "Claude*"))):
        for sub in ("claude-code-sessions", "local-agent-mode-sessions"):
            for f in glob.glob(os.path.join(base, sub, "*", "*", "local_*.json")):
                try:
                    with open(f) as fh:
                        j = json.load(fh)
                except (OSError, ValueError):
                    continue
                if isinstance(j, dict) and j.get("cliSessionId"):
                    pts = j.get("postTurnSummary")
                    out.setdefault(j["cliSessionId"], []).append(pts if isinstance(pts, dict) else {})
    return out


def stale_row(sid, reader):
    """N10: the session's transcript exists, has no desktop record, and a fresh read of it has no
    turns: a row ccsessiond kept from an earlier read of a since-rewritten transcript."""
    claude_dir = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
    paths = glob.glob(os.path.join(glob.escape(claude_dir), "projects", "*", glob.escape(sid) + ".jsonl"))
    if len(paths) != 1:
        return False
    try:
        facts = reader.scan_transcript(paths[0], os.path.join(os.path.expanduser("~"), "Projects"))
    except OSError:
        return False
    return not facts.get("turns")


# ---------------------------------------------------------------- N13 (SY-43)

# SY-43 (transcript.rs `unwrap_context`): a user prompt that leads with closed context blocks the
# desktop app adds is read past them, so it counts as a turn and its own text is the prompt;
# ccsession's text rule (no leading `<`) skips it.
CONTEXT_TAGS = ("system-reminder", "artifact-view-context")
INTERRUPTED = "[Request interrupted by user"


def past_context(txt):
    while True:
        for tag in CONTEXT_TAGS:
            if not txt.startswith("<" + tag):
                continue
            after = txt[len(tag) + 1:]
            if after[:1] not in (">", " ", "\t", "\n") or not after:
                continue
            close = "</" + tag + ">"
            end = after.find(close)
            if end < 0:
                return txt
            txt = after[end + len(close):].strip()
            break
        else:
            return txt


def unwrap_context(txt):
    """transcript.rs `unwrap_context`: `txt` (stripped) without the closed context blocks it
    leads with; as is when the rest still holds a closing tag."""
    rest = past_context(txt)
    if len(rest) < len(txt) and any(f"</{t}>" in rest for t in CONTEXT_TAGS):
        return txt
    return rest


def transcript_of(sid):
    """The session's one transcript (CLI and Code under claude_dir, Cowork under its record's
    folder), or None."""
    claude_dir = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
    name = glob.escape(sid) + ".jsonl"
    paths = glob.glob(os.path.join(glob.escape(claude_dir), "projects", "*", name))
    paths += glob.glob(os.path.join(glob.escape(app_support()), "Claude*", "local-agent-mode-sessions",
                                    "*", "*", "*", ".claude", "projects", "*", name))
    return paths[0] if len(paths) == 1 else None


def sy43_line(line, reader):
    """The line as SY-43 reads it: a main-thread, non-meta user entry whose text leads with
    closed context blocks gets the text past them (other blocks kept), unless that text is an
    interrupt (switchyard skips it, as ccsession skips the wrapped one); anything else as is."""
    try:
        e = json.loads(line)
    except ValueError:
        return line
    if not (isinstance(e, dict) and e.get("type") == "user") or e.get("isSidechain") or e.get("isMeta"):
        return line
    msg = e.get("message")
    if not isinstance(msg, dict):
        return line
    content = msg.get("content")
    txt = reader._text(content).strip()
    if txt.startswith(INTERRUPTED):
        return line
    rest = unwrap_context(txt)
    if rest == txt or rest.startswith(INTERRUPTED):
        return line
    if isinstance(content, list):
        keep = [b for b in content if not (isinstance(b, dict) and b.get("type") == "text")]
        msg["content"] = keep + [{"type": "text", "text": rest}]
    else:
        msg["content"] = rest
    return json.dumps(e)


def rule_facts(sid, reader, cache):
    """(plain, rules): the pinned reader's facts for the session's transcript as it reads it, and
    as it reads it with switchyard's later rules (N13, N14); None when there's no one transcript or
    it can't be read."""
    if sid in cache:
        return cache[sid]
    out = None
    path = transcript_of(sid)
    if path:
        root = os.path.join(os.path.expanduser("~"), "Projects")
        try:
            class Scan(reader.TranscriptScan):
                """The pinned reader with switchyard's later rules: SY-43's prompts (N13) and
                31c7c09's background shells (N14): a Bash result whose toolUseResult has a
                backgroundTaskId starts a shell from the call's time, which then runs like a
                background agent until a final notification for its id or a TaskStop on it."""

                def feed(self, line):
                    line = sy43_line(line, reader)
                    try:
                        e = json.loads(line)
                    except ValueError:
                        e = None
                    # transcript.rs records a call only from an entry read for the first time
                    # (`first_copy_uuid`): a copy of it further down the file doesn't start the
                    # shell again. Asked before the reader marks the uuid seen.
                    uuid = e.get("uuid") if isinstance(e, dict) else None
                    first = uuid is None or uuid not in self.seen
                    super().feed(line)
                    if not isinstance(e, dict) or e.get("type") != "assistant" or e.get("isSidechain") \
                            or e.get("isMeta") or reader.api_error(e) or not first:
                        return
                    if uuid is not None:
                        self.seen.add(uuid)
                    content = (e.get("message") or {}).get("content") if isinstance(e.get("message"), dict) else None
                    for b in content if isinstance(content, list) else []:
                        if isinstance(b, dict) and b.get("type") == "tool_use" and b.get("name") == "Bash" \
                                and isinstance(b.get("id"), str):
                            ts = e.get("timestamp")
                            self.shells[b["id"]] = reader.iso_ms(ts) if isinstance(ts, str) else None

                def _agent_result(self, e, content):
                    if isinstance(content, list):
                        tur = e.get("toolUseResult") if isinstance(e.get("toolUseResult"), dict) else {}
                        at = reader.iso_ms(e.get("timestamp"))
                        for b in content:
                            if isinstance(b, dict) and b.get("type") == "tool_result" \
                                    and b.get("tool_use_id") in self.shells:
                                launched = self.shells.pop(b["tool_use_id"])
                                shell = tur.get("backgroundTaskId")
                                if isinstance(shell, str) and shell:
                                    self._start(shell, launched or at)
                    super()._agent_result(e, content)

            Scan.shells = None
            def make(path, root):
                scan = Scan(path, root)
                scan.shells = {}
                return scan
            plain = reader.scan_transcript(path, root)
            out = (plain, make(path, root).read(final=True).facts())
        except (OSError, ValueError, TypeError, AttributeError):
            # Content the pinned reader itself would choke on: no rule is applied (N13 and N14
            # decline), so the difference is reported.
            out = None
    cache[sid] = out
    return out


PROMPT_FACTS = {"first_prompt": "first_prompt", "last_prompt": "last_prompt", "turns": "turns",
                "outcome": "outcome"}


def sy43(f, o, y, ctx):
    """N13: the difference in `f` is SY-43's: the pinned reader gives the oracle's value as it
    reads the transcript and switchyard's with SY-43's rule. The transcript's own value stands in
    for build_session's; an empty one (no prompt, no turns) is the record's fallback on the
    oracle side, so only switchyard's side must match there."""
    got = rule_facts(o["id"], ctx["reader"], ctx["facts"])
    if not got:
        return False
    plain, rule = got
    def value(facts):
        v = facts.get(PROMPT_FACTS[f])
        return ctx["reader"].clip(v) if f in ("first_prompt", "last_prompt") and v else v
    want_o, want_y = value(plain), value(rule)
    if not want_y or want_o == want_y:
        return False
    return y.get(f) == want_y and (o.get(f) == want_o or not want_o)


def shells(o, y, ctx):
    """N14: a live row the oracle has idle that switchyard has busy (or idle since later) because
    of a background shell (31c7c09). The pinned reader's own facts must leave it idle (no running
    agent this process launched), and ccsession's `_lay_over` with the facts that track shells
    must give switchyard's status and status_since. The live file's own status_since can't be
    told from the oracle's when a finished agent moved it, so idle compares the later of the two."""
    got = rule_facts(o["id"], ctx["reader"], ctx["facts"])
    started = y.get("started") or o.get("started")
    if not got or o.get("status") != "idle" or not started:
        return False
    plain, rule = got
    def running(facts):
        return [ms for ms in (facts.get("agents") or {}).values() if ms and ms >= started - 1000]
    if running(plain):
        return False
    run = running(rule)
    if run:
        return y.get("status") == "busy" and y.get("status_since") == min(run)
    done = rule.get("agents_done_at")
    if not done or done == plain.get("agents_done_at"):
        return False
    return y.get("status") == "idle" and y.get("status_since") == max(o.get("status_since") or 0, done)


# ---------------------------------------------------------------- compare

def close(a, b, tol):
    return a == b or (tol and isinstance(a, int) and isinstance(b, int) and abs(a - b) <= tol)


class Report:
    def __init__(self, show):
        self.show = show
        self.lines = []
        self.undocumented = 0

    def sid(self, key):
        return key if self.show else key[:8]

    def p(self, s=""):
        self.lines.append(s)


def accepted(f, k, o, y, ctx):
    """The normalisation that accepts this field difference, or None."""
    ov, yv = o.get(f), y.get(f)
    # N5: keys ccsession leaves out of a live row with no index row.
    if f in o["_absent"] and k.split("@")[0] in ctx["live_only"]:
        if f in LIVE_ONLY_DEFAULTS and yv == LIVE_ONLY_DEFAULTS[f]:
            return "N5"
        if f == "project_source" and yv == ("cwd" if y.get("project") else "none"):
            return "N5"
    # N8: needs_action wins over needs_user, in some record of this session: a boolean as is,
    # text as "non-blank after strip()".
    if f == "needs_user":
        for pt in ctx["pts"].get(o["id"], []):
            na = pt.get("needs_action")
            if isinstance(na, str):
                na = bool(na.strip())
            if isinstance(na, bool) and yv == na and ov == pt.get("needs_user"):
                return "N8"
    # N11: ccsession's created 0 is null; its negative completedTurns is 0.
    if f == "created" and ov == 0 and yv is None:
        return "N11"
    if f == "turns" and isinstance(ov, int) and ov < 0 and yv == 0:
        return "N11"
    # N13: SY-43's context-led prompts (an interrupt they follow no longer stands: outcome).
    if f in PROMPT_FACTS and sy43(f, o, y, ctx):
        return "N13"
    # N14: background shells keep an idle session busy (31c7c09).
    if f in ("status", "status_since") and shells(o, y, ctx):
        return "N14"
    return None


def compare_set(name, oracle_a, oracle_b, sy, ctx, rep):
    """One row set (live or sessions): ids per side, rows in flux (N7), per-field differences."""
    a, b, s = keyed(oracle_a), keyed(oracle_b), keyed(sy)
    flux = {k for k in set(a) | set(b) if k not in a or k not in b or strip(a[k]) != strip(b[k])}
    o_keys = set(a) - flux
    s_keys = set(s) - flux
    only_o = sorted(o_keys - s_keys)
    only_s = sorted(s_keys - o_keys)
    both = sorted(o_keys & s_keys)
    rep.p(f"[{name}] oracle {len(a)} (then {len(b)}), switchyard {len(s)}; "
          f"in flux between the oracle reads, excluded: {len(flux)}; compared: {len(both)}")
    documented = {}   # (field, normalisation) -> count
    stale = [k for k in only_o if name == "sessions" and a[k].get("kind") == "cli"
             and stale_row(a[k]["id"], ctx["reader"])]
    if stale:
        documented[("id", "N10")] = len(stale)
        only_o = [k for k in only_o if k not in stale]
    for label, ids, side in (("only in oracle", only_o, a), ("only in switchyard", only_s, s)):
        if ids:
            rep.undocumented += len(ids)
            kinds = {}
            for k in ids:
                r = side[k]
                tag = f"{r.get('kind')}/{'live' if r.get('status') else 'dormant' if r.get('dormant') else 'index'}"
                kinds[tag] = kinds.get(tag, 0) + 1
            rep.p(f"  {label}: {len(ids)} {dict(sorted(kinds.items()))}")
            for k in ids:
                rep.p(f"    {rep.sid(k)}")
    fields = {}       # field -> [keys] undocumented
    for k in both:
        o, y = a[k], s[k]
        for f in ROW_KEYS:
            ov, yv = o.get(f), y.get(f)
            if close(ov, yv, ctx["tol"]) if f in TS_KEYS else ov == yv:
                continue
            why = accepted(f, k, o, y, ctx)
            if why:
                documented[(f, why)] = documented.get((f, why), 0) + 1
            else:
                fields.setdefault(f, []).append(k)
    if documented:
        rep.p("  documented differences: " + ", ".join(f"{f} {n} ({c})" for (f, n), c in sorted(documented.items())))
    for f, ks in sorted(fields.items()):
        rep.undocumented += len(ks)
        rep.p(f"  field {f}: {len(ks)} rows differ")
        for k in ks:
            if rep.show:
                rep.p(f"    {k}: oracle={json.dumps(a[k].get(f))} switchyard={json.dumps(s[k].get(f))}")
            else:
                rep.p(f"    {rep.sid(k)}")


def load(path, what):
    try:
        with open(path) as f:
            j = json.load(f)
    except (OSError, ValueError) as e:
        raise HarnessError(f"{what} isn't readable JSON: {e.__class__.__name__}")
    return j


def cmd_compare(a):
    oa = load(a.oracle_a, "oracle read A")
    ob = load(a.oracle_b, "oracle read B")
    sy = load(a.switchyard, "switchyard's output")
    try:
        machine = oa["live"]["machine"]
        o_live_a = norm_oracle(oa["live"]["sessions"], machine)
        o_live_b = norm_oracle(ob["live"]["sessions"], machine)
        o_sess_a = norm_oracle(oa["sessions"]["sessions"], machine)
        o_sess_b = norm_oracle(ob["sessions"]["sessions"], machine)
    except (KeyError, TypeError):
        raise HarnessError("an oracle read isn't the /v1/live + /v1/sessions shape")
    if not (isinstance(sy, dict) and isinstance(sy.get("live"), list) and isinstance(sy.get("sessions"), list)
            and all(isinstance(r, dict) and isinstance(r.get("id"), str) for r in sy["live"] + sy["sessions"])):
        raise HarnessError("switchyard's output isn't the snapshot shape")
    sys.path.insert(0, a.oracle_src)
    from ccsession import reader  # the pinned oracle's own reader, for N10
    rep = Report(a.show_values)
    # N1: envelopes. at / now / cursor / removed / reset are dropped; rows compared set by set.
    s_live = norm_switchyard(sy["live"], machine)
    s_sess = norm_switchyard(sy["sessions"], machine)
    other = len(sy["live"]) + len(sy["sessions"]) - len(s_live) - len(s_sess)
    if other:
        rep.p(f"switchyard rows of other providers, not compared (N4): {other}")
    indexed = {r["id"] for r in o_sess_a} | {r["id"] for r in o_sess_b}
    ctx = {"live_only": {r["id"] for r in o_live_a + o_live_b} - indexed,
           "pts": post_turn_summaries(), "tol": a.ts_tolerance, "reader": reader, "facts": {}}
    compare_set("live", o_live_a, o_live_b, s_live, ctx, rep)
    compare_set("sessions", o_sess_a, o_sess_b, s_sess, ctx, rep)
    rep.p("result: " + ("clean apart from documented differences" if not rep.undocumented
                        else f"{rep.undocumented} undocumented differences"))
    print("\n".join(rep.lines))
    return 1 if rep.undocumented else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("wait", "check", "fetch"):
        p = sub.add_parser(name)
        p.add_argument("--port", type=int, required=True)
        p.add_argument("--token-file", required=True)
        if name == "wait":
            p.add_argument("--pid", type=int)
            p.add_argument("--expect-transcripts", type=int)
            p.add_argument("--timeout", type=float, default=300)
        elif name == "check":
            p.add_argument("--version", required=True)
        else:
            p.add_argument("--out", required=True)
    c = sub.add_parser("compare")
    c.add_argument("--oracle-a", required=True)
    c.add_argument("--oracle-b", required=True)
    c.add_argument("--switchyard", required=True)
    c.add_argument("--oracle-src", required=True)
    c.add_argument("--show-values", action="store_true")
    c.add_argument("--ts-tolerance", type=int, default=0)
    try:
        a = ap.parse_args()
    except SystemExit as e:
        return 0 if e.code == 0 else 2
    try:
        return {"wait": cmd_wait, "check": cmd_check, "fetch": cmd_fetch, "compare": cmd_compare}[a.cmd](a)
    except HarnessError as e:
        print(f"diff-ccsessiond: {e}", file=sys.stderr)
        return 2
    except Exception as e:  # any other failure is the harness's, never a row difference
        print(f"diff-ccsessiond: helper failed: {e.__class__.__name__}: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
