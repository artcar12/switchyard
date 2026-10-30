#!/usr/bin/env python3
"""P0 runtime spike harness (SY-44.1): drive stand-in plugins at the engine's cadences and
measure the Deno side.

  python3 -I harness.py --shape A|B [--secs 60] [--settle 10] [--flag]

Shape A: one Deno process per plugin. Shape B: one Deno host, one permission-scoped Worker per
plugin (--flag adds --unstable-worker-options). Three plugins: one Claude-like, two process-list
ones (agy-, opencode-like), over a synthetic tree in work/tree sized like the real data (counts
only were read from the real dirs). Cadence as crates/core/src/constants.rs: live every 500 ms,
index every 2 s, per plugin.

Prints cold start (spawn to every initialize reply), idle CPU of all Deno processes over --secs
(change in ps cputime; 100% = one core), their RSS at the end, the installed app's CPU in the same
window for context, and live/index round-trip latencies.
"""
import argparse, json, os, resource, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
# Outside HERE, which every Deno process may read (it holds the plugin modules).
WORK = os.path.join(tempfile.gettempdir(), "switchyard-p0-work")
TREE = os.path.join(WORK, "tree")
DENO = os.path.join(HERE, "bin", "deno")


def gen_tree():
    if os.path.exists(os.path.join(TREE, ".done")):
        return
    c = os.path.join(TREE, "claude")
    line = json.dumps({"type": "user", "timestamp": "2026-10-01T12:00:00Z", "message": {"content": "x"}})
    for d in range(120):
        p = os.path.join(c, "projects", f"d{d:03}")
        os.makedirs(p, exist_ok=True)
        for s in range(10):
            with open(os.path.join(p, f"s{s:02}.jsonl"), "w") as f:
                f.write((line + "\n") * 3)
    for r in range(5):
        p = os.path.join(c, "records", f"r{r}")
        os.makedirs(p, exist_ok=True)
        for i in range(100):
            with open(os.path.join(p, f"rec{i:03}.json"), "w") as f:
                f.write('{"sessionId":"x"}')
    p = os.path.join(c, "sessions")
    os.makedirs(p, exist_ok=True)
    for i in range(12):
        with open(os.path.join(p, f"{1000 + i}.json"), "w") as f:
            json.dump({"pid": 1000 + i, "sessionId": f"s{i}", "status": "idle"}, f)
    for name, dirs, per in (("agy", 20, 10), ("opencode", 1, 6)):
        for d in range(dirs):
            p = os.path.join(TREE, name, f"d{d:02}")
            os.makedirs(p, exist_ok=True)
            for i in range(per):
                open(os.path.join(p, f"f{i}.bin"), "w").close()
    open(os.path.join(TREE, ".done"), "w").close()


SPECS = [
    {"kind": "claude", "root": os.path.join(TREE, "claude"), "name": "claude"},
    {"kind": "procs", "root": os.path.join(TREE, "agy"), "name": "agy"},
    {"kind": "procs", "root": os.path.join(TREE, "opencode"), "name": "opencode"},
]
PROCS = [{"pid": 100 + i, "name": n} for i, n in enumerate(["agy", "opencode", "zsh", "node"] * 3)]


def cputime(pid):
    """CPU seconds used so far. Linux reads /proc (ps -o time has whole seconds there)."""
    if sys.platform.startswith("linux"):
        try:
            with open(f"/proc/{pid}/stat") as f:
                fields = f.read().rsplit(")", 1)[1].split()
            return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
        except OSError:
            return None
    out = subprocess.run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    if not out:
        return None
    secs = 0.0
    for part in out.split(":"):
        secs = secs * 60 + float(part)
    return secs


def rss_kb(pid):
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return int(out) if out else 0


