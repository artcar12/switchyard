#!/usr/bin/env python3
"""Generates the Claude reader fixtures that ccsession v0.5.1 has no case for (spec §4 item 1).

Each case below is a crafted input only: the files under a placeholder home, the config, and for
transcript-scan-stale a list of steps. The expected output is never written by hand: this script
runs ccsession v0.5.1 over the input and records what it returns.

  uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py
  uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py --check

The default writes crates/core/tests/fixtures/claude/reader/<name>.json for the generated cases.
--check writes nothing: it regenerates in memory and compares with the files on disk. Both modes
then run every reader fixture (copied and generated) back through ccsession the way ccsession's
own tests/test_schema.py does, validate the rows against ccsession's closed Session v1 schema when
jsonschema is installed (plain python3 works too and skips that part), and confirm that each
hand-written case under divergences/ still differs from ccsession.

ccsession is read, never modified: `git archive <tag>` of --ccsession (default ~/Projects/ccsession)
is unpacked into a temp dir and imported from there, with HOME pointed at a temp dir and
CLAUDE_CONFIG_DIR / XDG_CONFIG_HOME unset, so nothing under the real ~/.claude is read. The tag and
its commit come from fixtures/claude/oracle.json; the script stops if the tag resolves to another
commit. ccsession's process table is replaced by an empty one, so owner.pid is always null. Each
case runs in its own temp home (ccsession's run_case: claude_dir and projects_root under it,
Application Support patched to it).

Recorded output: the full public row for every live session and index session. The temp home
becomes {{HOME}} and this process's pid becomes "{{PID}}". Live files use {{PID}} with no
procStart, except proc-start-other.

Needs Python 3.12 or later (tarfile's extraction filter). It re-runs itself in UTF-8 mode, because
ccsession's fill() reads the fixture text with the locale's encoding.
"""
import sys

if sys.version_info < (3, 12):
    sys.exit(f"gen_claude_fixtures.py needs Python 3.12 or later (tarfile extraction filter); "
             f"this is {sys.version.split()[0]}. Try: uv run --no-project --python 3.12 ...")

import argparse  # noqa: E402
import calendar  # noqa: E402
import io  # noqa: E402
import json  # noqa: E402
import os  # noqa: E402
import subprocess  # noqa: E402
import tarfile  # noqa: E402
import tempfile  # noqa: E402
import time  # noqa: E402
import unicodedata  # noqa: E402
from unittest import mock  # noqa: E402

if not sys.flags.utf8_mode:
    os.execv(sys.executable, [sys.executable, "-X", "utf8", os.path.abspath(__file__), *sys.argv[1:]])

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
FIXTURES = os.path.join(REPO, "crates", "core", "tests", "fixtures", "claude")
READER = os.path.join(FIXTURES, "reader")
DIVERGENCES = os.path.join(FIXTURES, "divergences")
ORACLE = os.path.join(FIXTURES, "oracle.json")

H = "{{HOME}}"
P = H + "/Projects"
APP = "Library/Application Support/Claude"
ACCT = "0a1b2c3d-0000-4000-8000-000000000001"
ORG = "9e8d7c6b-0000-4000-8000-0000000000f1"
CODE = f"{APP}/claude-code-sessions/{ACCT}/{ORG}"
COWORK = f"{APP}/local-agent-mode-sessions/{ACCT}/{ORG}"
APP_DIRS = {"app_dirs": [f"{H}/{APP}"]}

# Whitespace Python's str.split() collapses that isn't ASCII: NBSP, ideographic space, the four
# information separators U+001C..U+001F, line separator. U+200B (zero-width space) is not whitespace.
UWS = " 　\u001c\u001d\u001e\u001f "

R = T = None  # ccsession.reader and ccsession's tests/test_schema, set by load_ccsession()


# ---------------------------------------------------------------- input builders

def ts(minute, second=0):
    return f"2026-10-01T12:{minute:02d}:{second:02d}.000Z"


def user(text, minute=0, cwd=None, **kw):
    e = {"type": "user", "timestamp": ts(minute), "message": {"role": "user", "content": text}}
    if cwd:
        e["cwd"] = cwd
    e.update(kw)
    return e


def asst(content, minute=1, cwd=None, **kw):
    if isinstance(content, str):
        content = [{"type": "text", "text": content}]
    e = {"type": "assistant", "timestamp": ts(minute), "message": {"role": "assistant", "content": content}}
    if cwd:
        e["cwd"] = cwd
    e.update(kw)
    return e


def read_tool(path, i=0):
    return {"type": "tool_use", "id": f"toolu_{i:02d}", "name": "Read", "input": {"file_path": path}}


def chat(cwd, prompt="do the thing", reply="Done.", branch="main"):
    """A minimal two-entry transcript: one prompt, one reply."""
    first = user(prompt, 0, cwd)
    if branch:
        first["gitBranch"] = branch
    return [first, asst(reply, 1, cwd)]


def record(local, cli, cwd=None, **kw):
    r = {"sessionId": local, "cliSessionId": cli}
    if cwd:
        r["cwd"] = cwd
    r.update(kw)
    return r


