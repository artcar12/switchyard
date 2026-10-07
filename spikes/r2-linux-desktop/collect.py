#!/usr/bin/env python3
"""R2 collector (Switchyard phase 0, throwaway): what the Claude desktop app writes on this machine,
in the shape ccsession's Mac reader expects, scrubbed. Standard library only. Uploads nothing.

  python3 collect.py                 layout, key sets, live files, process tree, claude:// handler
  python3 collect.py deeplink        the deep-link test (interactive; run with a session open)
  python3 collect.py --out DIR       write somewhere else (default: out-<platform>/ beside this file)

Saved: names and structure, JSON key paths with value types, a few enum values (status, kind,
entrypoint, ...), counts and yes/no checks. Never saved: prompts, titles, summaries, cwd values,
file contents, .key files (only their names and sizes). Usernames, the hostname, the home path,
emails, UUIDs and long tokens are replaced with placeholders (<user>, <UUID-3>, <ACCT-1>, ...).
Review everything in the output folder before committing it.
"""
import argparse
import datetime as dt
import glob
import hashlib
import json
import os
import platform
import re
import shutil
import socket
import subprocess
import sys
import time
from collections import Counter, defaultdict

HOME = os.path.expanduser("~")
USER = os.environ.get("USER") or os.path.basename(HOME)
HOST = socket.gethostname().split(".")[0]
# Generic hostnames ("ubuntu", "dev") would garble ordinary words; only scrub/check distinctive ones.
HOST_CHECKED = len(HOST) > 3 and HOST.lower() not in {"ubuntu", "linux", "localhost", "debian", "fedora", "desktop", "laptop"}
LINUX = sys.platform.startswith("linux")
HERE = os.path.dirname(os.path.abspath(__file__))
CLAUDE_DIR = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(HOME, ".claude")
DEEP_LINK = "claude://claude.ai/epitaxy/{}"  # ccsession daemon.DEEP_LINK

# ------------------------------------------------------------------ scrubbing

UUID_RX = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
EMAIL_RX = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
HEX_RX = re.compile(r"\b[0-9a-fA-F]{24,}\b")
PREFIXED_ID_RX = re.compile(r"\b([a-z]{2,8})_(?=[0-9A-Za-z]*\d)[0-9A-Za-z]{16,}\b")  # cse_..., toolu_..., session_...
TOKEN_RX = re.compile(r"\b(?=[A-Za-z0-9_-]*\d)(?=[A-Za-z0-9_-]*[A-Za-z])[A-Za-z0-9_-]{32,}\b")
_ph = {}
_roles = Counter()
# Extra words to redact everywhere (company, client or repo names): --scrub a,b or R2_SCRUB=a,b
EXTRA = [w for w in os.environ.get("R2_SCRUB", "").split(",") if len(w.strip()) > 2]


def placeholder(value, role="UUID"):
    """The same value always gets the same placeholder within a run."""
    k = value.lower()
    if k not in _ph:
        _roles[role] += 1
        _ph[k] = f"<{role}-{_roles[role]}>"
    return _ph[k]


def scrub(s):
    if s is None:
        return s
    s = str(s)
    if HOME and HOME != "/":
        s = s.replace(HOME, "~")
    s = EMAIL_RX.sub("<email>", s)
    s = UUID_RX.sub(lambda m: placeholder(m.group(0)), s)
    s = HEX_RX.sub("<hex>", s)
    s = PREFIXED_ID_RX.sub(lambda m: m.group(1) + "_<id>", s)
    s = TOKEN_RX.sub("<token>", s)
    # Hostname first: it often contains the username ("name-Latitude-5440").
    if HOST_CHECKED:
        s = re.sub(r"\b" + re.escape(HOST) + r"\b", "<host>", s, flags=re.I)
    if USER and len(USER) > 2:
        s = re.sub(r"\b" + re.escape(USER) + r"\b", "<user>", s)
    for word in EXTRA:
        s = re.sub(re.escape(word), "<redacted>", s, flags=re.I)
    # Repo and folder names under home are private too.
    s = re.sub(r"~/(Projects|src|code|work|dev|git|repos)/[^/\s\"']+",
               lambda m: f"~/{m.group(1)}/" + placeholder(m.group(0), "DIR"), s)
    return s


# ------------------------------------------------------------------ JSON shapes

DATE_RX = re.compile(r"^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}")
ENUM_KEYS = {"status", "kind", "entrypoint", "state", "type", "waitingFor", "permissionMode", "model",
             "source", "origin", "platform", "mode", "operation", "subtype", "level", "effort"}
ENUM_RX = re.compile(r"^[A-Za-z0-9 ._:-]{1,40}$")


def mask(s):
    return re.sub(r"[a-z]", "a", re.sub(r"[A-Z]", "A", re.sub(r"\d", "9", s)))


def str_kind(key, s):
    if key in ENUM_KEYS and ENUM_RX.match(s) and not UUID_RX.search(s):
        return f"str={s!r}"
    if UUID_RX.fullmatch(s):
        return "str:uuid"
    if re.fullmatch(r"local_" + UUID_RX.pattern, s):
        return "str:local_<uuid>"
    if re.fullmatch(r"[a-z]+_[0-9A-Za-z]{16,}", s):
        return f"str:{s.split('_')[0]}_<id>"
    if DATE_RX.match(s):
        return f"str:iso-date({mask(s)})"
    if re.fullmatch(r"-?\d+(\.\d+)?", s):
        return "str:numeric"
    if re.fullmatch(r"[A-Z][a-z]{2} [A-Z][a-z]{2} [ \d]\d \d\d:\d\d:\d\d \d{4}", s):
        return f"str:asctime({mask(s)})"
    if s.startswith(("http://", "https://")):
        return "str:url"
    if s.startswith(("claude://",)):
        return "str:claude-url"
    if s.startswith("/") or s.startswith("~"):
        return "str:abs-path"
    if EMAIL_RX.fullmatch(s):
        return "str:email"
    if s == "":
        return "str:empty"
    return "str:text"


