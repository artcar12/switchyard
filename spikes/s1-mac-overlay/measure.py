#!/usr/bin/env python3
"""Spike S1 idle-CPU measurement.

  measure.py skin <djdeck|starship|both|blank> [--still] [--opts nochase|steps] [--reps 3] [--secs 60] [--warmup 15]
      Per rep: launch the panel (run.sh, `open -n -g`), attribute its processes, probe, sample, probe
      mid-window, sample, probe, quit. Prints each rep and the median with the min-max range.
  measure.py pid <label> <pid> [--reps 3] [--secs 60]
      Samples an already-running process (the SessionTiles baseline) without touching it.
  measure.py wait-unlocked [--max 7200]       blocks until the screen is unlocked

CPU% = change in cumulative CPU time (ps -o time: user+sys, 10 ms resolution) over the window's wall
time x 100; 100% = one core (Activity Monitor / top convention).

Attribution: the app is launched by LaunchServices, so it is its own responsible process; its processes
are the app pid plus every com.apple.WebKit.* XPC helper whose responsible pid is the app's pid
(responsibility_get_pid_responsible_for_pid, target/tools/respkids). WindowServer is sampled in the same
window and reported separately, never in the total: it composites every app's windows, and Core
Animation's render work for the panel lands there too.

Validity gate (any failure marks the rep, and the row, INVALID; exit code 3): probes at the start of the
window, mid-window and at the end, each requiring
  - the screen is not locked (loginwindow not frontmost),
  - native: panel visible and occlusionVisible=true,
  - window server: panel on screen and no app window in front of it overlapping it,
  - page: visibility=visible and, for animated modes, every animation running and its currentTime
    advancing > 0.9 s per 1 s (still/blank modes: zero animations expected).
The probes cost a few ms of CPU each; the mid-window one falls inside the sample.
"""
import argparse, os, re, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(HERE, "target", "tools")
RESP, WININFO = os.path.join(TOOLS, "respkids"), os.path.join(TOOLS, "wininfo")
LOG, PIDFILE, CTL = (os.path.join(HERE, "target", f) for f in ("s1.log", "s1.pid", "s1.ctl"))


def sh(*args):
    return subprocess.run(args, capture_output=True, text=True).stdout


def need_tools():
    for t in (RESP, WININFO):
        if not os.access(t, os.X_OK):
            sys.exit(f"missing {t}: run ./run.sh build first")


def cputime(pid):
    out = sh("ps", "-o", "time=", "-p", str(pid)).strip()
    if not out:
        return None
    secs = 0.0
    for part in out.split(":"):
        secs = secs * 60 + float(part)
    return secs


def webkit_pids():
    pids = {}
    for line in sh("ps", "-axo", "pid=,command=").splitlines():
        pid, _, cmd = line.strip().partition(" ")
        if "/WebKit.framework/" in cmd and "XPCServices/com.apple.WebKit." in cmd and "CoreSimulator" not in cmd:
            pids[int(pid)] = cmd.rsplit("/", 1)[-1]
    return pids


def responsible(pids):
    out = sh(RESP, "-q", *map(str, pids))
    return {int(a): int(b) for a, b in re.findall(r"(\d+) -> (-?\d+)", out)}


def loadavg():
    return " ".join(sh("sysctl", "-n", "vm.loadavg").strip(" {}\n").split())


def front_app():
    asn = sh("lsappinfo", "front").strip()
    return sh("lsappinfo", "info", "-only", "name", asn).strip() if asn else ""


def locked():
    # With the screen locked, loginwindow is frontmost, every window is occluded and WebKit pauses
    # (visibility=hidden): a sample would read ~0 and mean nothing.
    return "loginwindow" in front_app()


def kv(s):
    return dict(re.findall(r'(\w+)=("[^"]*"|\S+)', s))


def send_probe(n):
    fd = os.open(CTL, os.O_WRONLY | os.O_NONBLOCK)
    os.write(fd, f"probe {n}\n".encode())
    os.close(fd)