def live(sid, cwd, **kw):
    lv = {"pid": "{{PID}}", "sessionId": sid, "cwd": cwd, "status": "idle", "entrypoint": "cli",
          "startedAt": 1790856000000, "statusUpdatedAt": 1790856030000}
    lv.update(kw)
    return lv


def tx(sid, folder="-p"):
    return f".claude/projects/{folder}/{sid}.jsonl"


# ---------------------------------------------------------------- the cases

def case_worktree_folding():
    wt_cli = f"{P}/garden/.claude/worktrees/brave-x/src"
    wt_desk = f"{P}/toys/.claude/worktrees/calm-fern"
    return {
        "rule": "A working dir under <projects_root>/<repo>/.claude/worktrees/<name>/... belongs to <repo> "
                "(project_source cwd), whether it comes from the transcript, the desktop record or the live "
                "file. The record's cwd wins over the transcript's. The Projects root itself and paths "
                "outside it have no project.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden", "Projects/toys"],
        "files": {
            tx("s-wt-cli"): chat(wt_cli, "fix the path helper", branch="claude/brave-x"),
            f"{CODE}/local_w1.json": record("local_w1", "s-wt-desk", wt_desk, title="Worktree desktop session",
                                            createdAt=1790856000000, lastActivityAt=1790856060000),
            tx("s-wt-desk"): chat(wt_desk, "sort the shelf", branch="claude/calm-fern"),
            f"{CODE}/local_w2.json": record("local_w2", "s-wt-mismatch", f"{P}/toys/.claude/worktrees/odd-a",
                                            title="Record and transcript disagree"),
            tx("s-wt-mismatch"): chat(f"{P}/garden/.claude/worktrees/odd-b", "which cwd wins"),
            tx("s-wt-bare"): chat(f"{P}/garden/.claude/worktrees/", "worktree dir with nothing after it"),
            tx("s-root"): chat(P, "at the Projects root"),
            tx("s-outside"): chat(f"{H}/elsewhere/garden/.claude/worktrees/x", "outside the Projects root"),
            ".claude/sessions/1.json": live("s-wt-live", f"{P}/toys/.claude/worktrees/zen-x", status="busy"),
        },
    }


def case_mentions_attribution():
    def mentions(cwd, paths, extra=(), **kw):
        return [user("look around", 0, cwd),
                asst([{"type": "text", "text": "Reading."}] + [read_tool(p, i) for i, p in enumerate(paths)], 1, cwd,
                     **kw),
                *extra]
    toys = [f"{P}/toys/f{i}.ts" for i in range(5)]
    garden = [f"{P}/garden/g{i}.ts" for i in range(4)]
    ghost = [f"{P}/ghost/h{i}.ts" for i in range(5)]
    up = [f"{P}/../outside/u{i}.ts" for i in range(3)]
    side = asst([read_tool(p, 10 + i) for i, p in enumerate(toys[:3])], 2, P, isSidechain=True)
    # The paths come after more than PROMPT_CLIP (280) code points, so last_reply is clipped at the
    # same place whatever the length of the home the case runs in.
    notes = "I read every file in the repo, checked each one against the notes, and found nothing to change. "
    text_only = asst(notes * 3 + f"I looked at {P}/toys/a.ts, {P}/toys/b.ts and {P}/toys/c.ts.", 3, P)
    bash = {"type": "tool_use", "id": "toolu_20", "name": "Bash",
            "input": {"command": f"wc -l {P}/toys/a.ts {P}/toys/b.ts {P}/toys/c.ts"}}
    return {
        "rule": "A session whose working dir gives no project (the Projects root, or outside it) is attributed "
                "to the repo its main-thread tool_use inputs mention most (<projects_root>/<name>, name "
                "[A-Za-z0-9._-]+, counted per occurrence in the JSON of each input), if <projects_root>/<name> "
                "is a dir and has at least min_path_mentions (3) mentions: project_source mentions. A tie goes "
                "to the repo mentioned first. A direct cwd wins. Mentions in sidechain entries, isMeta "
                "entries, API-error entries and reply text don't count. Quirk: <projects_root>/.. matches "
                "the name pattern and is a dir, so it can be the project.",
        "dirs": ["Projects/garden", "Projects/toys"],
        "files": {
            tx("s-mention-3"): mentions(P, toys[:3]),
            tx("s-mention-2"): mentions(P, toys[:2]),
            tx("s-mention-most"): mentions(H, garden + toys[:3]),
            tx("s-mention-no-dir"): mentions(P, ghost + toys[:3]),
            tx("s-mention-cwd-wins"): mentions(f"{P}/garden", toys),
            tx("s-mention-sidechain"): mentions(P, toys[:2], (side, text_only)),
            tx("s-mention-one-input"): [user("count lines", 0, P), asst([bash], 1, P)],
            tx("s-mention-tie-garden-first"): mentions(P, garden[:3] + toys[:3]),
            tx("s-mention-tie-toys-first"): mentions(P, toys[:3] + garden[:3]),
            tx("s-mention-dotdot"): mentions(P, up),
            tx("s-mention-api-error"): mentions(P, toys[:3], (asst("Recovered.", 4, P),), isApiErrorMessage=True,
                                                error="rate_limit", apiErrorStatus=429),
            tx("s-mention-meta"): mentions(P, toys[:3], isMeta=True),
        },
    }


