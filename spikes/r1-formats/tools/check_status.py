#!/usr/bin/env python3
"""Reference implementation of the R1 status rules (opencode.md §4, agy.md §4), run against the fixtures.

usage:
  check_status.py                 run every fixture case under ../fixtures and compare with its expected.json
  check_status.py --describe      also print the key timestamps of each opencode fixture

Inputs per case come from expected.json: `now_ms`, the owning process (start time, or null = not live),
optional opencode log lines, and for agy the presence-lock holder. Nothing here reads a live store.
"""
import glob, json, os, re, sqlite3, sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
FIX = os.path.join(HERE, "..", "fixtures")

# ---------------------------------------------------------------- opencode

REJECTED = "The user rejected permission to use this specific tool call."   # exact: the "... with the following feedback: X" variant (PermissionCorrectedError) lets the loop go on
TOOL_GRACE_MS = 1000       # a tool part younger than this is just starting
OTHER_TOOL_MS = 2000       # non-bash tools: below this, assume executing
LOOP_GAP_MS = 5000         # finish=tool-calls: the next assistant message normally follows within ms
SAME_START_TOLERANCE_MS = 2000   # spec same_start_tolerance_s: a record older than process start minus this is stale
ASK_SKEW_MS = 50           # the `asking` log line follows the part's time.start by 3-6 ms; 50 ms absorbs clock/ordering skew
USER_SHELL_MARKER = "The following tool was executed by the user"
QUESTION_TOOLS = {"question", "plan_exit"}   # both ask through the question service (que_ ids), not permissions


def oc_load(sql_path):
    db = sqlite3.connect(":memory:")
    db.executescript(open(sql_path).read())
    db.row_factory = sqlite3.Row
    return db


def oc_last_message(db, sid):
    r = db.execute("select id, data from message where session_id=? order by time_created desc, id desc limit 1", (sid,)).fetchone()
    return (r["id"], json.loads(r["data"])) if r else (None, None)


def oc_parts(db, mid):
    return [json.loads(r[0]) for r in db.execute("select data from part where message_id=? order by id", (mid,))]


def oc_log_waiting(log, sid, since_ms):
    """True if the log shows a permission `asking` line for this session's run after since_ms with no later loop line."""
    if not log:
        return None
    run = None
    asking = False
    for line in log:
        kv = dict(re.findall(r'(\S+?)=("[^"]*"|\S+)', line))
        ts = int(datetime.fromisoformat(kv["timestamp"].replace("Z", "+00:00")).timestamp() * 1000)
        if kv.get("session.id") == sid:
            run = kv.get("run")
            if ts >= since_ms and kv.get("message") == "loop":
                asking = False
        elif run and kv.get("run") == run and kv.get("message") == "asking" and kv.get("id", "").startswith("per_") and ts >= since_ms - ASK_SKEW_MS:
            asking = True
    return asking


def oc_user_shell(db, m):
    """True if this assistant message carries a user-typed `!cmd` run: its parent user message holds the
    synthetic marker text. Those bash parts never ask and get metadata only on their first output chunk."""
    pid = m.get("parentID")
    if not pid:
        return False
    for (d,) in db.execute("select data from part where message_id=?", (pid,)):
        d = json.loads(d)
        if d.get("type") == "text" and d.get("synthetic") and d.get("text") == USER_SHELL_MARKER:
            return True
    return False


def oc_part_verdict(p, now, sid, log):
    """Verdict for one pending/running tool part: "question" | "permission" | "permission?" (log-inferred) | "busy"."""
    tool, st = p["tool"], p["state"]
    age = now - (st.get("time") or {}).get("start", now)     # pending parts carry no time.start: age 0, busy
    if tool in QUESTION_TOOLS:
        return "question"
    if tool == "bash" or (tool == "task" and st.get("metadata") is not None):
        return "permission" if st.get("metadata") is None and age >= TOOL_GRACE_MS else "busy"
    if tool == "task" and age >= TOOL_GRACE_MS:
        return "permission"
    if age < OTHER_TOOL_MS:
        return "busy"
    return "permission?" if oc_log_waiting(log, sid, st["time"]["start"]) else "busy"


