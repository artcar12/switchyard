#!/usr/bin/env python3
"""Build a scrubbed agy fixture directory from a COPY of the ~/.gemini/antigravity-cli store, read-only.

usage:
  mk_agy_fixture.py --root COPY_DIR --conv ID --out DIR --map /abs/path=TOKEN [--map ...]
                    [--steps "0:14/3 1:15/3 2:132/9"] [--transcript-lines N]
                    [--summary '{"status":"CASCADE_RUN_STATUS_RUNNING", ...}'] [--expected JSON]

Writes DIR/conversation_summaries.sql, DIR/conversations/ID.sql, DIR/brain/ID/.system_generated/logs/transcript.jsonl,
DIR/expected.json. --steps / --summary / --transcript-lines rebuild an earlier state observed live (the final
DB only holds the last state). Protobuf blob columns are written as NULL (they carry paths, prompt text and
server ids), except steps.metadata, which is kept with only its time/enum/id fields (1 created, 3 source, 6/7/8
timestamps, 11 token count, 20 trajectory id/idx/conversation id, 26 status transitions, 32 timestamp); fields 9
(model usage: bot id, server session id, response id) and 12 (execution uuid) are dropped. The status rules decode
field 1 (created) for the stale guard.
--root must be a copy (conversation_summaries.db, conversations/ID.db[-wal,-shm], brain/ID/...); the live store is refused.
DBs are opened with immutable=1 when no -wal file exists, so no -wal/-shm files are created next to them.
"""
import argparse, datetime, json, os, sqlite3, getpass

ap = argparse.ArgumentParser()
ap.add_argument("--root", required=True)
ap.add_argument("--conv", required=True)
ap.add_argument("--out", required=True)
ap.add_argument("--map", action="append", default=[])
ap.add_argument("--steps")
ap.add_argument("--transcript-lines", type=int)
ap.add_argument("--summary", default="{}")
ap.add_argument("--expected", default="{}")
a = ap.parse_args()
if os.path.realpath(a.root).startswith(os.path.realpath(os.path.expanduser("~/.gemini"))):
    raise SystemExit("--root must be a copy, not the live store")

home, user = os.path.expanduser("~"), getpass.getuser()
maps = sorted((m.split("=", 1) for m in a.map), key=lambda kv: -len(kv[0]))
maps += [(home, "{{HOME}}"), (user, "{{USER}}")]


def scrub(v):
    if isinstance(v, str):
        for k, t in maps:
            v = v.replace(k, t)
    return v


KEEP_META = {1, 3, 6, 7, 8, 11, 20, 26, 32}


def q(v):
    if isinstance(v, Meta):
        return "X'" + v.hex() + "'" if v else "NULL"
    if v is None or isinstance(v, bytes):
        return "NULL"
    if isinstance(v, (int, float)):
        return repr(v)
    return "'" + str(scrub(v)).replace("'", "''") + "'"


def open_ro(path):
    mode = "mode=ro" if os.path.exists(path + "-wal") else "immutable=1"
    c = sqlite3.connect(f"file:{path}?{mode}", uri=True)
    c.row_factory = sqlite3.Row
    return c


def pb_fields(b):
    """Minimal protobuf wire reader: yields (field, value) for varint and length-delimited fields."""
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


class Meta(bytes):
    """steps.metadata reduced to KEEP_META top-level fields (raw wire bytes copied, nothing re-encoded)."""


def filter_meta(b):
    if not b:
        return Meta(b"")
    out, i = bytearray(), 0
    def varint(i):
        v = sh = 0
        while True:
            x = b[i]; i += 1; v |= (x & 0x7f) << sh; sh += 7
            if not x & 0x80:
                return v, i
    while i < len(b):
        start = i
        key, i = varint(i); f, wt = key >> 3, key & 7
        if wt == 0:
            _, i = varint(i)
        elif wt == 2:
            n, i = varint(i); i += n
        elif wt == 1:
            i += 8
        elif wt == 5:
            i += 4
        else:
            raise ValueError(f"wire type {wt}")
        if f in KEEP_META:
            out += b[start:i]
    return Meta(bytes(out))


def dump(c, table, rows, f):
    f.write(c.execute("select sql from sqlite_master where type='table' and name=?", (table,)).fetchone()[0] + ";\n")
    for r in rows:
        r = dict(r)
        f.write(f"INSERT INTO {table} ({', '.join(r)}) VALUES ({', '.join(q(v) for v in r.values())});\n")


os.makedirs(f"{a.out}/conversations", exist_ok=True)
tdir = f"{a.out}/brain/{a.conv}/.system_generated/logs"
os.makedirs(tdir, exist_ok=True)

s = open_ro(f"{a.root}/conversation_summaries.db")
row = dict(s.execute("select * from conversation_summaries where conversation_id=?", (a.conv,)).fetchone())
row.update(json.loads(a.summary))
with open(f"{a.out}/conversation_summaries.sql", "w") as f:
    dump(s, "conversation_summaries", [row], f)

c = open_ro(f"{a.root}/conversations/{a.conv}.db")
steps = [dict(r) for r in c.execute("select * from steps order by idx")]
for st in steps:
    st["metadata"] = filter_meta(st["metadata"])
if a.steps:
    want = {int(i): tuple(map(int, ts.split("/"))) for i, ts in (x.split(":") for x in a.steps.split())}
    steps = [dict(r, step_type=want[r["idx"]][0], status=want[r["idx"]][1]) for r in steps if r["idx"] in want]
with open(f"{a.out}/conversations/{a.conv}.sql", "w") as f:
    dump(c, "trajectory_meta", c.execute("select * from trajectory_meta"), f)
    dump(c, "steps", steps, f)

lines = open(f"{a.root}/brain/{a.conv}/.system_generated/logs/transcript.jsonl").read().splitlines()
if a.transcript_lines is not None:
    lines = lines[: a.transcript_lines]
with open(f"{tdir}/transcript.jsonl", "w") as f:
    for l in lines:
        f.write(scrub(l) + "\n")

with open(f"{a.out}/expected.json", "w") as f:
    exp = json.loads(a.expected)
    json.dump(exp, f, indent=2)
    f.write("\n")
print(f"wrote {a.out}: {len(steps)} steps, {len(lines)} transcript lines")