def case_record_without_transcript():
    return {
        "rule": "A desktop record whose transcript is missing still gets an index row from the record alone: "
                "id is cliSessionId; title, cwd and project, branch (writtenBranches[-1]), created and last, "
                "turns (completedTurns), first_prompt (initialMessage), summary, needs_user, prs and archived "
                "come from the record; outcome ok; dormant. Cowork records too. A record without "
                "cliSessionId is skipped. A transcript with no turns gets a row only when it has a record.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden", "Projects/toys"],
        "files": {
            f"{CODE}/local_g1.json": record(
                "local_g1", "s-gone", f"{P}/garden", title="Old garden session", createdAt=1790856000000,
                lastActivityAt="1790856100000", completedTurns=4, isArchived=False,
                initialMessage="plan the  spring\nbeds", writtenBranches=["first", "feature/beds"],
                postTurnSummary={"status_detail": "beds planned", "needs_user": True},
                prs=[{"prNumber": 7, "url": "https://github.com/example/garden/pull/7", "repo": "example/garden",
                      "state": "MERGED", "branch": "feature/beds", "baseRef": "main"}]),
            f"{COWORK}/local_c1.json": record(
                "local_c1", "s-cowork-gone", title="Cowork without transcript",
                userSelectedFolders=[f"{P}/toys"], createdAt=1790856000000, lastActivityAt=1790856200000,
                isArchived=True),
            f"{CODE}/local_n1.json": record("local_n1", None, f"{P}/garden", title="No cli session id"),
            f"{CODE}/local_t1.json": record("local_t1", "s-no-turns", f"{P}/toys", title="Record, empty transcript",
                                            createdAt=1790856000000, lastActivityAt=1790856050000),
            tx("s-no-turns"): [{"type": "ai-title", "aiTitle": "Never asked"},
                               user("<command-name>/clear</command-name>", 0, f"{P}/toys")],
            tx("s-empty"): [{"type": "ai-title", "aiTitle": "Nothing here"},
                            user("<command-name>/clear</command-name>", 0, f"{P}/garden")],
        },
    }


def case_title_precedence():
    c = f"{P}/garden"
    long200 = "Rename the watering   schedule\nhelpers " + "and tidy " * 18
    t120 = "x" * 120
    t121 = "y" * 121
    long150 = "Live name " + "z" * 140

    def titled(*entries):
        return [*entries, *chat(c)]
    return {
        "rule": "Title precedence: the desktop record's title, else the transcript's. In a transcript a "
                "custom-title always replaces the title so far (an empty one doesn't), while ai-title and "
                "summary only fill an empty title. Index titles are whitespace-collapsed (Python str.split(): "
                "Unicode whitespace including NBSP, U+3000, U+001C..U+001F and U+2028; not U+200B) and "
                "clipped to 120 code points (119 + an ellipsis); a whitespace-only title becomes \"\". A live "
                "process's title (the record's title, else the live file's name) replaces the row's title and "
                "is not clipped; a live file without a name keeps the row's title.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden"],
        "files": {
            f"{CODE}/local_r1.json": record("local_r1", "s-record-wins", c, title="Record title"),
            tx("s-record-wins"): titled({"type": "custom-title", "customTitle": "Custom title"}),
            f"{CODE}/local_r2.json": record("local_r2", "s-record-empty", c, title=""),
            tx("s-record-empty"): titled({"type": "ai-title", "aiTitle": "AI title under an empty record title"}),
            tx("s-custom-over-ai"): titled({"type": "ai-title", "aiTitle": "AI title"},
                                           {"type": "custom-title", "customTitle": "Custom title"}),
            tx("s-ai-after-custom"): titled({"type": "custom-title", "customTitle": "Custom title"},
                                            {"type": "ai-title", "aiTitle": "AI title"}),
            tx("s-last-custom"): titled({"type": "custom-title", "customTitle": "First custom"},
                                        {"type": "custom-title", "customTitle": "Second custom"}),
            tx("s-empty-custom"): titled({"type": "ai-title", "aiTitle": "AI title"},
                                         {"type": "custom-title", "customTitle": ""}),
            tx("s-summary-first"): titled({"type": "summary", "summary": "Summary title"},
                                          {"type": "ai-title", "aiTitle": "AI title"}),
            tx("s-no-title"): chat(c),
            tx("s-clip-long"): titled({"type": "ai-title", "aiTitle": long200}),
            tx("s-exact-120"): titled({"type": "ai-title", "aiTitle": t120}),
            tx("s-clip-121"): titled({"type": "ai-title", "aiTitle": t121}),
            tx("s-whitespace"): titled({"type": "custom-title", "customTitle": "  spaced\n\t title  "}),
            tx("s-title-blank"): titled({"type": "custom-title", "customTitle": " \t\n "}),
            tx("s-title-unicode-ws"): titled({"type": "custom-title",
                                              "customTitle": "a" + "".join(ch + "b" for ch in UWS) + "​c"}),
            tx("s-title-unicode-ws-clip"): titled({"type": "ai-title", "aiTitle": "x" * 110 + UWS + "y" * 20}),
            f"{CODE}/local_r3.json": record("local_r3", "s-record-long", c, title="Record " + "w" * 140),
            tx("s-record-long"): chat(c),
            tx("s-live-long"): titled({"type": "ai-title", "aiTitle": "Short AI title"}),
            ".claude/sessions/1.json": live("s-live-long", c, name=long150),
            f"{CODE}/local_r4.json": record("local_r4", "s-live-record-long", c, title="Live record " + "v" * 140),
            tx("s-live-record-long"): chat(c),
            ".claude/sessions/2.json": live("s-live-record-long", c, name="Ignored live name",
                                            entrypoint="claude-desktop", hostSessionId="local_r4"),
            tx("s-live-noname"): titled({"type": "ai-title", "aiTitle": "Kept AI title"}),
            ".claude/sessions/3.json": live("s-live-noname", c),
        },
    }