# Objects whose keys are names the user chose (MCP servers, env vars, ...), not field names.
DYN_PARENTS = {"mcpServers", "env", "headers", "projects", "accounts", "organizations", "servers", "tools",
               "permissions", "extensions", "plugins", "marketplaces", "repos", "workspaces", "worktrees",
               "launchPreviewPrivateNetworkReadPins", "launchPreviewPersistedWorkspaces", "originPins",
               "chromeAllowedDomains", "webFetchAllowedUrls", "previousTitles"}


def dynamic_key(k):
    """Keys that are data (ids, paths, emails), not field names."""
    return bool(UUID_RX.search(k) or k.startswith(("/", "~")) or "@" in k or "://" in k or "." in k
                or re.fullmatch(r"[\d_:.-]+", k) or re.search(r":\d+", k)
                or re.search(r"(?=[0-9a-f]*\d)[0-9a-f]{6,}", k) or len(k) > 60)


def walk(v, path, out, key=""):
    """Adds (key path, value kind) pairs for one JSON value into out (a set)."""
    if isinstance(v, dict) and path.count(".") + path.count("[]") >= 4:
        out.add((path, "object (deeper keys not read)"))
    elif isinstance(v, dict):
        out.add((path or ".", "object"))
        for k, x in v.items():
            name = "<key>" if dynamic_key(k) or key in DYN_PARENTS else k
            walk(x, f"{path}.{name}" if path else name, out, k)
    elif isinstance(v, list):
        out.add((path, f"array"))
        for x in v[:50]:
            walk(x, path + "[]", out, key)
    elif isinstance(v, bool):
        out.add((path, "bool"))
    elif isinstance(v, int):
        kind = "int"
        if 1_000_000_000_000 <= v <= 9_999_999_999_999:
            kind = "int:epoch-ms"
        elif 1_000_000_000 <= v <= 9_999_999_999:
            kind = "int:epoch-s"
        out.add((path, kind))
    elif isinstance(v, float):
        out.add((path, "float"))
    elif v is None:
        out.add((path, "null"))
    else:
        out.add((path, str_kind(key, v)))


class KeySet:
    """Union of key paths over many JSON documents: path -> kinds, and in how many docs it appears."""

    def __init__(self):
        self.kinds = defaultdict(set)
        self.docs = Counter()
        self.n = 0
        self.bad = 0

    def add(self, doc):
        self.n += 1
        seen = set()
        walk(doc, "", seen)
        for path, kind in seen:
            self.kinds[path].add(kind)
        for path in {p for p, _ in seen}:
            self.docs[path] += 1

    def lines(self):
        out = [f"  ({self.n} documents{', %d unparseable' % self.bad if self.bad else ''})"]
        for path in sorted(self.kinds):
            kinds = scrub(" | ".join(sorted(self.kinds[path])))
            out.append(f"  {scrub(path):<48} {kinds:<40} {self.docs[path]}/{self.n}")
        return out


def load_json(path):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return None


# ------------------------------------------------------------------ helpers

def run(cmd, timeout=10):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout,
                           env={**os.environ, "LC_ALL": "C"})
        return p.returncode, p.stdout, p.stderr
    except Exception as e:  # missing tool, timeout
        return None, "", str(e)


def data_dirs():
    if LINUX:
        base = os.environ.get("XDG_CONFIG_HOME") or os.path.join(HOME, ".config")
        cands = glob.glob(os.path.join(base, "Claude*")) + glob.glob(os.path.join(base, "claude*"))
        cands += glob.glob(os.path.join(HOME, "snap", "claude*", "current", ".config", "Claude*"))
        cands += glob.glob(os.path.join(HOME, ".var", "app", "*laude*", "config", "Claude*"))
    else:
        cands = glob.glob(os.path.join(HOME, "Library", "Application Support", "Claude*"))
    return sorted(d for d in set(cands) if os.path.isdir(d))


CHROMIUM = {"Cache", "Code Cache", "GPUCache", "DawnGraphiteCache", "DawnWebGPUCache", "IndexedDB", "Local Storage",
            "Session Storage", "blob_storage", "Service Worker", "Crashpad", "Partitions", "Shared Dictionary",
            "SharedStorage", "WebStorage", "File System", "shared_proto_db", "VideoDecodeStats", "sentry", "fcache",
            "Trust Tokens", "DIPS", "Cookies", "Network Persistent State", "TransportSecurity", "Local State",
            "Preferences", "Dictionaries", "databases", "logs"}
RECORD_DIRS = ("claude-code-sessions", "local-agent-mode-sessions")


def find_records(root, max_depth=6):
    """Every local_*.json under root, at any depth (Mac: <acct>/<org>/local_<uuid>.json). Cowork's
    local_<uuid>/ session folders hold transcripts, not records, so they're skipped."""
    out = []
    for dp, dns, fns in os.walk(root):
        if os.path.relpath(dp, root).count(os.sep) >= max_depth:
            dns[:] = []
        dns[:] = [x for x in dns if not x.startswith("local_")]
        out += [os.path.join(dp, fn) for fn in fns if fn.startswith("local_") and fn.endswith(".json")]
    return out


