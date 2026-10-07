#!/usr/bin/env python3
"""Build a scrubbed opencode fixture (SQL + expected.json) from a COPY of the opencode DB.

usage:
  mk_opencode_fixture.py --db COPY/opencode.db --session ID [--session ID ...] [--upto-rowid N]
                         --map /abs/path=TOKEN [--map ...] --out FILE.sql [--header TEXT]
                         [--set-last-assistant JSON] [--expected JSON]

--db            a copy of ~/.local/share/opencode/opencode.db (+ -wal, -shm). Never point it at the live store.
--upto-rowid N  rebuild message/part/session rows as they were after event rowid N, by replaying
                the `event` table (session.*, message.updated.1, message.part.updated.1); only events
                with rowid <= N are emitted. Without it, the current rows and all events are copied.
--map           literal replacements applied to every string (longest first); the username and
                home dir are always replaced by {{USER}} / {{HOME}} afterwards.
--set-last-assistant JSON
                merge JSON into the last assistant message's data (keys with null are removed) and drop
                its parts. Used only to synthesize a shape seen in real data that no throwaway session
                produced (e.g. APIError); no event row is written for the change.
--expected JSON written to FILE.expected.json next to the .sql.
Tables emitted, with the real DDL from the DB: project, session, message, part, event_sequence, event.
"""
import argparse, json, os, sqlite3, getpass

ap = argparse.ArgumentParser()
ap.add_argument("--db", required=True)
ap.add_argument("--session", action="append", required=True)
ap.add_argument("--upto-rowid", type=int)
ap.add_argument("--map", action="append", default=[])
ap.add_argument("--out", required=True)
ap.add_argument("--header", default="")
ap.add_argument("--set-last-assistant")
ap.add_argument("--expected")
a = ap.parse_args()

if os.path.realpath(a.db).startswith(os.path.realpath(os.path.expanduser("~/.local/share/opencode"))):
    raise SystemExit("--db must be a copy, not the live store")
db = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
db.row_factory = sqlite3.Row
home, user = os.path.expanduser("~"), getpass.getuser()
maps = [m.split("=", 1) for m in a.map]
# session.path / message path.root store the directory without its leading slash
maps += [(k.lstrip("/"), t.replace("}}", "_REL}}")) for k, t in maps if k.startswith("/")]
maps = sorted(maps, key=lambda kv: -len(kv[0]))
maps += [(home, "{{HOME}}"), (home.lstrip("/"), "{{HOME_REL}}"), (user, "{{USER}}")]


def scrub(v):
    if isinstance(v, str):
        for k, t in maps:
            v = v.replace(k, t)
    return v


def q(v):
    if v is None:
        return "NULL"
    if isinstance(v, (int, float)):
        return repr(v)
    return "'" + str(scrub(v)).replace("'", "''") + "'"


TABLES = ("project", "session", "message", "part", "event_sequence", "event")
ddl = {r["name"]: r["sql"] for r in db.execute("select name, sql from sqlite_master where type='table'")}
idx = {r["tbl_name"]: [] for r in db.execute("select tbl_name from sqlite_master where type='index'")}
for r in db.execute("select tbl_name, sql from sqlite_master where type='index' and sql is not null"):
    idx[r["tbl_name"]].append(r["sql"])
cols = {t: [r[1] for r in db.execute(f"pragma table_info({t})")] for t in TABLES}
ids = a.session
ph = ",".join("?" * len(ids))

sessions = {r["id"]: dict(r) for r in db.execute(f"select * from session where id in ({ph})", ids)}
projects = {r["id"]: dict(r) for r in db.execute(
    f"select * from project where id in (select project_id from session where id in ({ph}))", ids)}
cut = a.upto_rowid if a.upto_rowid is not None else 1 << 62
events = [dict(r) for r in db.execute(
    f"select id, aggregate_id, seq, type, data from event where aggregate_id in ({ph}) and rowid <= ? order by rowid", ids + [cut])]