def case_branches_fallback():
    c = f"{P}/garden"

    def branches(*names, prompt="work"):
        out = []
        for i, b in enumerate(names):
            e = user(f"{prompt} {i}", i, c)
            if b is not None:
                e["gitBranch"] = b
            out.append(e)
        return out + [asst("Done.", 9, c)]
    return {
        "rule": "branch is the transcript's last gitBranch other than HEAD; when the transcript has none, the "
                "desktop record's writtenBranches[-1]; else null.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden"],
        "files": {
            f"{CODE}/local_b1.json": record("local_b1", "s-branch-transcript", c, writtenBranches=["other"]),
            tx("s-branch-transcript"): branches("main", "feature/x"),
            f"{CODE}/local_b2.json": record("local_b2", "s-branch-head", c, writtenBranches=["first", "second"]),
            tx("s-branch-head"): branches("HEAD", "HEAD"),
            f"{CODE}/local_b3.json": record("local_b3", "s-branch-none", c, writtenBranches=["only"]),
            tx("s-branch-none"): branches(None),
            f"{CODE}/local_b4.json": record("local_b4", "s-branch-empty-list", c, writtenBranches=[]),
            tx("s-branch-empty-list"): branches(None),
            f"{CODE}/local_b5.json": record("local_b5", "s-branch-no-key", c),
            tx("s-branch-no-key"): branches(None),
            tx("s-branch-head-after"): branches("main", "HEAD", None),
            tx("s-branch-cli-none"): branches(None),
            f"{CODE}/local_b6.json": record("local_b6", "s-branch-gone", c, writtenBranches=["a", "b"]),
        },
    }


def case_last_max():
    c = f"{P}/garden"
    t_last = 1790856060000  # ts(1)

    def no_ts(entries):
        return [{k: v for k, v in e.items() if k != "timestamp"} for e in entries]
    return {
        "rule": "last is the later of the desktop record's lastActivityAt (int, float or numeric string; "
                "fractions dropped; 0 counts as missing) and the transcript's last timestamp, which is the "
                "timestamp of the last entry that has one (file order, not the maximum); either alone when the "
                "other is missing; null when neither exists. created is the record's createdAt (0 counts as "
                "missing), else the transcript's first timestamp. Transcript timestamps are read from their "
                "first 19 characters as UTC: milliseconds and any UTC offset are ignored, and an unparsable "
                "one still counts as the first or last timestamp, giving null.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden"],
        "files": {
            f"{CODE}/local_l1.json": record("local_l1", "s-last-record-later", c, createdAt=1790850000000,
                                            lastActivityAt=t_last + 600000),
            tx("s-last-record-later"): chat(c),
            f"{CODE}/local_l2.json": record("local_l2", "s-last-transcript-later", c, createdAt=1790850000000,
                                            lastActivityAt=t_last - 600000),
            tx("s-last-transcript-later"): chat(c),
            f"{CODE}/local_l3.json": record("local_l3", "s-last-string", c, lastActivityAt=str(t_last + 1000)),
            tx("s-last-string"): chat(c),
            f"{CODE}/local_l4.json": record("local_l4", "s-last-float", c, lastActivityAt=t_last + 2000.9),
            tx("s-last-float"): chat(c),
            tx("s-last-cli"): chat(c),
            f"{CODE}/local_l5.json": record("local_l5", "s-last-no-ts", c, lastActivityAt=t_last + 3000),
            tx("s-last-no-ts"): no_ts(chat(c)),
            f"{CODE}/local_l6.json": record("local_l6", "s-last-none", c),
            tx("s-last-none"): no_ts(chat(c)),
            tx("s-last-file-order"): [user("first", 5, c), asst("late reply", 9, c), user("second", 7, c),
                                      {"type": "ai-title", "aiTitle": "No timestamp on this entry"}],
            f"{CODE}/local_l7.json": record("local_l7", "s-last-gone", c, createdAt=1790850000000,
                                            lastActivityAt=t_last + 4000),
            f"{CODE}/local_l8.json": record("local_l8", "s-last-ms", c, lastActivityAt=t_last + 500),
            tx("s-last-ms"): [user("ms", 0, c, timestamp="2026-10-01T12:00:00.900Z"),
                              asst("ms reply", 1, c, timestamp="2026-10-01T12:01:00.900Z")],
            tx("s-last-offset"): [user("offset", 0, c, timestamp="2026-10-01T14:00:00.250+02:00"),
                                  asst("offset reply", 1, c, timestamp="2026-10-01T14:01:00+02:00")],
            tx("s-last-garbage"): [user("garbage last", 0, c), asst("reply", 1, c),
                                   {"type": "system", "timestamp": "not a time"}],
            f"{CODE}/local_l9.json": record("local_l9", "s-last-garbage-record", c, lastActivityAt=t_last - 5000),
            tx("s-last-garbage-record"): [user("garbage last", 0, c), asst("reply", 1, c),
                                          {"type": "system", "timestamp": "not a time"}],
            tx("s-created-garbage"): [{"type": "system", "timestamp": "2026-13-45T99:99:99Z"},
                                      user("garbage first", 0, c), asst("reply", 1, c)],
            f"{CODE}/local_la.json": record("local_la", "s-last-zero", c, createdAt=0, lastActivityAt=0),
            tx("s-last-zero"): chat(c),
        },
    }