def record_folders(f, root):
    """Folder names between root and the record file."""
    return os.path.relpath(f, root).split(os.sep)[:-1]


def count_files(d, limit=20000):
    n = 0
    for _, _, files in os.walk(d):
        n += len(files)
        if n > limit:
            return f">{limit}"
    return n


SAFE_NAMES = {".claude", "projects", "outputs", "uploads", "files", "tmp", "logs", "sessions", "todos",
              "memory", "shell-snapshots", "settings.json", ".git"}
# Depth 0-2 names shown as-is only when they look like the app's own (kebab-case, optional extension);
# a user-chosen kebab-case name would still pass, hence the review step.
APP_NAME_RX = re.compile(r"[a-z][a-z0-9]*(-[a-z0-9]+)*(\.[a-z]{2,5})?")


def pattern_of(rel, roles):
    """A relative path with ids swapped for role placeholders (ACCT, ORG, ...)."""
    parts = []
    for i, p in enumerate(rel.split(os.sep)):
        if UUID_RX.search(p) or re.fullmatch(r"[0-9a-f]{16,}", p):
            role = roles[i] if i < len(roles) else "ID"
            p = UUID_RX.sub("<uuid>", p) if p.startswith("local_") else f"<{role}>"
            p = re.sub(r"[0-9a-f]{16,}", "<hex>", p)
        elif re.fullmatch(r"\d+", p):
            p = "<n>"
        elif p not in SAFE_NAMES and (i >= 3 or not APP_NAME_RX.fullmatch(p)):
            # Inside a session folder, or not an app-style name: may be the user's own file name.
            ext = os.path.splitext(p)[1]
            p = "<name>" + (ext if ext in (".json", ".jsonl", ".md", ".txt", ".log", ".key", ".lock") else "")
        parts.append(scrub(p))
    return "/".join(parts)


def slug(path):
    return re.sub(r"[^A-Za-z0-9]", "-", path)


def transcripts_by_id():
    out = {}
    for p in glob.glob(os.path.join(CLAUDE_DIR, "projects", "*", "*.jsonl")):
        out[os.path.splitext(os.path.basename(p))[0]] = p
    return out


# ------------------------------------------------------------------ sections

def section_meta(w):
    w("## Machine")
    w(f"- platform: {platform.system()} {platform.release()} {platform.machine()}")
    if LINUX and os.path.exists("/etc/os-release"):
        osr = dict(l.strip().split("=", 1) for l in open("/etc/os-release") if "=" in l)
        w(f"- os: {osr.get('PRETTY_NAME', '?').strip(chr(34))}")
        w(f"- session: XDG_SESSION_TYPE={os.environ.get('XDG_SESSION_TYPE', '?')} "
          f"XDG_CURRENT_DESKTOP={os.environ.get('XDG_CURRENT_DESKTOP', '?')}")
        rc, out, _ = run(["dpkg-query", "-W", "-f=${Package} ${Version}\\n"])
        pk = [l for l in out.splitlines() if "claude" in l.lower()]
        w(f"- claude packages (dpkg): {', '.join(pk) if pk else 'none'}")
        rc, out, _ = run(["snap", "list"])
        w(f"- claude snaps: {', '.join(l.split()[0] + ' ' + l.split()[1] for l in out.splitlines() if 'claude' in l.lower()) or 'none'}")
        rc, out, _ = run(["flatpak", "list", "--columns=application,version"])
        w(f"- claude flatpaks: {', '.join(l for l in out.splitlines() if 'laude' in l) or 'none'}")
    else:
        for app in sorted(glob.glob("/Applications/Claude*.app")):
            rc, out, _ = run(["defaults", "read", os.path.join(app, "Contents", "Info"), "CFBundleShortVersionString"])
            w(f"- {os.path.basename(app)}: {out.strip() or '?'}")
    exe = shutil.which("claude")
    rc, out, _ = run([exe, "--version"]) if exe else (None, "", "")
    w(f"- claude CLI: {scrub(exe) if exe else 'not on PATH'} {out.strip()}")
    w(f"- CLAUDE_CONFIG_DIR: {'set' if os.environ.get('CLAUDE_CONFIG_DIR') else 'unset'}")
    w("")