def oc_status(db, sid, proc, now, log=None):
    """Returns dict(status, waiting_for?, outcome?, detail?). proc = None (not live) or {"start_ms": int}."""
    s = db.execute("select * from session where id=?", (sid,)).fetchone()
    if s["time_archived"]:
        return {"status": "archived"}
    mid, m = oc_last_message(db, sid)
    if m is None:
        return {"status": "idle", "outcome": "empty"}
    done = bool(m.get("time", {}).get("completed"))
    parts = oc_parts(db, mid) if m["role"] == "assistant" else []

    # Terminal shapes (completed assistant message): same answer live or not, except tool-calls.
    if m["role"] == "assistant" and done:
        err = m.get("error")
        if err and err.get("name") == "MessageAbortedError":
            return {"status": "idle", "outcome": "interrupted"}
        if err or m.get("finish") == "error":
            d = (err or {}).get("data") or {}
            res = {"status": "error" if proc else "idle", "detail": {"name": (err or {}).get("name"), "statusCode": d.get("statusCode"), "message": d.get("message")}}
            if not proc:
                res["outcome"] = "error"
            return res
        if m.get("finish") == "tool-calls":
            if any(p.get("type") == "tool" and p["state"].get("status") == "error" and p["state"].get("error") == REJECTED for p in parts):
                return {"status": "idle", "outcome": "rejected"}
            if proc and now - m["time"]["completed"] < LOOP_GAP_MS:
                return {"status": "busy"}
            return {"status": "idle", "outcome": "stopped"}
        return {"status": "idle", "outcome": "completed" if m.get("finish") else "ended"}

    # Incomplete turn: last message is a user message, or an assistant message without time.completed.
    if not proc:
        return {"status": "idle", "outcome": "interrupted"}
    if m["time"]["created"] < proc["start_ms"] - SAME_START_TOLERANCE_MS:
        return {"status": "idle", "outcome": "interrupted"}       # stale: written by a previous, dead process
    if s["time_compacting"] or m["role"] == "user":
        return {"status": "busy"}
    for child in db.execute("select id from session where parent_id=?", (sid,)):
        cs = oc_status(db, child[0], proc, now, log)
        if cs["status"] == "waiting":
            return cs
    running = [p for p in parts if p.get("type") == "tool" and p["state"].get("status") in ("pending", "running")]
    if not running:
        return {"status": "busy"}
    if oc_user_shell(db, m):
        return {"status": "busy", "detail": "user-shell"}
    # Tools run in parallel: every pending/running part counts, not just the last one.
    v = [oc_part_verdict(p, now, sid, log) for p in running]
    if "question" in v:
        return {"status": "waiting", "waiting_for": "question"}
    if "permission" in v:
        return {"status": "waiting", "waiting_for": "permission"}
    if "permission?" in v:
        return {"status": "waiting", "waiting_for": "permission", "inferred": True}
    return {"status": "busy"}


def run_opencode(describe):
    ok = bad = 0
    for exp_path in sorted(glob.glob(os.path.join(FIX, "opencode", "*.expected.json"))):
        exp = json.load(open(exp_path))
        db = oc_load(exp_path.replace(".expected.json", ".sql"))
        sid = exp["session"]
        if describe:
            mid, m = oc_last_message(db, sid)
            print("  ", os.path.basename(exp_path), m["role"], m.get("time"), m.get("finish"), (m.get("error") or {}).get("name"),
                  [(p.get("tool"), p["state"].get("status"), (p["state"].get("time") or {}).get("start"), "meta" if p["state"].get("metadata") is not None else "")
                   for p in oc_parts(db, mid) if p.get("type") == "tool"])
        for case in exp["cases"]:
            got = oc_status(db, sid, case["process"], case.get("now_ms", exp["now_ms"]), case.get("log"))
            want = case["expect"]
            good = all(got.get(k) == v for k, v in want.items())
            ok += good; bad += not good
            print(("ok  " if good else "FAIL"), "opencode", os.path.basename(exp_path)[:-14], "|", case["name"], "| got", got, "" if good else f"| want {want}")
    return ok, bad

# ---------------------------------------------------------------- agy

