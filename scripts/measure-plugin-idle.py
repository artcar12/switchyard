#!/usr/bin/env python3
"""The P2 idle budget (SY-44.3, spec §12): per-process CPU of the real engine and its Deno host over
60 s, with the test plugin loaded and with none, in interleaved rounds. Run with `python3 -I`.
`--shadow` (SY-44.4) measures the agy plugin running as the app's continuous shadow instead of the
test plugin; `--plugin-alone` (SY-44.10) the agy plugin as the engine's agy provider, no Rust agy
reader (the P6 projection). `--together` runs each round's cases at the same time instead of one
after the other, so both see the same changes in the agent data (an active session's writes move
the engine's own figure by more than the plugin does). `--against <bin>` (SY-44.11) runs another
build's cases beside these, all at the same time (`--together` implied), labelled before (that
build) and after (`--bin`). `--only <id>` (SY-44.5) picks the first-party plugin: with `--shadow`
the one shadow to run (default: every one, as the app does), with `--plugin-alone` the ones to run
alone, comma separated (default: agy; SY-44.12: `claude_code,agy,opencode`).

    cargo build --release --locked -p switchyard-core --example plugin_idle
    python3 -I scripts/measure-plugin-idle.py [--shadow | --plugin-alone] [--only <id>] [--together] [--rounds 3]
        [--settle 15] [--window 60] [--bin <plugin_idle>] [--against <earlier plugin_idle>]

CPU% = change in user+sys time over the window / wall time x 100 (100% = one core), per process
(`ps` on macOS, `/proc/<pid>/stat` ticks on Linux, where ps TIME is whole seconds), so machine load barely moves it. RSS is one sample at the window's end. Prints figures
only: the engine reads this machine's agent data, which never leaves it.
"""
import argparse
import os
import signal
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, "target", "release", "examples", "plugin_idle")


def cputime(t):
    # ps TIME: [[dd-]hh:]mm:ss.ss
    days, _, t = t.rpartition("-")
    parts = [float(p) for p in t.split(":")]
    secs = 0.0
    for p in parts:
        secs = secs * 60 + p
    return secs + (int(days) * 86400 if days else 0)


def proc_cputime(pid):
    # Linux: utime + stime from /proc/<pid>/stat, in clock ticks (ps TIME is whole seconds there).
    with open(f"/proc/{pid}/stat") as f:
        rest = f.read().rpartition(")")[2].split()  # after the comm field; rest[0] is the state
    return (int(rest[11]) + int(rest[12])) / os.sysconf("SC_CLK_TCK")


def table():
    out = subprocess.run(["ps", "-axo", "pid=,ppid=,time=,rss=,comm="], capture_output=True, text=True).stdout
    rows = {}
    for line in out.splitlines():
        f = line.split(None, 4)
        if len(f) == 5:
            pid, cpu = int(f[0]), cputime(f[2])
            if sys.platform.startswith("linux"):
                try:
                    cpu = proc_cputime(pid)
                except (OSError, ValueError, IndexError):
                    continue  # exited since ps ran
            rows[pid] = (int(f[1]), cpu, int(f[3]), os.path.basename(f[4]))
    return rows


def tree(root):
    """The engine and its descendants: {pid: (cpu s, rss kB, name)}."""
    rows = table()
    keep = {root}
    grew = True
    while grew:
        grew = False
        for pid, (ppid, *_r) in rows.items():
            if ppid in keep and pid not in keep:
                keep.add(pid)
                grew = True
    return {p: rows[p][1:] for p in keep if p in rows}


def run(cmds, settle, window):
    """Run each (binary, flag) once, all at the same time; their figures in the same order."""
    ps = [subprocess.Popen([b] + (f.split() if f else []), stdout=subprocess.DEVNULL,
                           stderr=subprocess.PIPE, text=True) for b, f in cmds]
    try:
        time.sleep(settle)
        for p in ps:
            if p.poll() is not None:
                raise SystemExit(f"plugin_idle exited: {p.stderr.read()}")
        a, t0 = [tree(p.pid) for p in ps], time.monotonic()
        time.sleep(window)
        b, t1 = [tree(p.pid) for p in ps], time.monotonic()
        for p in ps:
            if p.poll() is not None:
                raise SystemExit(f"plugin_idle exited during the window: {p.stderr.read()}")
    finally:
        for p in ps:
            p.send_signal(signal.SIGTERM)
        for p in ps:
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()
    wall = t1 - t0
    out = []
    for p, before, after in zip(ps, a, b):
        res = {"engine": 0.0, "deno": 0.0, "engine_rss": 0, "deno_rss": 0}
        for pid, (cpu, rss, name) in after.items():
            k = "engine" if pid == p.pid else "deno"
            res[k] += (cpu - before.get(pid, (0.0,))[0]) / wall * 100
            res[k + "_rss"] += rss
        out.append(res)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--settle", type=float, default=15)
    ap.add_argument("--window", type=float, default=60)
    ap.add_argument("--shadow", action="store_true")
    ap.add_argument("--plugin-alone", action="store_true")
    ap.add_argument("--together", action="store_true")
    ap.add_argument("--only", help="the first-party plugin to run (with --shadow or --plugin-alone)")
    ap.add_argument("--bin", default=BIN, help="another build of plugin_idle (an earlier commit's)")
    ap.add_argument("--against", help="an earlier build, run beside --bin in the same window")
    o = ap.parse_args()
    if o.shadow and o.plugin_alone:
        raise SystemExit("--shadow and --plugin-alone measure different things: one at a time")
    if o.only and not (o.shadow or o.plugin_alone):
        raise SystemExit("--only goes with --shadow or --plugin-alone")
    if not os.access(o.bin, os.X_OK):
        raise SystemExit(f"build it first: cargo build --release --locked -p switchyard-core --example plugin_idle")
    if o.against and not os.access(o.against, os.X_OK):
        raise SystemExit(f"--against {o.against}: not an executable")
    builds = [("before", o.against), ("after", o.bin)] if o.against else [("", o.bin)]
    print(f"load average at start: {' '.join(f'{x:.2f}' for x in os.getloadavg())}")
    print(f"{'case':<18} round  engine %  deno %  total %  engine RSS MB  deno RSS MB")
    for r in range(1, o.rounds + 1):
        only = f" --only {o.only}" if o.only else ""
        first = ((f"{o.only or 'all'} shadow", "--shadow" + only) if o.shadow
                 else (f"{o.only or 'agy'} alone", "--plugin-alone" + only) if o.plugin_alone
                 else ("sy_test", None))
        cases = [(f"{case}, {label}" if label else case, (b, f))
                 for case, f in (first, ("no plugin", "--no-plugin")) for label, b in builds]
        if o.together or o.against:
            results = run([c for _, c in cases], o.settle, o.window)
        else:
            results = [run([c], o.settle, o.window)[0] for _, c in cases]
        for (case, _), x in zip(cases, results):
            print(
                f"{case:<18} {r:>5}  {x['engine']:>8.2f}  {x['deno']:>6.2f}  {x['engine'] + x['deno']:>7.2f}"
                f"  {x['engine_rss'] / 1024:>13.1f}  {x['deno_rss'] / 1024:>11.1f}",
                flush=True,
            )
    print(f"load average at end: {' '.join(f'{x:.2f}' for x in os.getloadavg())}")


if __name__ == "__main__":
    main()