def case_prompt_clip():
    c = f"{P}/garden"
    long400 = ("Please " + "water every bed " * 30)[:400]
    p281 = "p" * 281
    r280 = "r" * 280
    ws = "line one\n\n  line\ttwo   \r\n line three  "
    accented = "é" * 300           # U+00E9, one code point each
    emoji = "🌱" * 290              # outside the BMP: one code point, two UTF-16 units, four UTF-8 bytes
    combining = "é" * 150     # 300 code points: the clip splits a pair
    uws = "a" + "".join(ch + "b" for ch in UWS) + "​c"
    uws_long = "x" * 270 + UWS + "y" * 20
    blocks_user = [{"type": "text", "text": "part one"}, {"type": "image"}, {"type": "text", "text": "part two"}]
    blocks_reply = [{"type": "text", "text": "reply one"}, read_tool(f"{P}/garden/a.ts"),
                    {"type": "text", "text": "reply two"}]
    return {
        "rule": "first_prompt, last_prompt and last_reply are whitespace-collapsed (Python str.split(): Unicode "
                "whitespace including NBSP, U+3000, U+001C..U+001F and U+2028; not U+200B) and clipped to 280 "
                "characters (Unicode code points; 279 + an ellipsis); exactly 280 is kept. A message's text is "
                "its string content, or its text blocks joined with newlines. first_prompt falls back to the "
                "desktop record's initialMessage, clipped the same way.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden"],
        "files": {
            tx("s-clip-long"): [user(long400, 0, c), asst("ok", 1, c), user(p281, 2, c), asst(r280, 3, c)],
            tx("s-clip-whitespace"): [user(ws, 0, c), asst(ws, 1, c)],
            tx("s-clip-accented"): [user(accented, 0, c), asst(emoji, 1, c)],
            tx("s-clip-combining"): [user(combining, 0, c), asst("ok", 1, c)],
            tx("s-clip-unicode-ws"): [user(uws, 0, c), asst(uws, 1, c)],
            tx("s-clip-unicode-ws-long"): [user(uws_long, 0, c), asst(uws_long, 1, c)],
            tx("s-clip-blocks"): [user(blocks_user, 0, c), asst(blocks_reply, 1, c)],
            f"{CODE}/local_p1.json": record("local_p1", "s-clip-initial", c, title="From initialMessage",
                                            initialMessage="Initial " + "message " * 50),
            tx("s-clip-initial"): [asst("A reply with no prompt before it.", 1, c)],
        },
    }


