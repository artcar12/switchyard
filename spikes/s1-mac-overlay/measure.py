#!/usr/bin/env python3
"""Spike S1 idle-CPU measurement.

  measure.py skin <djdeck|starship|both|blank> [--still] [--secs 60] [--warmup 15]
      Launches the panel via run.sh, attributes its processes, samples 60 s, quits it.
  measure.py pid <label> <pid> [--secs 60]
  measure.py wait-unlocked [--max 7200]       blocks until the screen is unlocked
      Samples an already-running process (e.g. SessionTiles) without touching it.

Method: CPU% = delta of cumulative CPU time (ps -o time, user+sys, 10 ms resolution) over the wall
time of the window, x100. 100% = one core (Activity Monitor / top convention). Attribution of the
panel's processes: the app pid, plus every com.apple.WebKit.* XPC helper that did not exist before
launch and has the same responsible pid as the app (responsibility_get_pid_responsible_for_pid via
target/tools/respkids). WindowServer is sampled in the same window and reported separately: it
composites everyone's windows, so its number is context, not attribution.
"""
import argparse, os, re, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
RESP = os.path.join(HERE, "target", "tools", "respkids")


def sh(*args):
    return subprocess.run(args, capture_output=True, text=True).stdout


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
    return sh("sysctl", "-n", "vm.loadavg").strip()


def front_app():
    asn = sh("lsappinfo", "front").strip()
    return sh("lsappinfo", "info", "-only", "name", asn).strip() if asn else ""


def require_unlocked():
    # With the screen locked, loginwindow is frontmost, every window is occluded and WebKit pauses
    # (visibility=hidden), so a sample would read ~0 and mean nothing.
    if "loginwindow" in front_app():
        sys.exit("screen is locked (loginwindow is frontmost): not measuring")


def sample(procs, secs):
    """procs: {pid: name}. Returns rows (pid, name, cpu_s, pct) and the wall time."""
    ws = int(sh("pgrep", "-x", "WindowServer").split()[0])
    all_pids = {**procs, ws: "WindowServer (context)"}
    t0 = {p: cputime(p) for p in all_pids}
    w0 = time.monotonic()
    time.sleep(secs)
    t1 = {p: cputime(p) for p in all_pids}
    wall = time.monotonic() - w0
    rows = []
    for p, name in all_pids.items():
        if t0[p] is None or t1[p] is None:
            rows.append((p, name + " (exited!)", float("nan"), float("nan")))
            continue
        d = t1[p] - t0[p]
        rows.append((p, name, d, 100 * d / wall))
    return rows, wall


def report(label, rows, wall, la0, la1, extra=""):
    print(f"\n== {label}: {wall:.1f} s window, loadavg start [{la0}] end [{la1}] {extra}")
    total = 0.0
    for pid, name, d, pct in rows:
        print(f"   {pid:>6}  {name:<40} cpu {d:7.2f} s  {pct:6.2f} %")
        if not name.startswith("WindowServer"):
            total += pct
    print(f"   TOTAL (excl. WindowServer): {total:.2f} %")
    rss = [int(x) for x in sh("ps", "-o", "rss=", "-p", ",".join(str(r[0]) for r in rows if not r[1].startswith("WindowServer"))).split()]
    print(f"   RSS (excl. WindowServer): {sum(rss) / 1024:.0f} MB")
    return total


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("skin"); a.add_argument("skin"); a.add_argument("--still", action="store_true"); a.add_argument("--opts", default="")
    a.add_argument("--secs", type=float, default=60); a.add_argument("--warmup", type=float, default=15)
    b = sub.add_parser("pid"); b.add_argument("label"); b.add_argument("pid", type=int)
    b.add_argument("--secs", type=float, default=60)
    w = sub.add_parser("wait-unlocked"); w.add_argument("--max", type=float, default=7200)
    args = ap.parse_args()

    if args.cmd == "wait-unlocked":
        t = time.monotonic()
        while "loginwindow" in front_app():
            if time.monotonic() - t > args.max:
                sys.exit("still locked")
            time.sleep(30)
        print("unlocked", time.strftime("%H:%M:%S"))
        return
    require_unlocked()
    if args.cmd == "pid":
        la0 = loadavg()
        rows, wall = sample({args.pid: args.label}, args.secs)
        report(args.label, rows, wall, la0, loadavg())
        return

    before = set(webkit_pids())
    env = dict(os.environ, S1_STILL="1" if args.still else "0", S1_OPTS=args.opts)
    subprocess.run([os.path.join(HERE, "run.sh"), args.skin], check=True, env=env)
    app = int(open(os.path.join(HERE, "target", "s1.pid")).read())
    time.sleep(args.warmup)
    new = {p: n for p, n in webkit_pids().items() if p not in before}
    resp = responsible([app, *new])
    procs = {app: "s1-overlay (app)"}
    for p, n in new.items():
        if resp.get(p) == resp.get(app):
            procs[p] = n
        else:
            print(f"   (ignored new WebKit pid {p} {n}: responsible {resp.get(p)} != app's {resp.get(app)})")
    la0 = loadavg()
    rows, wall = sample(procs, args.secs)
    la1 = loadavg()
    log = open(os.path.join(HERE, "target", "s1.log")).read()
    occl = [l for l in log.splitlines() if "occlusionChanged" in l]
    vis = "occlusionVisible=" + (occl[-1].split("occlusionVisible=")[1].split()[0] if occl else "?")
    ui = next((l.split("ui: ", 1)[1].split(" ua=")[0] for l in log.splitlines() if "ui: skin=" in l), "?")
    anim = next((l.split("ui: ", 1)[1] for l in log.splitlines() if "ui: animations" in l), "")
    ui = f"{ui} | {anim}"
    valid = "visibility=visible" in ui and vis == "occlusionVisible=true" and "loginwindow" not in front_app()
    ui = f"{ui} | {'VALID' if valid else 'INVALID: panel was not visible (screen locked or occluded)'}"
    label = f"S1 panel skin={args.skin}{' still' if args.still else ''}{' opts=' + args.opts if args.opts else ''}"
    report(label, rows, wall, la0, la1, f"| {vis} | {ui}")
    subprocess.run([os.path.join(HERE, "run.sh"), "stop"], check=True)
    time.sleep(2)
    left = [p for p in procs if cputime(p) is not None]
    print(f"   after quit, still running: {left or 'none (all attributed helpers exited with the app)'}")


if __name__ == "__main__":
    main()