ACTIVE = {1, 2, 8, 11}   # PENDING, RUNNING, GENERATING, QUEUED
WAITING = 9
ASK_QUESTION = 138
ERROR_MESSAGE = 17


def iso_ms(s):
    return int(datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp() * 1000)


def pb_fields(b):
    """Minimal protobuf wire reader: yields (field, value) for varint, fixed and length-delimited fields."""
    def varint(i):
        v = sh = 0
        while True:
            x = b[i]; i += 1; v |= (x & 0x7f) << sh; sh += 7
            if not x & 0x80:
                return v, i
    i = 0
    while i < len(b):
        key, i = varint(i); f, wt = key >> 3, key & 7
        if wt == 0:
            v, i = varint(i)
        elif wt == 2:
            n, i = varint(i); v = b[i:i + n]; i += n
        elif wt == 1:
            v = b[i:i + 8]; i += 8
        elif wt == 5:
            v = b[i:i + 4]; i += 4
        else:
            return
        yield f, v


def step_created_ms(meta):
    """steps.metadata field 1 = creation Timestamp {1: seconds, 2: nanos}. None if absent."""
    for f, v in pb_fields(meta or b""):
        if f == 1 and isinstance(v, bytes):
            d = dict(pb_fields(v))
            return d.get(1, 0) * 1000 + d.get(2, 0) // 1_000_000
    return None


def agy_status(summary, steps, live):
    """summary: dict row; steps: [(idx, type, status, metadata blob)]; live: None or {"start": iso} of the owning process."""
    if not live:
        return {"status": "idle"}
    start = iso_ms(live["start"])

    def stale_step(s, meta):
        c = step_created_ms(meta)
        return s in ACTIVE | {WAITING} and c is not None and c < start - SAME_START_TOLERANCE_MS
    fresh = [(i, t, s) for i, t, s, meta in steps if not stale_step(s, meta)]
    stale = len(fresh) < len(steps)
    w = [x for x in fresh if x[2] == WAITING]
    if w:
        return {"status": "waiting", "waiting_for": "question" if w[-1][1] == ASK_QUESTION else "permission"}
    st = summary["status"] or "CASCADE_RUN_STATUS_IDLE"     # '' only in desktop-app rows (agy.md §2)
    if st == "CASCADE_RUN_STATUS_IDLE" and summary["not_fully_idle"] and not stale:
        return {"status": "busy", "detail": "shell"}         # turn over, background task still running
    if any(s in ACTIVE for _, _, s in fresh) or (st in ("CASCADE_RUN_STATUS_RUNNING", "CASCADE_RUN_STATUS_BUSY", "CASCADE_RUN_STATUS_CANCELING") and not stale):
        return {"status": "busy"}
    if fresh and fresh[-1][1] == ERROR_MESSAGE:
        return {"status": "error"}   # unobserved: rule kept only for completeness
    return {"status": "idle"}


def run_agy():
    ok = bad = 0
    for exp_path in sorted(glob.glob(os.path.join(FIX, "agy", "*", "expected.json"))):
        d = os.path.dirname(exp_path)
        exp = json.load(open(exp_path))
        sdb = sqlite3.connect(":memory:"); sdb.executescript(open(os.path.join(d, "conversation_summaries.sql")).read())
        sdb.row_factory = sqlite3.Row
        summary = dict(sdb.execute("select * from conversation_summaries").fetchone())
        conv = summary["conversation_id"]
        cdb = sqlite3.connect(":memory:"); cdb.executescript(open(os.path.join(d, "conversations", conv + ".sql")).read())
        steps = cdb.execute("select idx, step_type, status, metadata from steps order by idx").fetchall()
        for case in exp["cases"]:
            got = agy_status(summary, steps, case["lock_holder"])
            want = case["expect"]
            good = all(got.get(k) == v for k, v in want.items())
            ok += good; bad += not good
            print(("ok  " if good else "FAIL"), "agy", os.path.basename(d), "|", case["name"], "| got", got, "" if good else f"| want {want}")
    return ok, bad


if __name__ == "__main__":
    a = run_opencode("--describe" in sys.argv)
    b = run_agy()
    print(f"{a[0] + b[0]} ok, {a[1] + b[1]} failed")
    sys.exit(1 if a[1] + b[1] else 0)