def case_same_session():
    c = f"{P}/garden"
    pr = [{"prNumber": 3, "url": "https://github.com/example/garden/pull/3", "repo": "example/garden",
           "state": "OPEN", "branch": "feature/resume"}]
    no_ids = record("unused", "s-no-ids", c, title="Record without sessionId")
    del no_ids["sessionId"]
    no_host = live("s-no-ids", c, status="busy", entrypoint="claude-desktop")
    return {
        "rule": "A live process is its index row's session unless the row is a desktop record whose "
                "host_session_id differs from the live file's hostSessionId (a desktop transcript resumed "
                "from a terminal runs under its own process). Same session: the live status is laid over "
                "the index row. Different: the index row stays dormant with no status, and the live row is "
                "a copy of it with summary, needs_user and prs cleared and kind, instance, account, owner, "
                "host_session_id, project and archived taken from the live process. A cli row always matches. "
                "A record without sessionId and a live file without hostSessionId match (both null). A live "
                "session with no index row is the live row alone.",
        "config": APP_DIRS,
        "dirs": ["Projects/garden"],
        "files": {
            f"{CODE}/local_d1.json": record("local_d1", "s-desk", c, title="Desktop, same process",
                                            postTurnSummary={"status_detail": "waiting on you",
                                                             "needs_user": True}),
            tx("s-desk"): chat(c, "desktop prompt"),
            ".claude/sessions/1.json": live("s-desk", c, status="waiting", waitingFor="permission",
                                            entrypoint="claude-desktop", hostSessionId="local_d1"),
            f"{CODE}/local_d2.json": record("local_d2", "s-resumed", c, title="Desktop, resumed in a terminal",
                                            isArchived=True, prs=pr, writtenBranches=["feature/resume"],
                                            postTurnSummary={"status_detail": "PR open", "needs_user": False}),
            tx("s-resumed"): chat(c, "desktop prompt", branch=None),
            ".claude/sessions/2.json": live("s-resumed", c, status="busy", name="Resumed in a terminal"),
            f"{CODE}/local_d3.json": record("local_d3", "s-other-host", c, title="Desktop, other host id"),
            tx("s-other-host"): chat(c, "desktop prompt"),
            ".claude/sessions/3.json": live("s-other-host", c, entrypoint="claude-desktop",
                                            hostSessionId="local_elsewhere"),
            tx("s-cli"): chat(c, "terminal prompt"),
            ".claude/sessions/4.json": live("s-cli", c, status="busy", hostSessionId="local_stray"),
            ".claude/sessions/5.json": live("s-new", c, name="No transcript yet"),
            f"{CODE}/local_d4.json": no_ids,
            tx("s-no-ids"): chat(c, "no ids anywhere"),
            ".claude/sessions/6.json": no_host,
        },
    }


def case_transcript_scan_stale():
    c = f"{P}/garden"
    grow = [user("first ask", 0, c, gitBranch="main"), asst("first reply", 1, c),
            user("second ask", 2, c), asst("second reply", 3, c)]
    third = json.dumps(user("third ask", 4))
    replaced = [user(f"replaced {n}", 10 + i, c) for i, n in enumerate(("one", "two", "three"))] \
        + [asst("replaced reply", 20, c)]
    after = [user("after replace", 21, c)]
    same_size = [user(f"REPLACED {n}", 10 + i, c) for i, n in enumerate(("ONE", "TWO", "THREE"))] \
        + [asst("REPLACED REPLY", 20, c), user("AFTER REPLACE", 21, c)]
    longer = [user(f"rewritten in place {i:02d}", 30 + i, c) for i in range(12)]
    return {
        "rule": "The index reads a transcript incrementally (TranscriptScan, resumed at the byte offset where "
                "the last read stopped; a partial last line waits for the next read). TranscriptScan.stale(): "
                "a file replaced (new inode) or truncated (size below the offset) since the last read is read "
                "again from the start. A file rewritten in place to at least the old offset is not stale: the "
                "read resumes at the old offset, mid-file. A transcript whose [int(mtime), size] signature is "
                "unchanged is not read at all. steps run in order against one incremental index (scan_index "
                "with files and scans kept between calls, primed once on files); each step's stale is "
                "TranscriptScan.stale() just before that step's scan, and its expect.sessions is the rows "
                "that scan returned (changed transcripts only).",
        "dirs": ["Projects/garden"],
        "files": {
            tx("s-grow"): grow,
            tx("s-still"): chat(c, "untouched"),
        },
        "steps": [
            {"do": "append", "path": tx("s-grow"), "content": third[:20]},
            {"do": "append", "path": tx("s-grow"), "content": third[20:] + "\n"},
            {"do": "rewrite", "path": tx("s-grow"), "content": [user("fresh start", 5, c), asst("fresh reply", 6, c)]},
            {"do": "replace", "path": tx("s-grow"), "content": replaced},
            {"do": "append", "path": tx("s-grow"), "content": after},
            {"do": "rewrite", "path": tx("s-grow"), "content": same_size, "keep_mtime": True},
            {"do": "rewrite", "path": tx("s-grow"), "content": longer},
        ],
    }


def case_proc_start_other():
    c = f"{P}/garden"
    return {
        "rule": "A live file whose procStart is well formed but isn't this process's start time is dropped "
                "(pid reuse); one that matches is kept. {{PROC_START_OTHER}} is resolved per platform by the "
                "runner (see README); this expectation was produced by ccsession on the Mac format.",
        "dirs": ["Projects/garden"],
        "files": {
            ".claude/sessions/1.json": live("s-other-start", c, status="busy", procStart="{{PROC_START_OTHER}}"),
            ".claude/sessions/2.json": live("s-same-start", c, status="busy", procStart="{{PROC_START}}"),
        },
    }


CASES = {
    "worktree-folding": case_worktree_folding,
    "mentions-attribution": case_mentions_attribution,
    "record-without-transcript": case_record_without_transcript,
    "title-precedence-and-clip": case_title_precedence,
    "branches-fallback": case_branches_fallback,
    "last-max": case_last_max,
    "prompt-clip-280": case_prompt_clip,
    "same-session": case_same_session,
    "transcript-scan-stale": case_transcript_scan_stale,
    "proc-start-other": case_proc_start_other,
}