def section_layout(w, keys_out, dirs):
    w("## Desktop data dirs")
    if not dirs:
        w("- none found" + (" under ~/.config (also looked in ~/snap and ~/.var/app)" if LINUX else ""))
        w("")
        return {}
    records = {}
    for d in dirs:
        w(f"### {scrub(d)}")
        w("```")
        for name in sorted(os.listdir(d)):
            p = os.path.join(d, name)
            if os.path.islink(p):
                # e.g. Electron's SingletonLock/SingletonCookie: dangling links whose target holds the hostname.
                kind, extra = "link", "(symlink, target not read)"
            elif os.path.isdir(p):
                kind = "dir "
                extra = f"{count_files(p)} files" + (" (chromium, not read)" if name in CHROMIUM else "")
            else:
                kind = "file"
                try:
                    extra = f"{os.lstat(p).st_size} B"
                except OSError:
                    extra = "(vanished)"
            w(f"{kind} {scrub(name):<44} {extra}")
        w("```")
        # Top-level JSON files: key sets only.
        for f in sorted(glob.glob(os.path.join(d, "*.json"))):
            if os.path.basename(f) in CHROMIUM:
                continue
            ks = KeySet()
            doc = load_json(f)
            if doc is None:
                ks.bad += 1
            else:
                ks.add(doc)
            keys_out.append(f"\n[{scrub(os.path.basename(d))}/{os.path.basename(f)}]")
            keys_out.extend(ks.lines())
        # Record trees.
        for sub in RECORD_DIRS:
            root = os.path.join(d, sub)
            if not os.path.isdir(root):
                w(f"- {sub}/: absent")
                continue
            pats = Counter()
            for dp, dns, fns in os.walk(root):
                rel = os.path.relpath(dp, root)
                depth = 0 if rel == "." else rel.count(os.sep) + 1
                if depth > 4:
                    dns[:] = []
                    continue
                for fn in fns:
                    r = os.path.normpath(os.path.join(rel, fn))
                    pats[pattern_of(r, ["ACCT", "ORG", "SESSION", "ID", "ID"])] += 1
            w(f"- {sub}/ file patterns (depth <= 5):")
            w("```")
            for pat, n in pats.most_common(40):
                w(f"{n:6}  {pat}")
            w("```")
            for f in find_records(root):
                folders = record_folders(f, root)
                if len(folders) == 2:  # the Mac shape
                    placeholder(folders[0], "ACCT")
                    placeholder(folders[1], "ORG")
                records.setdefault((d, sub), []).append(f)
    w("")
    return records


def section_records(w, keys_out, records):
    w("## Desktop records (Mac: <data dir>/claude-code-sessions/<acct>/<org>/local_<uuid>.json)")
    if not records:
        w("- no records found")
        w("")
        return {}
    by_host = {}
    tx = transcripts_by_id()
    for (d, sub), files in sorted(records.items()):
        ks = KeySet()
        c = Counter()
        for f in files:
            j = load_json(f)
            if not isinstance(j, dict):
                ks.bad += 1
                continue
            ks.add(j)
            stem = os.path.splitext(os.path.basename(f))[0]
            folders = record_folders(f, os.path.join(d, sub))
            c["records"] += 1
            c[f"record at depth {len(folders)} (folders between {sub}/ and the file; Mac: 2 = <acct>/<org>)"] += 1
            c["sessionId == file name"] += j.get("sessionId") == stem
            cli = j.get("cliSessionId")
            c["has cliSessionId"] += bool(cli)
            c["cliSessionId has a transcript in ~/.claude/projects"] += bool(cli and cli in tx)
            cwd = j.get("originCwd") or j.get("cwd")
            if cli and cli in tx and isinstance(cwd, str):
                c["transcript dir == slug(cwd)"] += os.path.basename(os.path.dirname(tx[cli])) == slug(cwd)
            c["isArchived true"] += j.get("isArchived") is True
            names = ["account folder", "org folder"] if len(folders) == 2 else [f"folder {i + 1}" for i in range(len(folders))]
            for k, v in j.items():
                for name, folder in zip(names, folders):
                    if isinstance(v, str) and v == folder:
                        c[f"field {k} == {name}"] += 1
            if j.get("sessionId"):
                by_host[j["sessionId"]] = (f, j)
        w(f"### {scrub(os.path.basename(d))}/{sub}: {len(files)} records")
        for k, n in sorted(c.items()):
            w(f"- {k}: {n}")
        keys_out.append(f"\n[record keys: {scrub(os.path.basename(d))}/{sub}]")
        keys_out.extend(ks.lines())
    w("")
    return by_host


def same_start(proc_start, real):
    """ccsession reader.same_start: procStart vs ps lstart within 2 s."""
    fmt = "%a %b %d %H:%M:%S %Y"
    try:
        a = time.mktime(time.strptime(" ".join(proc_start.split()), fmt))
        b = time.mktime(time.strptime(" ".join(real.split()), fmt))
        return abs(a - b) <= 2
    except (ValueError, AttributeError):
        return None


def real_start_utc(pid):
    rc, out, _ = run(["ps", "-o", "lstart=", "-p", str(pid)])
    try:
        t = time.mktime(time.strptime(" ".join(out.split()), "%a %b %d %H:%M:%S %Y"))
        return time.asctime(time.gmtime(t))
    except ValueError:
        return None


def pid_alive(pid):
    try:
        os.kill(int(pid), 0)
        return True
    except PermissionError:
        return True
    except Exception:
        return False