def read_probe(n, animated, timeout=4.0):
    """Waits for the three probe lines; returns (dict, [failure reasons])."""
    t = time.monotonic()
    got = {}
    while time.monotonic() - t < timeout:
        for l in open(LOG).read().splitlines():
            m = re.search(rf"probe {n} (native|wininfo|ui): (.*)", l)
            if m:
                got[m.group(1)] = kv(m.group(2))
        if len(got) == 3:
            break
        time.sleep(0.2)
    bad = [f"probe {n}: no {k} line" for k in ("native", "wininfo", "ui") if k not in got]
    nat, win, ui = got.get("native", {}), got.get("wininfo", {}), got.get("ui", {})
    if nat and (nat.get("panelVisible") != "true" or nat.get("occlusionVisible") != "true"):
        bad.append(f"probe {n}: panel not visible/occluded ({nat.get('occlusionVisible')})")
    if win and (win.get("panelOnscreen") != "1" or win.get("occluders", "0") != "0"):
        bad.append(f"probe {n}: window server: onscreen={win.get('panelOnscreen')} occluders={win.get('occluders')}")
    if ui:
        a, r, adv = (int(ui.get(k, -1)) for k in ("animations", "running", "advanced"))
        if ui.get("visibility") != "visible":
            bad.append(f"probe {n}: page visibility={ui.get('visibility')}")
        if animated and not (a > 0 and r == a and adv == a):
            bad.append(f"probe {n}: animations={a} running={r} advanced={adv}")
        if not animated and a != 0:
            bad.append(f"probe {n}: expected no animations, found {a}")
    return got, bad


def sample(procs, secs, mid=None):
    """procs: {pid: name}. Samples cumulative CPU over `secs`; calls mid() halfway. Returns rows, wall."""
    ws = int(sh("pgrep", "-x", "WindowServer").split()[0])
    all_pids = {**procs, ws: "WindowServer (context, not in total)"}
    t0 = {p: cputime(p) for p in all_pids}
    w0 = time.monotonic()
    time.sleep(secs / 2)
    if mid:
        mid()
    time.sleep(max(0.0, secs - (time.monotonic() - w0)))
    t1 = {p: cputime(p) for p in all_pids}
    wall = time.monotonic() - w0
    rows = []
    for p, name in all_pids.items():
        if t0[p] is None or t1[p] is None:
            rows.append((p, name + " (exited!)", float("nan"), float("nan")))
        else:
            rows.append((p, name, t1[p] - t0[p], 100 * (t1[p] - t0[p]) / wall))
    return rows, wall


def print_rows(rows):
    total = ws = 0.0
    for pid, name, d, pct in rows:
        print(f"     {pid:>6}  {name:<44} cpu {d:7.2f} s  {pct:6.2f} %")
        if name.startswith("WindowServer"):
            ws = pct
        else:
            total += pct
    print(f"     TOTAL (excl. WindowServer): {total:.2f} %   WindowServer: {ws:.2f} %")
    return total, ws


def summary(label, reps):
    ok = all(r["valid"] for r in reps)
    def stat(k):
        v = [r[k] for r in reps]
        return f"median {statistics.median(v):.2f} % (min {min(v):.2f}, max {max(v):.2f})"
    print(f"== SUMMARY {label}: n={len(reps)} total {stat('total')}; WindowServer {stat('ws')}; "
          f"loadavg per rep {[r['load'] for r in reps]} -> {'VALID' if ok else 'INVALID'}")
    return ok