# ---------------------------------------------------------------- running ccsession

def load_ccsession(repo, workdir):
    """Unpacks ccsession at oracle.json's tag (git archive, read-only) into workdir and imports it
    with HOME pointed at an empty temp dir and an empty process table."""
    global R, T
    with open(ORACLE, encoding="utf-8") as f:
        oracle = json.load(f)
    tag = oracle["tag"]
    commit = subprocess.run(["git", "-C", repo, "rev-parse", tag + "^{commit}"], check=True,
                            capture_output=True, text=True).stdout.strip()
    if commit != oracle["commit"]:
        sys.exit(f"{repo}: tag {tag} is {commit}, but oracle.json pins {oracle['commit']}. The oracle "
                 f"changed; update oracle.json on purpose and regenerate, or point --ccsession elsewhere.")
    tar = subprocess.run(["git", "-C", repo, "archive", "--format=tar", tag, "ccsession", "tests", "schema"],
                         check=True, capture_output=True).stdout
    src = os.path.join(workdir, "ccsession-" + tag)
    with tarfile.open(fileobj=io.BytesIO(tar)) as tf:
        tf.extractall(src, filter="data")
    home = os.path.join(workdir, "home")
    os.makedirs(home)
    os.environ["HOME"] = home
    for k in ("CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME"):
        os.environ.pop(k, None)
    sys.path[:0] = [src, os.path.join(src, "tests")]
    import ccsession.owner as owner
    import ccsession.reader as reader
    import test_schema
    assert os.path.dirname(os.path.abspath(reader.__file__)).startswith(src), reader.__file__
    assert reader.HOME == home, "ccsession must not see the real home"
    owner.process_table = lambda: {}  # owner.pid is then always null: reproducible
    R, T = reader, test_schema
    return tag, commit


def other_start():
    """A well-formed procStart (Mac format: UTC asctime) one hour before this process started."""
    real = R.real_start_utc(os.getpid())
    t = calendar.timegm(time.strptime(" ".join(real.split()), "%a %b %d %H:%M:%S %Y")) - 3600
    return time.asctime(time.gmtime(t))


def fill_text(text, home):
    """ccsession's fill() over fixture text, after {{PROC_START_OTHER}}, which it doesn't know."""
    path = os.path.join(home, ".case.json")
    with open(path, "w", encoding="utf-8") as f:
        f.write(text.replace("{{PROC_START_OTHER}}", other_start()))
    out = T.fill(path, home)
    os.remove(path)
    return out


def unfill(value, home):
    """The inverse of fill(): the case home back to {{HOME}}, this pid back to "{{PID}}"."""
    me = os.getpid()
    if isinstance(value, dict):
        return {k: ("{{PID}}" if k == "pid" and v == me else unfill(v, home)) for k, v in value.items()}
    if isinstance(value, list):
        return [unfill(v, home) for v in value]
    if isinstance(value, str):
        return value.replace(home, "{{HOME}}")
    return value


def recorded(rows, home):
    out = {}
    for row in sorted(rows, key=lambda r: str(r.get("id"))):
        row = R.public(row)
        out[row["id"]] = unfill(row, home)
    return out


def write_content(path, content, mode):
    with open(path, mode, encoding="utf-8") as f:
        if isinstance(content, list):
            f.write("".join(json.dumps(line) + "\n" for line in content))
        else:
            f.write(content)


def run_steps(case, home):
    """Primes one incremental index (the daemon's refresh_index: scan_index with files and scans
    kept) on the case's files, then applies each step and records what the next scan returns."""
    cfg = dict(R.DEFAULT_CONFIG, claude_dir=os.path.join(home, ".claude"),
               projects_root=os.path.join(home, "Projects"))
    cfg.update(case.get("config") or {})
    out = []
    with mock.patch.object(R, "APP_SUPPORT", os.path.join(home, "Library", "Application Support")):
        desktop = R.read_desktop_index(R.data_dirs(cfg))
        scans = {}
        _, files, _ = R.scan_index(cfg, files=None, desktop=desktop, scans=scans)
        for step in case["steps"]:
            path = os.path.join(home, step["path"])
            before = os.stat(path)
            if step["do"] == "append":
                write_content(path, step["content"], "a")
            elif step["do"] == "rewrite":  # same inode, truncated and rewritten
                write_content(path, step["content"], "w")
            elif step["do"] == "replace":  # new inode, renamed over the old file
                write_content(path + ".new", step["content"], "w")
                os.replace(path + ".new", path)
            else:
                raise ValueError(step["do"])
            if step.get("keep_mtime"):
                os.utime(path, ns=(before.st_atime_ns, before.st_mtime_ns))
            stale = {step["path"]: scans[path].stale(os.stat(path))}
            rows, files, _ = R.scan_index(cfg, files=files, desktop=desktop, scans=scans)
            out.append({"stale": stale, "expect": {"sessions": recorded(rows.values(), home)}})
    return out