def section_live(w, keys_out, by_host):
    sdir = os.path.join(CLAUDE_DIR, "sessions")
    w("## Live files (Mac: ~/.claude/sessions/<pid>.json)")
    if not os.path.isdir(sdir):
        w(f"- {scrub(sdir)} absent")
        w("")
        return []
    names = sorted(os.listdir(sdir))
    pats = Counter(scrub(re.sub(r"[0-9a-f]{32,}", "<hex>", re.sub(r"^\d+", "<pid>", n))) for n in names)
    w("- file name patterns: " + ", ".join(f"{p} x{n}" for p, n in sorted(pats.items())))
    keyfiles = [n for n in names if n.endswith(".key")]
    if keyfiles:
        sts = []
        for n in keyfiles:
            try:
                sts.append(os.lstat(os.path.join(sdir, n)))
            except OSError:  # session ended mid-run
                pass
        modes = Counter(oct(st.st_mode & 0o777) for st in sts)
        sizes = Counter(st.st_size for st in sts)
        w(f"- .key files (contents not read): modes {dict(modes)}, sizes {dict(sizes)}")
    ks = KeySet()
    c = Counter()
    rows = []
    for n in names:
        if not n.endswith(".json"):
            continue
        j = load_json(os.path.join(sdir, n))
        if not isinstance(j, dict):
            ks.bad += 1
            continue
        ks.add(j)
        pid = j.get("pid")
        alive = pid_alive(pid) if pid else False
        ps = j.get("procStart")
        match = same_start(ps, real_start_utc(pid)) if (alive and ps) else None
        c["files"] += 1
        c[f"entrypoint={j.get('entrypoint')!r}"] += 1
        c[f"kind={j.get('kind')!r}"] += 1
        c[f"status={j.get('status')!r}"] += 1
        c["pid alive"] += alive
        if alive:
            c["alive, procStart matches ps lstart (2 s)" if match else
              ("alive, no procStart" if not ps else "alive, procStart MISMATCH")] += 1
        h = j.get("hostSessionId")
        if h:
            c["has hostSessionId"] += 1
            c["hostSessionId matches a desktop record sessionId"] += h in by_host
        if alive:
            rows.append((pid, j))
    for k, n in sorted(c.items()):
        w(f"- {k}: {n}")
    keys_out.append("\n[live file keys: ~/.claude/sessions/<pid>.json]")
    keys_out.extend(ks.lines())
    w("")
    return rows


def section_transcripts(w, keys_out, by_host):
    """Key sets of the newest few desktop transcripts (keys and entry types only)."""
    tx = transcripts_by_id()
    def mtime(fj):
        try:
            return os.path.getmtime(fj[0])
        except OSError:
            return 0

    recs = sorted(by_host.values(), key=mtime, reverse=True)
    picks = [tx[j["cliSessionId"]] for _, j in recs if j.get("cliSessionId") in tx][:5]
    w(f"## Transcripts (Mac: ~/.claude/projects/<slug>/<cliSessionId>.jsonl)")
    w(f"- {len(tx)} transcripts; key sets from the {len(picks)} newest desktop ones (see keys.txt)")
    ks = KeySet()
    types = Counter()
    for p in picks:
        with open(p, encoding="utf-8", errors="replace") as f:
            for i, line in enumerate(f):
                if i >= 5000:
                    break
                try:
                    e = json.loads(line)
                except ValueError:
                    ks.bad += 1
                    continue
                if isinstance(e, dict):
                    # Only top-level keys plus message.* keys: content blocks hold prompt text.
                    top = {k: (v if not isinstance(v, (dict, list)) else {}) for k, v in e.items()}
                    if isinstance(e.get("message"), dict):
                        top["message"] = {k: None for k in e["message"]}
                    ks.add(top)
                    types[str(e.get("type"))] += 1
    w(f"- entry types: {dict(types.most_common())}")
    keys_out.append("\n[transcript entry keys (top level + message.*)]")
    keys_out.extend(ks.lines())
    w("")


# ---- processes

def proc_table():
    """{pid: (ppid, user, args)} from ps; args unscrubbed (scrubbed on output)."""
    # uid, not user: procps truncates or numbers long user names.
    rc, out, _ = run(["ps", "-A", "-ww", "-o", "pid=", "-o", "ppid=", "-o", "uid=", "-o", "args="])
    t = {}
    for line in out.splitlines():
        parts = line.split(None, 3)
        if len(parts) >= 3 and parts[0].isdigit() and parts[1].isdigit():
            t[int(parts[0])] = (int(parts[1]), parts[2], parts[3] if len(parts) > 3 else "")
    return t


CLAUDEISH = re.compile(r"claude|anthropic|electron|disclaimer", re.I)
_progs = {}


def split_prog(args):
    """(program, other args). ps joins argv with spaces, so a program path with spaces in it
    ("Application Support") is found by the longest prefix that is an existing file."""
    if args not in _progs:
        toks = args.split(" ")
        hit = None
        for i in range(min(len(toks), 8), 1, -1):
            cand = " ".join(toks[:i])
            if "/" in cand and os.path.isfile(cand):
                hit = (cand, toks[i:])
                break
        _progs[args] = hit or (toks[0], toks[1:])
    return _progs[args]


def prog_of(args):
    return split_prog(args)[0]
# CLI flags whose values are kept (enum-like values only); every other value and positional is <arg>.
SAFE_VALUE_FLAGS = {"--output-format", "--input-format", "--permission-mode", "--model", "--resume", "-r",
                    "--session-id", "--setting-sources", "--permission-prompt-tool", "--max-turns", "--effort"}
SAFE_VALUE = re.compile(r"[A-Za-z0-9._:,<>-]{1,60}")
# A token kept as a flag name: short (-r) or a plain long option. Anything else that starts with "-"
# (e.g. a prompt word like "-acme-prod") is treated as an argument.
FLAG_NAME = re.compile(r"-[A-Za-z0-9]|--[a-z][a-z0-9-]{1,40}")


def safe_args(args, electron=False):
    """Electron (desktop main and --type= helpers) keeps all flags, scrubbed. A Claude CLI keeps its
    flag names, plus values of SAFE_VALUE_FLAGS; prompts and other positionals become <arg>.
    Anything else shows only its program name."""
    prog, rest = split_prog(args)
    toks = [prog] + rest
    if not CLAUDEISH.search(prog):
        return scrub(os.path.basename(prog)) + (" [args hidden]" if rest else "")
    out = [scrub(prog)]
    if electron:
        for t in toks[1:]:
            out.append(f"<arg {len(t)} chars>" if len(t) > 120 or t.startswith(("{", "[")) else scrub(t))
        return " ".join(out)
    prev = None
    for t in toks[1:]:
        flag, eq, val = t.partition("=")
        if t.startswith("-") and FLAG_NAME.fullmatch(flag):
            if eq:
                out.append(flag + "=" + (scrub(val) if flag in SAFE_VALUE_FLAGS and SAFE_VALUE.fullmatch(scrub(val)) else "<value>"))
                prev = None
            else:
                out.append(flag)
                prev = flag
        else:
            v = scrub(t)
            out.append(v if prev in SAFE_VALUE_FLAGS and SAFE_VALUE.fullmatch(v) else "<arg>")
            prev = None
    return " ".join(out)


