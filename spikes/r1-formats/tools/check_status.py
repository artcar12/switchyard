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

REJECTED = "The user rejected permission"
TOOL_GRACE_MS = 1000       # a tool part younger than this is just starting
OTHER_TOOL_MS = 2000       # non-bash tools: below this, assume executing
LOOP_GAP_MS = 5000         # finish=tool-calls: the next assistant message normally follows within ms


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
        elif run and kv.get("run") == run and kv.get("message") == "asking" and kv.get("id", "").startswith("per_") and ts >= since_ms - 50:
            asking = True
    return asking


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
            if any(p.get("type") == "tool" and p["state"].get("status") == "error" and str(p["state"].get("error", "")).startswith(REJECTED) for p in parts):
                return {"status": "idle", "outcome": "rejected"}
            if proc and now - m["time"]["completed"] < LOOP_GAP_MS:
                return {"status": "busy"}
            return {"status": "idle", "outcome": "stopped"}
        return {"status": "idle", "outcome": "completed" if m.get("finish") else "ended"}

    # Incomplete turn: last message is a user message, or an assistant message without time.completed.
    if not proc:
        return {"status": "idle", "outcome": "interrupted"}
    if proc["start_ms"] > m["time"]["created"]:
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
    p = running[-1]
    tool, st = p["tool"], p["state"]
    age = now - (st.get("time") or {}).get("start", now)
    if tool == "question":
        return {"status": "waiting", "waiting_for": "question"}
    if tool == "bash" or (tool == "task" and st.get("metadata") is not None):
        if st.get("metadata") is None and age >= TOOL_GRACE_MS:
            return {"status": "waiting", "waiting_for": "permission"}
        return {"status": "busy"}
    if tool == "task" and age >= TOOL_GRACE_MS:
        return {"status": "waiting", "waiting_for": "permission"}
    if age < OTHER_TOOL_MS:
        return {"status": "busy"}
    w = oc_log_waiting(log, sid, st["time"]["start"])
    if w:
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


def agy_status(summary, steps, created, live):
    """summary: dict row; steps: [(idx, type, status)]; created: {idx: iso}; live: None or {"start": iso} of the owning process."""
    if not live:
        return {"status": "idle"}
    start = iso_ms(live["start"])
    fresh = [(i, t, s) for i, t, s in steps if not (s in ACTIVE | {WAITING} and created.get(str(i)) and iso_ms(created[str(i)]) < start)]
    stale = len(fresh) < len(steps)
    w = [x for x in fresh if x[2] == WAITING]
    if w:
        return {"status": "waiting", "waiting_for": "question" if w[-1][1] == ASK_QUESTION else "permission"}
    st = summary["status"] or "CASCADE_RUN_STATUS_IDLE"     # '' in 2 old rows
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
        steps = cdb.execute("select idx, step_type, status from steps order by idx").fetchall()
        for case in exp["cases"]:
            got = agy_status(summary, steps, exp.get("step_created", {}), case["lock_holder"])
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
