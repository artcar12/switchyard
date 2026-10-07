#!/usr/bin/env python3
"""CPU of the S3 app and every process under it (WebKitWebProcess, WebKitNetworkProcess, any
bwrap/xdg-dbus-proxy in between) over a window, from /proc (Linux only).

  scripts/cpu60.py [--label NAME] [--seconds 60] [--name s3-linux] [--pid PID]

Samples once a second, so helpers that start or exit mid-window are counted for the time they were
seen (a helper that starts mid-window counts from its own start). Prints and saves
results/cpu-<label>-<time>.txt. CPU % is of one core (100 = one core busy), as top shows it; the
"of machine" figure divides by the core count. Nothing leaves the machine.
"""
import argparse
import os
import sys
import time

TCK = os.sysconf("SC_CLK_TCK")
HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def stat(pid):
    """(comm, ppid, utime+stime ticks, starttime ticks) or None."""
    try:
        with open(f"/proc/{pid}/stat") as f:
            s = f.read()
    except OSError:
        return None
    comm = s[s.index("(") + 1 : s.rindex(")")]
    rest = s[s.rindex(")") + 2 :].split()
    # rest[0] is field 3 (state); utime=14, stime=15, starttime=22
    return comm, int(rest[1]), int(rest[11]) + int(rest[12]), int(rest[19])


def table():
    out = {}
    for d in os.listdir("/proc"):
        if d.isdigit():
            st = stat(int(d))
            if st:
                out[int(d)] = st
    return out


def tree(root, procs):
    kids = {}
    for pid, (_, ppid, _, _) in procs.items():
        kids.setdefault(ppid, []).append(pid)
    out, todo = set(), [root]
    while todo:
        p = todo.pop()
        if p in out:
            continue
        out.add(p)
        todo += kids.get(p, [])
    return out


def find_root(name):
    """Newest process whose comm is name (comm is clipped to 15 chars)."""
    best = None
    for pid, (comm, _, _, start) in table().items():
        if comm == name[:15] and (best is None or start > best[1]):
            best = (pid, start)
    return best[0] if best else None


def cmdline(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            a = f.read().split(b"\0")[0].decode(errors="replace")
        return os.path.basename(a) or "?"
    except OSError:
        return "?"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--label", default="run")
    ap.add_argument("--seconds", type=int, default=60)
    ap.add_argument("--name", default="s3-linux")
    ap.add_argument("--pid", type=int)
    a = ap.parse_args()
    if not os.path.isdir("/proc/self"):
        sys.exit("needs Linux /proc")
    root = a.pid or find_root(a.name)
    if not root:
        sys.exit(f"no running process named {a.name}; start it with scripts/run.sh first")

    with open("/proc/uptime") as f:
        boot_ticks0 = float(f.read().split()[0]) * TCK
    first, last, names = {}, {}, {}
    t_start = time.monotonic()
    print(f"measuring pid {root} and its descendants for {a.seconds} s; keep the windows visible and don't touch anything")
    while True:
        procs = table()
        if root not in procs:
            sys.exit("the app exited during the measurement")
        for pid in tree(root, procs):
            comm, _, ticks, start = procs[pid]
            key = (pid, start)
            if key not in first:
                # Started after the window opened: count from its own start (0 ticks).
                first[key] = 0 if start > boot_ticks0 else ticks
            last[key] = ticks
            names[key] = f"{comm} ({cmdline(pid)})"
        el = time.monotonic() - t_start
        if el >= a.seconds:
            break
        time.sleep(min(1.0, a.seconds - el))
    secs = time.monotonic() - t_start

    rows = sorted(((last[k] - first[k]) / TCK / secs * 100, k) for k in last)
    rows.reverse()
    total = sum(r[0] for r in rows)
    cores = os.cpu_count() or 1
    with open("/proc/loadavg") as f:
        load = f.read().split()[:3]
    lines = [
        f"# S3 CPU, label={a.label}, {time.strftime('%Y-%m-%d %H:%M:%S')}, window {secs:.1f} s, root pid {root}",
        f"# session={os.environ.get('XDG_SESSION_TYPE', '?')} GDK_BACKEND={os.environ.get('GDK_BACKEND', '<unset>')} cores={cores} loadavg={' '.join(load)}",
        "# " + " ".join(f"{k}={os.environ.get(k, '<unset>')}" for k in ("WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE")),
        f"{'cpu%':>7}  {'pid':>7}  process",
    ]
    lines += [f"{pct:7.2f}  {k[0]:>7}  {names[k]}" for pct, k in rows]
    lines += [f"TOTAL {total:.2f}% of one core ({total / cores:.2f}% of the machine, {cores} cores)"]
    counted = {k[0] for k in last}
    stray = [f"{pid} {comm}" for pid, (comm, _, _, _) in table().items()
             if comm.startswith("WebKit") and pid not in counted]
    if stray:
        lines += ["# WebKit processes NOT under the app (not counted; other apps, or a re-parented helper):"]
        lines += ["#   " + s for s in stray]
    text = "\n".join(lines)
    print(text)
    os.makedirs(os.path.join(HERE, "results"), exist_ok=True)
    path = os.path.join(HERE, "results", f"cpu-{a.label}-{time.strftime('%Y%m%d-%H%M%S')}.txt")
    with open(path, "w") as f:
        f.write(text + "\n")
    print(f"saved {path}")


if __name__ == "__main__":
    main()