def run_skin(args):
    animated = not args.still and args.skin != "blank"
    label = f"S1 panel skin={args.skin}{' still' if args.still else ''}{' opts=' + args.opts if args.opts else ''}"
    reps = []
    for rep in range(1, args.reps + 1):
        if locked():
            sys.exit("screen is locked (loginwindow is frontmost): not measuring")
        before = set(webkit_pids())
        env = dict(os.environ, S1_STILL="1" if args.still else "0", S1_OPTS=args.opts, S1_AUTOSAVE="0")
        subprocess.run([os.path.join(HERE, "run.sh"), args.skin], check=True, env=env, stdout=subprocess.DEVNULL)
        app = int(open(PIDFILE).read())
        time.sleep(args.warmup)
        new = {p: n for p, n in webkit_pids().items() if p not in before}
        resp = responsible([app, *new])
        procs = {app: "s1-overlay (app)"}
        notes = []
        if resp.get(app) != app:
            notes.append(f"app's responsible pid is {resp.get(app)}, not itself")
        for p, n in new.items():
            if resp.get(p) == app:
                procs[p] = n
            else:
                notes.append(f"ignored new {n} pid {p} (responsible {resp.get(p)})")
        bad = []
        lock_seen = []
        def probe(n):
            lock_seen.append(locked())
            send_probe(n)
        probe(1)
        _, b = read_probe(1, animated); bad += b
        la0 = loadavg()
        rows, wall = sample(procs, args.secs, mid=lambda: probe(2))
        la1 = loadavg()
        _, b = read_probe(2, animated); bad += b
        probe(3)
        _, b = read_probe(3, animated); bad += b
        if any(lock_seen):
            bad.append("screen locked at a probe")
        subprocess.run([os.path.join(HERE, "run.sh"), "stop"], check=True, stdout=subprocess.DEVNULL)
        time.sleep(2)
        left = [p for p in procs if cputime(p) is not None]
        print(f"\n-- {label} rep {rep}/{args.reps}: {wall:.1f} s, loadavg start [{la0}] end [{la1}]"
              f"{' | ' + '; '.join(notes) if notes else ''}")
        total, ws = print_rows(rows)
        print(f"     after quit still running: {left or 'none'} | {'VALID' if not bad else 'INVALID: ' + '; '.join(bad)}")
        reps.append({"total": total, "ws": ws, "load": la0, "valid": not bad})
    return summary(label, reps)


def run_pid(args):
    reps = []
    for rep in range(1, args.reps + 1):
        bad = []
        def check(tag):
            if locked():
                bad.append(f"{tag}: screen locked")
            w = kv(sh(WININFO, "--check", str(args.pid)))
            if w.get("panelOnscreen") != "1" or w.get("occluders", "0") != "0":
                bad.append(f"{tag}: window server onscreen={w.get('panelOnscreen')} occluders={w.get('occluders')}")
        check("start")
        la0 = loadavg()
        rows, wall = sample({args.pid: args.label}, args.secs, mid=lambda: check("mid"))
        check("end")
        print(f"\n-- {args.label} rep {rep}/{args.reps}: {wall:.1f} s, loadavg start [{la0}] end [{loadavg()}]")
        total, ws = print_rows(rows)
        print(f"     {'VALID' if not bad else 'INVALID: ' + '; '.join(bad)} (its animations can't be probed from outside)")
        reps.append({"total": total, "ws": ws, "load": la0, "valid": not bad})
    return summary(args.label, reps)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("skin"); a.add_argument("skin"); a.add_argument("--still", action="store_true")
    a.add_argument("--opts", default=""); a.add_argument("--reps", type=int, default=int(os.environ.get("S1_REPS", 3)))
    a.add_argument("--secs", type=float, default=60); a.add_argument("--warmup", type=float, default=15)
    b = sub.add_parser("pid"); b.add_argument("label"); b.add_argument("pid", type=int)
    b.add_argument("--reps", type=int, default=int(os.environ.get("S1_REPS", 3))); b.add_argument("--secs", type=float, default=60)
    w = sub.add_parser("wait-unlocked"); w.add_argument("--max", type=float, default=7200)
    args = ap.parse_args()

    if args.cmd == "wait-unlocked":
        t = time.monotonic()
        while locked():
            if time.monotonic() - t > args.max:
                sys.exit("still locked")
            time.sleep(30)
        print("unlocked", time.strftime("%H:%M:%S"))
        return
    need_tools()
    if locked():
        sys.exit("screen is locked (loginwindow is frontmost): not measuring")
    ok = run_pid(args) if args.cmd == "pid" else run_skin(args)
    sys.exit(0 if ok else 3)


if __name__ == "__main__":
    main()