def app_pid():
    # macOS: the installed bundle's executable; Linux: a process named exactly switchyard-app
    # (not a cargo command line that mentions it).
    argv = ["pgrep", "-f", "Switchyard.app/Contents/MacOS/switchyard-app"] if sys.platform == "darwin" else ["pgrep", "-x", "switchyard-app"]
    out = subprocess.run(argv, capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


ALLOWED = [os.path.realpath(s["root"]) for s in SPECS]


def allowed(path):
    real = os.path.realpath(path)
    return any(real == r or real.startswith(r + os.sep) for r in ALLOWED)


def service(method, params):
    """The host services the plugins call (the Rust host's job; this stand-in is Python)."""
    if method == "fs.list_stat":
        out = []
        for root in params["roots"]:
            if not allowed(root):
                raise PermissionError(root)
            stack = [(root, params.get("depth", 0))]
            while stack:
                d, depth = stack.pop()
                with os.scandir(d) as it:
                    for e in it:
                        if e.is_dir(follow_symlinks=False):
                            if depth > 0:
                                stack.append((e.path, depth - 1))
                        elif e.is_file(follow_symlinks=False):
                            st = e.stat(follow_symlinks=False)
                            out.append([e.path, int(st.st_mtime * 1000), st.st_size])
        return out
    if method == "fs.read_many":
        res = []
        for p in params["paths"]:
            if not allowed(p):
                raise PermissionError(p)
            with open(p, encoding="utf-8") as f:
                res.append(f.read())
        return res
    raise ValueError(f"no host service {method}")


class Chan:
    """One stdio pipe to a Deno process, both ways: our requests go out with ids and their replies
    are matched back; the plugins' host-service requests come in and are answered here."""

    def __init__(self, argv, env):
        self.p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, cwd=HERE)
        self.lock = threading.Lock()
        self.sent = {}
        self.lat = {}
        self.errors = []
        self.got = threading.Condition()
        self.replied = set()
        self.results = {}
        self.services = 0
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.read_err, daemon=True).start()

    def send(self, msg):
        with self.lock:
            self.sent[msg["id"]] = (time.monotonic(), msg["method"])
            self.p.stdin.write((json.dumps(msg) + "\n").encode())
            self.p.stdin.flush()

    def read(self):
        for line in self.p.stdout:
            msg = json.loads(line)
            if "method" in msg:
                self.services += 1
                try:
                    out = {"jsonrpc": "2.0", "id": msg["id"], "result": service(msg["method"], msg["params"])}
                except Exception as e:
                    out = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32002, "message": repr(e)}}
                with self.lock:
                    self.p.stdin.write((json.dumps(out) + "\n").encode())
                    self.p.stdin.flush()
                continue
            t = time.monotonic()
            if "error" in msg:
                self.errors.append(msg["error"]["message"])
            with self.lock:
                sent = self.sent.pop(msg.get("id"), None)
            if sent:
                self.lat.setdefault(sent[1], []).append((t - sent[0]) * 1000)
            with self.got:
                self.results[msg.get("id")] = msg.get("result", msg.get("error"))
                self.replied.add(msg.get("id"))
                self.got.notify_all()

    def read_err(self):
        for line in self.p.stderr:
            self.errors.append(line.decode(errors="replace").strip())

    def wait(self, ids, timeout=30):
        end = time.monotonic() + timeout
        with self.got:
            while not set(ids) <= self.replied:
                left = end - time.monotonic()
                if left <= 0:
                    raise TimeoutError(f"no reply to {set(ids) - self.replied}; errors: {self.errors[-3:]}")
                self.got.wait(left)