seqs = {}
for e in events:
    seqs[e["aggregate_id"]] = max(seqs.get(e["aggregate_id"], -1), e["seq"])
event_sequence = [{"aggregate_id": k, "seq": v, "owner_id": None} for k, v in seqs.items()]

if a.upto_rowid is None:
    messages = [dict(r) for r in db.execute(f"select * from message where session_id in ({ph}) order by time_created, id", ids)]
    parts = [dict(r) for r in db.execute(f"select * from part where session_id in ({ph}) order by message_id, id", ids)]
else:
    msgs, prts = {}, {}
    for e in events:
        d = json.loads(e["data"])
        if e["type"] in ("session.created.1", "session.updated.1"):
            i = d["info"]; s = sessions[i["id"]]
            s["title"] = i.get("title", s["title"])
            s["time_created"] = i["time"]["created"]; s["time_updated"] = i["time"]["updated"]
            tk = i.get("tokens") or {}
            s["cost"] = i.get("cost", 0)
            s["tokens_input"] = tk.get("input", 0); s["tokens_output"] = tk.get("output", 0)
            s["tokens_reasoning"] = tk.get("reasoning", 0)
            s["tokens_cache_read"] = (tk.get("cache") or {}).get("read", 0)
            s["tokens_cache_write"] = (tk.get("cache") or {}).get("write", 0)
        elif e["type"] == "message.updated.1":
            i = dict(d["info"]); mid = i.pop("id"); sid = i.pop("sessionID")
            msgs[mid] = {"id": mid, "session_id": sid, "time_created": i["time"]["created"],
                         "time_updated": max(i["time"].get("completed") or 0, i["time"]["created"]),
                         "data": json.dumps(i, separators=(",", ":"))}
        elif e["type"] == "message.part.updated.1":
            p = dict(d["part"]); pid = p.pop("id"); sid = p.pop("sessionID"); mid = p.pop("messageID")
            created = prts[pid]["time_created"] if pid in prts else d["time"]
            prts[pid] = {"id": pid, "message_id": mid, "session_id": sid, "time_created": created,
                         "time_updated": d["time"], "data": json.dumps(p, separators=(",", ":"))}
    messages = sorted(msgs.values(), key=lambda m: (m["time_created"], m["id"]))
    parts = sorted(prts.values(), key=lambda p: (p["message_id"], p["id"]))

if a.set_last_assistant:
    last = [m for m in messages if json.loads(m["data"]).get("role") == "assistant"][-1]
    d = json.loads(last["data"])
    for k, v in json.loads(a.set_last_assistant).items():
        if v is None:
            d.pop(k, None)
        else:
            d[k] = v
    last["data"] = json.dumps(d, separators=(",", ":"))
    last["time_updated"] = max(d["time"].get("completed") or 0, d["time"]["created"])
    parts = [p for p in parts if p["message_id"] != last["id"]]

with open(a.out, "w") as f:
    for line in a.header.strip().splitlines():
        f.write(f"-- {line}\n")
    f.write("-- Tables, DDL and indexes copied verbatim from opencode.db; rows scrubbed ({{CWD}}, {{HOME}}, {{USER}}).\n")
    for t in TABLES:
        f.write(ddl[t].strip() + ";\n")
        for s in idx.get(t, []):
            f.write(s.strip() + ";\n")
    for t, rows in (("project", projects.values()), ("session", sessions.values()), ("message", messages),
                    ("part", parts), ("event_sequence", event_sequence), ("event", events)):
        for r in rows:
            c = [k for k in cols[t] if k in r]
            f.write(f"INSERT INTO {t} ({', '.join(c)}) VALUES ({', '.join(q(r[k]) for k in c)});\n")
if a.expected:
    with open(a.out[:-4] + ".expected.json", "w") as f:
        json.dump(json.loads(scrub(a.expected)), f, indent=2)
        f.write("\n")
print(f"wrote {a.out}: {len(sessions)} sessions, {len(messages)} messages, {len(parts)} parts, {len(events)} events")