def run(case):
    """(expect, step results) for a case, from ccsession, in a fresh temp home."""
    text = json.dumps(case)
    with tempfile.TemporaryDirectory() as home:
        home = os.path.realpath(home)
        live, sessions, _ = T.run_case(fill_text(text, home), home)
        expect = {"live": recorded(live, home), "sessions": recorded(sessions, home)}
    steps = None
    if case.get("steps"):
        with tempfile.TemporaryDirectory() as home:
            home = os.path.realpath(home)
            c = fill_text(text, home)
            T.run_case(dict(c, steps=None), home)  # lays the files out; the read itself is discarded
            steps = run_steps(c, home)
    return expect, steps


def generate(name):
    case = CASES[name]()
    expect, steps = run(case)
    out = {"rule": case["rule"]}
    for k in ("config", "dirs", "files"):
        if k in case:
            out[k] = case[k]
    out["expect"] = expect
    if steps is not None:
        out["steps"] = [dict(s, **r) for s, r in zip(case["steps"], steps)]
    return out


# ---------------------------------------------------------------- checking

def compare(path):
    """ccsession's TestReaderRules.test_cases for one fixture file (plus its steps, if any): a list
    of differences, empty when ccsession produces what the fixture expects."""
    errs = []
    with open(path, encoding="utf-8") as f:
        text = f.read()
    raw = json.loads(text)
    with tempfile.TemporaryDirectory() as home:
        home = os.path.realpath(home)
        case = fill_text(text, home)
        live, sessions, _ = T.run_case(case, home)
        got = {"live": {lv["id"]: lv for lv in live}, "sessions": {s["id"]: s for s in sessions}}
        for part in ("live", "sessions"):
            if set(got[part]) != set(case["expect"][part]):
                errs.append(f"{part} ids {sorted(got[part])} != {sorted(case['expect'][part])}")
                continue
            for sid, want in case["expect"][part].items():
                have = {k: got[part][sid].get(k) for k in want}
                if have != want:
                    diff = {k: (have[k], want[k]) for k in want if have[k] != want[k]}
                    errs.append(f"{part} {sid}: (ccsession, fixture) {diff}")
        if T.jsonschema:
            v = T.validator(T.closed(T.schema()))
            for row in live + sessions:
                errs += [f"schema {row['id']}: {e.message}" for e in v.iter_errors(row)]
    if raw.get("steps"):
        _, steps = run(raw)
        want = [{"stale": s["stale"], "expect": s["expect"]} for s in raw["steps"]]
        if steps != want:
            errs.append("steps differ from ccsession's incremental scan")
    return errs


def escape_invisible(text):
    """JSON text with combining marks, format and control characters and non-ASCII spaces written
    as \\u escapes, so they are visible in the file; other non-ASCII stays as is."""
    def esc(ch):
        o = ord(ch)
        if o > 0xFFFF:
            o -= 0x10000
            return "\\u%04x\\u%04x" % (0xD800 + (o >> 10), 0xDC00 + (o & 0x3FF))
        return "\\u%04x" % o
    return "".join(esc(ch) if ch not in " \n" and unicodedata.category(ch)[0] in "ZCM" else ch for ch in text)


def dump(obj):
    return escape_invisible(json.dumps(obj, indent=2, ensure_ascii=False)) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ccsession", default=os.path.expanduser("~/Projects/ccsession"),
                    help="ccsession git checkout (read only; the tag is taken with git archive)")
    ap.add_argument("--check", action="store_true", help="compare with the files on disk; write nothing")
    ap.add_argument("names", nargs="*", help="generated cases to (re)write; default all")
    args = ap.parse_args(argv)
    names = args.names or list(CASES)
    with tempfile.TemporaryDirectory() as work:
        tag, commit = load_ccsession(args.ccsession, work)
        print(f"ccsession {tag} ({commit}), jsonschema {'on' if T.jsonschema else 'off (not installed)'}")
        bad = 0
        for name in names:
            path = os.path.join(READER, name + ".json")
            fx = generate(name)
            if args.check:
                try:
                    with open(path, encoding="utf-8") as f:
                        same = f.read() == dump(fx)
                except FileNotFoundError:
                    same = False
                if not same:
                    bad += 1
                    print(f"STALE   {name}.json (regenerated output differs from the file)")
            else:
                with open(path, "w", encoding="utf-8") as f:
                    f.write(dump(fx))
                print(f"wrote   {name}.json")
        for name in sorted(os.listdir(READER)):
            if name.endswith(".json"):
                errs = compare(os.path.join(READER, name))
                bad += bool(errs)
                print(f"{'FAIL' if errs else 'ok  '}    reader/{name}" + "".join(f"\n          {e}" for e in errs))
        for name in sorted(os.listdir(DIVERGENCES)):
            if name.endswith(".json"):
                # Hand-written on purpose: each must still differ from ccsession, or it isn't a divergence.
                errs = [e for e in compare(os.path.join(DIVERGENCES, name)) if not e.startswith("schema ")]
                bad += not errs
                print(f"{'diverges' if errs else 'SAME AS ORACLE'} divergences/{name}"
                      + "".join(f"\n          {e}" for e in errs))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