def interesting(procs):
    keep = {p for p, (_, _, a) in procs.items() if CLAUDEISH.search(prog_of(a))}
    kids = defaultdict(list)
    for p, (pp, _, _) in procs.items():
        kids[pp].append(p)
    out = set()
    for p in keep:
        q = p
        while q and q not in out:  # ancestors
            out.add(q)
            q = procs.get(q, (0,))[0]
        todo = [p]
        while todo:  # descendants
            q = todo.pop()
            out.add(q)
            todo += kids.get(q, [])
    return out


HELPER_TYPES = {"renderer", "gpu-process", "utility", "zygote", "broker", "crashpad-handler", "ppapi"}


def helper_type(args):
    """The Electron --type= of a Claude helper process, else None. Only a Claude-ish program with a
    real Chromium type counts, so a tool's `rg --type=py` or a prompt containing "--type=" doesn't."""
    prog, rest = split_prog(args)
    if not CLAUDEISH.search(prog):
        return None
    for t in rest:
        if t.startswith("--type=") and t[7:] in HELPER_TYPES:
            return t[7:]
    return None


def desktop_mains(procs):
    """Desktop main processes: Mac .../Contents/MacOS/Claude; anywhere, a Claude-ish non-helper
    process that has Electron helpers as children."""
    out = set()
    for p, (pp, _, a) in procs.items():
        if helper_type(a) and pp in procs and not helper_type(procs[pp][2]):
            out.add(pp)
        if a.split(" --")[0].endswith("/Contents/MacOS/Claude") and not helper_type(a):
            out.add(p)
    return {p for p in out if CLAUDEISH.search(prog_of(procs[p][2]))}


def owner_label(uid):
    return "<user>" if uid == str(os.getuid()) else ("root" if uid == "0" else "<other>")


def forest(procs, keep, mains):
    kids = defaultdict(list)
    for p, (pp, _, _) in procs.items():
        kids[pp].append(p)
    roots = sorted(p for p in keep if procs[p][0] not in keep)
    lines = [f"{'USER':<8} {'PID':>7} {'PPID':>7}  CMD"]
    branch = "\\_ "

    def rec(p, depth):
        pp, user, args = procs[p]
        u = owner_label(user)
        el = p in mains or bool(helper_type(args))
        lines.append(f"{u:<8} {p:>7} {pp:>7}  {'    ' * depth}{branch if depth else ''}{safe_args(args, el)}")
        for k in sorted(kids.get(p, [])):
            if k in keep:
                rec(k, depth + 1)

    for r in roots:
        rec(r, 0)
    return lines


def section_procs(w, live_rows, outdir):
    procs = proc_table()
    keep = interesting(procs)
    main_pids = desktop_mains(procs)
    lines = forest(procs, keep, main_pids)
    with open(os.path.join(outdir, "ps-tree.txt"), "w") as f:
        f.write("# Claude-related process subtrees (+ ancestors), args scrubbed; other programs show their name only\n")
        f.write("\n".join(lines) + "\n")
    if LINUX:
        rc, out, _ = run(["ps", "-ef", "--forest", "-ww"])
        sel = []
        for line in out.splitlines()[1:]:
            parts = line.split(None, 7)
            if len(parts) == 8 and parts[1].isdigit() and int(parts[1]) in keep:
                m = re.match(r"^([\s|\\_]*)(.*)$", parts[7])
                pid = int(parts[1])
                user = owner_label(procs[pid][1]) if pid in procs else "<other>"
                el = pid in main_pids or bool(helper_type(m.group(2)))
                sel.append(f"{user:<8} {parts[1]:>7} {parts[2]:>7} {parts[4]:>5} {parts[6]:>8} {m.group(1)}{safe_args(m.group(2), el)}")
        with open(os.path.join(outdir, "ps-ef-forest.txt"), "w") as f:
            f.write("# ps -ef --forest -ww, Claude-related lines only, args scrubbed (UID PID PPID STIME TIME CMD)\n")
            f.write("\n".join(sel) + "\n")
    w("## Processes (Mac owner rule: live pid -> ppid chain -> desktop main; --user-data-dir names the data dir)")
    mains = {p: procs[p][2] for p in main_pids}
    w(f"- desktop main processes: {len(mains)}")
    for p, a in sorted(mains.items()):
        m = re.search(r"--user-data-dir=(.+?)(?= --|$)", a)
        exe = ""
        if LINUX:
            try:
                exe = scrub(os.readlink(f"/proc/{p}/exe"))
            except OSError:
                exe = "?"
        w(f"  - pid {p}: exe {exe or scrub(a.split(' --')[0])}; --user-data-dir {scrub(m.group(1)) if m else 'absent'}")
    helpers = Counter(t for t in (helper_type(a) for _, (_, _, a) in procs.items()) if t)
    w(f"- desktop helper processes by --type: {dict(helpers)}")
    w("- owner chains for live sessions (entrypoint x count: programs from the live pid up to the first desktop main or pid 1):")
    chains = Counter()
    for pid, j in live_rows:
        chain, q, seen = [], pid, set()
        while q and q in procs and q not in seen:
            seen.add(q)
            pp, _, a = procs[q]
            name = prog_of(a) if CLAUDEISH.search(prog_of(a)) else "(other)"
            chain.append(f"{scrub(name)}{' [MAIN]' if q in mains else ''}")
            if q in mains:
                break
            q = pp
        chains[(j.get("entrypoint"), " -> ".join(chain))] += 1
    for (ep, chain), n in sorted(chains.items(), key=lambda kv: -kv[1]):
        w(f"  - {ep} x{n}: {chain}")
    w("- full trees: ps-tree.txt" + (", ps-ef-forest.txt" if LINUX else ""))
    w("")


