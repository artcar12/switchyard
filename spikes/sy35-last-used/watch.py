#!/usr/bin/env python3
"""SY-35 watcher: log which Claude timestamps move when a session is opened or messaged.

Polls once a second and prints one line per changed field, per session:
  - desktop record (<data dir>/claude-code-sessions/*/*/local_*.json): lastActivityAt,
    lastFocusedAt, latestUserFrameAt, completedTurns, lastAssistantUuid (changed or not)
  - live file (~/.claude/sessions/<pid>.json, matched by hostSessionId): pid, status,
    statusUpdatedAt, startedAt, updatedAt
  - transcript (~/.claude/projects/*/<cliSessionId>.jsonl): last entry's timestamp and type,
    and the timestamp of the last real user message and of the last assistant message

Prints ids, field names, types and times only, never titles or message text.
Usage: python3 -I watch.py [--log FILE]   (Ctrl-C to stop)
"""
import glob
import json
import os
import sys
import time
from datetime import datetime

HOME = os.path.expanduser("~")
DATA_DIRS = glob.glob(os.path.join(HOME, "Library/Application Support/Claude*")) + glob.glob(
    os.path.join(HOME, ".config/Claude*")
)
LIVE_DIR = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR", os.path.join(HOME, ".claude")), "sessions")
PROJECTS = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR", os.path.join(HOME, ".claude")), "projects")
RECORD_FIELDS = ["lastActivityAt", "lastFocusedAt", "latestUserFrameAt", "completedTurns"]
LIVE_FIELDS = ["pid", "status", "statusUpdatedAt", "startedAt", "updatedAt"]
TAIL_BYTES = 512 * 1024

log = None


def out(line):
    stamp = datetime.now().strftime("%H:%M:%S")
    text = f"{stamp} {line}"
    print(text, flush=True)
    if log:
        log.write(text + "\n")
        log.flush()


def fmt(v):
    """Epoch ms/s or ISO string -> 'raw (local HH:MM:SS)'."""
    try:
        if isinstance(v, (int, float)) and v > 1e9:
            t = datetime.fromtimestamp(v / 1000 if v > 1e12 else v)
            return f"{v} ({t.strftime('%m-%d %H:%M:%S')})"
        if isinstance(v, str) and len(v) >= 19 and v[4] == "-":
            t = datetime.fromisoformat(v.replace("Z", "+00:00")).astimezone()
            return f"{v} ({t.strftime('%m-%d %H:%M:%S')})"
    except (ValueError, OSError):
        pass
    return repr(v)


def load(path):
    try:
        with open(path, "rb") as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def records():
    for d in DATA_DIRS:
        for p in glob.glob(os.path.join(d, "claude-code-sessions", "*", "*", "local_*.json")):
            yield p


def is_real_user(e):
    if e.get("type") != "user" or e.get("isMeta") or e.get("isSidechain"):
        return False
    c = (e.get("message") or {}).get("content")
    if isinstance(c, str):
        return not c.startswith("<")  # command/notification wrappers
    if isinstance(c, list):
        return any(isinstance(b, dict) and b.get("type") == "text" for b in c) and not any(
            isinstance(b, dict) and b.get("type") == "tool_result" for b in c
        )
    return False


def transcript_state(path):
    try:
        size = os.path.getsize(path)
        with open(path, "rb") as f:
            f.seek(max(0, size - TAIL_BYTES))
            lines = f.read().splitlines()
    except OSError:
        return None
    last = last_user = last_asst = None
    for raw in lines:
        try:
            e = json.loads(raw)
        except ValueError:
            continue
        if not isinstance(e, dict):
            continue
        ts = e.get("timestamp")
        if ts:
            last = (ts, e.get("type"))
        if ts and is_real_user(e):
            last_user = ts
        if ts and e.get("type") == "assistant" and not e.get("isSidechain"):
            last_asst = ts
    return {
        "lastEntry": f"{fmt(last[0])} type={last[1]}" if last else None,
        "lastUserMessage": fmt(last_user) if last_user else None,
        "lastAssistant": fmt(last_asst) if last_asst else None,
    }


def find_transcript(cli_id, cache):
    if not cli_id:
        return None
    if cli_id not in cache:
        hits = glob.glob(os.path.join(PROJECTS, "*", f"{cli_id}.jsonl"))
        cache[cli_id] = hits[0] if hits else None
    return cache[cli_id]


def snapshot(mtimes, rcache, tcache):
    """Return {sid: {field: value}} for sessions whose files changed since the last call."""
    changed = {}
    live_by_host = {}
    for p in glob.glob(os.path.join(LIVE_DIR, "*.json")):
        d = load(p)
        if isinstance(d, dict) and d.get("hostSessionId"):
            live_by_host[d["hostSessionId"]] = d
    for p in records():
        try:
            m = os.path.getmtime(p)
        except OSError:
            continue
        sid = os.path.basename(p)[:-5]
        live = live_by_host.get(sid)
        if p not in rcache or rcache[p][0] != m:
            d = load(p)
            if not isinstance(d, dict):
                continue
            rcache[p] = (m, d)
        d = rcache[p][1]
        tpath = find_transcript(d.get("cliSessionId"), tcache)
        tm = os.path.getmtime(tpath) if tpath and os.path.exists(tpath) else None
        key = (m, tm, json.dumps({k: live.get(k) for k in LIVE_FIELDS}) if live else None)
        if mtimes.get(p) == key:
            continue
        mtimes[p] = key
        state = {f"record.{k}": fmt(d.get(k)) if k != "completedTurns" else d.get(k) for k in RECORD_FIELDS}
        state["record.lastAssistantUuid"] = hash(d.get("lastAssistantUuid")) & 0xFFFF
        for k in LIVE_FIELDS:
            v = live.get(k) if live else None
            state[f"live.{k}"] = fmt(v) if k.endswith("At") else v
        ts = transcript_state(tpath) if tpath else None
        for k, v in (ts or {}).items():
            state[f"transcript.{k}"] = v
        changed[sid] = state
    return changed


def main():
    global log
    if "--log" in sys.argv:
        log = open(sys.argv[sys.argv.index("--log") + 1], "a")
    mtimes, rcache, tcache = {}, {}, {}
    states = snapshot(mtimes, rcache, tcache)
    out(f"watching {len(states)} desktop sessions in {len(DATA_DIRS)} data dirs; Ctrl-C to stop")
    try:
        while True:
            time.sleep(1)
            for sid, st in snapshot(mtimes, rcache, tcache).items():
                old = states.get(sid, {})
                for k, v in st.items():
                    if old.get(k) != v:
                        out(f"{sid[-8:]} {k}: {old.get(k)!s} -> {v!s}")
                states[sid] = st
    except KeyboardInterrupt:
        out("stopped")


if __name__ == "__main__":
    main()