def start(shape, flag, env):
    base = [DENO, "run", "--quiet", "--no-prompt", "--no-config"]
    if shape == "A":
        chans = []
        for s in SPECS:
            # Read on its own module folder only: agent data comes through host services.
            chans.append((Chan(base + [f"--allow-read={HERE}", "proc_main.ts", s["kind"], s["root"], s["name"]], env), None))
        return chans
    argv = base + [f"--allow-read={HERE}"] + (["--unstable-worker-options"] if flag else []) + ["host_main.ts", json.dumps(SPECS)]
    ch = Chan(argv, env)
    return [(ch, i) for i in range(len(SPECS))]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--shape", choices=["A", "B"], required=True)
    ap.add_argument("--flag", action="store_true")
    ap.add_argument("--secs", type=float, default=60)
    ap.add_argument("--settle", type=float, default=10)
    ap.add_argument("--cold", action="store_true", help="empty DENO_DIR first (no compile cache)")
    ap.add_argument("--index-every", type=int, default=4, help="index every N live ticks (0: never, as with change notifications)")
    ap.add_argument("--live-only", default="", help="comma list of plugin names that get live calls (default all)")
    ap.add_argument("--probe", action="store_true", help="only run the permission probes")
    a = ap.parse_args()

    gen_tree()
    env = dict(os.environ, DENO_DIR=os.path.join(WORK, "deno_dir"), NO_COLOR="1")
    if a.cold:
        subprocess.run(["rm", "-rf", env["DENO_DIR"]])

    nid = [0]

    def rpc(ch, plugin, method, params=None):
        nid[0] += 1
        msg = {"jsonrpc": "2.0", "id": nid[0], "method": method, "params": params or {}}
        if plugin is not None:
            msg["plugin"] = plugin
        ch.send(msg)
        return nid[0]

    t0 = time.monotonic()
    chans = start(a.shape, a.flag, env)
    waits = {}
    for ch, plugin in chans:
        waits.setdefault(ch, []).append(rpc(ch, plugin, "initialize"))
    for ch, ids in waits.items():
        ch.wait(ids)
    cold_ms = (time.monotonic() - t0) * 1000
    procs = sorted({ch for ch, _ in chans}, key=id)
    pids = [ch.p.pid for ch in procs]

    if a.probe:
        outside = os.path.join(WORK, "outside.txt")
        with open(outside, "w") as f:
            f.write("not the plugin's")
        link = os.path.join(SPECS[0]["root"], "escape-link")
        if not os.path.lexists(link):
            os.symlink(outside, link)
        ch, plugin = chans[0]
        res = {}
        for label, path in (("own root", os.path.join(SPECS[0]["root"], "sessions", "1000.json")),
                            ("other plugin's root", os.path.join(SPECS[1]["root"], "d00", "f0.bin")),
                            ("file outside every root", outside),
                            ("symlink in own root to outside", link),
                            ("/etc/hosts", "/etc/hosts")):
            i = rpc(ch, plugin, "probe", {"path": path})
            ch.wait([i])
            res[label] = ch.results[i]
        print(json.dumps({"shape": a.shape + ("+flag" if a.flag else ""), "probes": res}))
        for c in procs:
            c.p.stdin.close()
            c.p.wait(5)
        return

    stop = threading.Event()
    live_only = set(filter(None, a.live_only.split(",")))

    def drive():
        tick = 0
        nxt = time.monotonic()
        while not stop.is_set():
            for (ch, plugin), spec in zip(chans, SPECS):
                if not live_only or spec["name"] in live_only:
                    rpc(ch, plugin, "live", {"procs": PROCS})
                if a.index_every and tick % a.index_every == 0:
                    rpc(ch, plugin, "index")
            tick += 1
            nxt += 0.5
            stop.wait(max(0, nxt - time.monotonic()))

    th = threading.Thread(target=drive, daemon=True)
    th.start()
    time.sleep(a.settle)
    for ch in procs:
        ch.lat.clear()
        ch.services = 0
    app = app_pid()
    c0 = [cputime(p) for p in pids]
    a0 = cputime(app) if app else None
    me0 = resource.getrusage(resource.RUSAGE_SELF)
    w0 = time.monotonic()
    time.sleep(a.secs)
    wall = time.monotonic() - w0
    c1 = [cputime(p) for p in pids]
    a1 = cputime(app) if app else None
    me1 = resource.getrusage(resource.RUSAGE_SELF)
    rss = sum(rss_kb(p) for p in pids)
    stop.set()
    th.join()

    deno_pct = sum(b - x for x, b in zip(c0, c1)) / wall * 100
    lat = {}
    for ch in procs:
        for m, v in ch.lat.items():
            lat.setdefault(m, []).extend(v)
    errors = [e for ch in procs for e in ch.errors]
    res = {
        "shape": a.shape + ("+flag" if a.flag else ""),
        "index_every": a.index_every,
        "live_only": a.live_only or "all",
        "processes": len(pids),
        "cold_start_ms": round(cold_ms),
        "deno_cpu_pct": round(deno_pct, 2),
        "deno_rss_mb": round(rss / 1024, 1),
        "app_cpu_pct": round((a1 - a0) / wall * 100, 2) if app else None,
        "host_services_per_s": round(sum(ch.services for ch in procs) / wall, 1),
        "host_cpu_pct_python": round(((me1.ru_utime + me1.ru_stime) - (me0.ru_utime + me0.ru_stime)) / wall * 100, 2),
        "window_s": round(wall, 1),
        "load1": round(os.getloadavg()[0], 2),
        "latency_ms": {m: {"n": len(v), "p50": round(sorted(v)[len(v) // 2], 2), "max": round(max(v), 2)} for m, v in lat.items()},
        "errors": errors[:5],
    }
    print(json.dumps(res))
    for ch in procs:
        ch.p.stdin.close()
        ch.p.wait(5)


if __name__ == "__main__":
    main()