def section_handler(w):
    w("## claude:// handler")
    if not LINUX:
        w("- macOS: LaunchServices; plain links go to whichever Claude process it picks (HISTORY §6)")
        w("")
        return
    for cmd in (["xdg-mime", "query", "default", "x-scheme-handler/claude"], ["gio", "mime", "x-scheme-handler/claude"]):
        rc, out, err = run(cmd)
        w(f"- `{' '.join(cmd)}` -> rc={rc}: {scrub(out.strip() or err.strip()) or '(empty)'}")
    dirs = [os.path.join(HOME, ".local/share/applications"), "/usr/share/applications", "/usr/local/share/applications",
            "/var/lib/snapd/desktop/applications", "/var/lib/flatpak/exports/share/applications",
            os.path.join(HOME, ".local/share/flatpak/exports/share/applications")]
    found = False
    for d in dirs:
        for f in sorted(glob.glob(os.path.join(d, "*.desktop"))):
            try:
                text = open(f, encoding="utf-8", errors="replace").read()
            except OSError:
                continue
            if "x-scheme-handler/claude" in text or re.search(r"^Name=Claude", text, re.M):
                found = True
                w(f"- {scrub(f)}:")
                for line in text.splitlines():
                    if line.split("=", 1)[0] in ("Name", "Exec", "TryExec", "MimeType", "StartupWMClass", "NoDisplay", "Terminal"):
                        w(f"    {scrub(line)}")
    if not found:
        w("- no .desktop file mentions x-scheme-handler/claude or Name=Claude")
    ml = os.path.join(HOME, ".config", "mimeapps.list")
    if os.path.exists(ml):
        hits = [l.strip() for l in open(ml) if "claude" in l.lower()]
        w(f"- ~/.config/mimeapps.list claude lines: {[scrub(h) for h in hits] or 'none'}")
    w("")


# ------------------------------------------------------------------ deep-link test

def deeplink(args, outdir):
    dirs = data_dirs()
    recs = []
    for d in dirs:
        for f in find_records(os.path.join(d, "claude-code-sessions")):
            j = load_json(f)
            if isinstance(j, dict) and j.get("sessionId") and not j.get("isArchived"):
                try:
                    t = float(j.get("lastActivityAt") or 0)
                except (TypeError, ValueError):
                    t = os.path.getmtime(f) * 1000
                recs.append((t, f, j))
    recs.sort(reverse=True)
    target = None
    if args.session:
        target = next(((t, f, j) for t, f, j in recs if j["sessionId"] == args.session), None)
    elif recs:
        print("Recent desktop sessions (titles shown here only, never saved):")
        for i, (_, f, j) in enumerate(recs[:8]):
            print(f"  {i}: {(j.get('title') or '(untitled)')[:70]}")
        pick = input("Which one to open? [0] ").strip() or "0"
        target = recs[int(pick)] if pick.isdigit() and int(pick) < len(recs[:8]) else None
    if not target:
        sys.exit("no desktop session record to open (start one in the Claude desktop app first)")
    _, f, j = target
    sid = j["sessionId"]
    url = DEEP_LINK.format(sid)
    opener = ["xdg-open", url] if LINUX else ["open", url]
    if args.opener == "gio":
        opener = ["gio", "open", url]

    def state():
        """(mains, helpers): desktop main pids, and Claude Electron helper pids."""
        procs = proc_table()
        return desktop_mains(procs), {p for p, (_, _, a) in procs.items() if helper_type(a)}

    def focused():
        jj = load_json(f) or {}
        return jj.get("lastFocusedAt"), os.path.getmtime(f)

    print("\nPut a DIFFERENT session (or another app) in front, then press Enter to send the link.")
    input()
    # Running vs cold, decided now (not before the prompt). Helpers without a main = Claude still
    # shutting down: wait for that to finish rather than mislabel the run.
    before_mains, helpers = state()
    waited = 0
    while not before_mains and helpers and waited < 30:
        if waited == 0:
            print("Claude is still shutting down (helper processes left); waiting up to 30 s ...")
        time.sleep(1)
        waited += 1
        before_mains, helpers = state()
    if before_mains:
        kind = "running"
    elif helpers:
        kind = "unclear"
        print("Helpers still present after 30 s without a main process; recording the run as 'unclear'.")
    else:
        kind = "cold"
    print(f"App state: {kind} ({len(before_mains)} main, {len(helpers)} helper processes). Sending ...")
    lf0, mt0 = focused()
    t0 = time.time()
    # The opener (xdg-open / gio) may start Claude itself; that child must not inherit our pipes
    # (capturing would block until Claude exits) or our process group (Ctrl+C here would kill it).
    try:
        proc = subprocess.Popen(opener, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            rc = proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            rc = "none: opener still running after 20 s (left running)"
    except OSError as e:
        rc = f"none: could not start ({e.__class__.__name__})"
    opener_secs = time.time() - t0
    print(f"opener exit code: {rc} after {opener_secs:.1f} s; watching the record for up to 20 s ...")
    landed = None
    while time.time() - t0 < 20:
        lf1, mt1 = focused()
        if lf1 != lf0:
            landed = time.time() - t0
            break
        time.sleep(1)
    time.sleep(2)
    after_mains, _ = state()
    lf1, mt1 = focused()
    ans = input("Did Claude come to the front showing THAT session? [y/n/other]: ").strip()
    note = input("Anything else you saw (optional, saved as typed): ").strip()
    lines = [
        f"# R2 deep-link test, {dt.datetime.now().strftime('%Y-%m-%d %H:%M')}",
        f"- command: `{' '.join(opener[:-1])} \"{DEEP_LINK.format('<HOST-SESSION-ID>')}\"` "
        f"(<HOST-SESSION-ID> = the record's sessionId, local_<uuid>); run detached (own session, stdio to /dev/null)",
        f"- opener exit code: {rc} after {opener_secs:.1f} s",
        f"- app state before: {kind} ({len(before_mains)} main, {len(helpers)} helpers"
        f"{f', waited {waited} s for shutdown' if waited else ''}); after: {len(after_mains)} main; "
        f"new main processes: {len(after_mains - before_mains)}",
        f"- record lastFocusedAt changed: {lf0 != lf1}"
        f"{f' ({landed:.1f} s after sending)' if landed is not None else ''} (before {'set' if lf0 else 'unset'}); "
        f"record mtime changed: {mt0 != mt1}",
        f"- Arthur: routed to that session? {ans or '(no answer)'}",
        f"- note: {scrub(note) or '-'}",
    ]
    label = args.opener if (LINUX or args.opener == "gio") else "open"
    path = os.path.join(outdir, f"deeplink-{kind}-{label}-{dt.datetime.now().strftime('%Y%m%d-%H%M%S')}.md")
    with open(path, "w") as fh:
        fh.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    print(f"\nsaved {path}")


# ------------------------------------------------------------------ self-check

def self_check(outdir):
    bad = []
    host_forms = [HOST, HOST.replace(USER, "<user>")] if HOST_CHECKED and USER else [HOST if HOST_CHECKED else ""]
    needles = [n for n in (USER, *host_forms, HOME, *EXTRA) if n and len(n) > 2]
    for f in glob.glob(os.path.join(outdir, "*")):
        if not os.path.isfile(f):
            continue
        text = open(f, encoding="utf-8", errors="replace").read()
        for n in needles:
            if n.lower() in text.lower():
                bad.append(f"{os.path.basename(f)}: contains {n!r}")
        for rx, what in ((EMAIL_RX, "an email"), (UUID_RX, "a UUID"), (HEX_RX, "a long hex string"),
                         (re.compile(r"<user>[-_.][A-Za-z0-9]"), "a partly scrubbed name (<user>-..., e.g. a hostname)")):
            if rx.search(text):
                bad.append(f"{os.path.basename(f)}: contains {what}")
    return bad


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", nargs="?", default="collect", choices=["collect", "deeplink"])
    ap.add_argument("--out")
    ap.add_argument("--session", help="deeplink: the record sessionId (local_<uuid>) to open")
    ap.add_argument("--opener", default="xdg", choices=["xdg", "gio"], help="deeplink: xdg-open or gio open")
    ap.add_argument("--scrub", default="", help="extra words to redact, comma-separated (also R2_SCRUB)")
    args = ap.parse_args()
    EXTRA.extend(w.strip() for w in args.scrub.split(",") if len(w.strip()) > 2)
    outdir = args.out or os.path.join(HERE, f"out-{'linux' if LINUX else 'mac'}")
    os.makedirs(outdir, exist_ok=True)

    if args.cmd == "deeplink":
        deeplink(args, outdir)
    else:
        md, keys = [], []
        w = md.append
        w(f"# R2 collection ({'Linux' if LINUX else 'macOS'}), {dt.datetime.now().strftime('%Y-%m-%d %H:%M')}")
        w("")
        section_meta(w)
        dirs = data_dirs()
        records = section_layout(w, keys, dirs)
        by_host = section_records(w, keys, records)
        live_rows = section_live(w, keys, by_host)
        section_transcripts(w, keys, by_host)
        section_procs(w, live_rows, outdir)
        section_handler(w)
        with open(os.path.join(outdir, "summary.md"), "w") as f:
            f.write("\n".join(md) + "\n")
        with open(os.path.join(outdir, "keys.txt"), "w") as f:
            f.write("# JSON key paths: path, value kinds, documents containing it. Values are never saved,\n"
                    "# except str='...' for short enum-like fields (status, kind, entrypoint, ...).\n")
            f.write("\n".join(keys) + "\n")
        print("\n".join(md))
    bad = self_check(outdir)
    print("\n" + "=" * 72)
    if bad:
        print("SELF-CHECK FOUND POSSIBLE LEAKS, fix or delete before committing:")
        for b in bad:
            print("  - " + b)
    else:
        print("Self-check: no username, hostname, home path, email, UUID or long hex string found.")
    print(f"REVIEW every file in {outdir} before committing it. Nothing has been uploaded anywhere.")
    print("=" * 72)


if __name__ == "__main__":
    main()
