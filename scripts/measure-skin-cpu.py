#!/usr/bin/env python3
"""Idle CPU of the panel per skin, on the Mac (SY-30..34 AC4; the method of SY-14's note).

  python3 -I scripts/measure-skin-cpu.py APP [--skins dj_deck,classic,...] [--settle 20] [--secs 60]

APP is a release bundle built with the dev identifier, so its data dir is the dev build's and the
installed app's settings are never touched:
  npm run tauri -- build --bundles app --config app/tauri.dev.conf.json
  → target/release/bundle/macos/Switchyard Dev.app

Per skin: quit the bundle if it runs, write the skin (animations on, the other settings as stored)
into the dev build's settings table, launch it with `open -g -n`, wait --settle seconds, then take
the change in cumulative CPU time (ps -o time) over --secs of the app plus every WebKit helper whose
responsible pid is the app's (spikes/s1-mac-overlay/target/tools/respkids; `./run.sh build` there
makes it). 100% = one core. WindowServer is shown for context, never in the total. Prints one line
per skin with the load average, and the number of live sessions (tiles) when the CLI is built.

Caveat (as SY-14): a background launch may leave the panel occluded, which lets WebKit throttle its
animations; the run says whether the screen was locked, but not whether the panel was covered.
"""
import argparse, os, re, sqlite3, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RESP = os.path.join(ROOT, "spikes", "s1-mac-overlay", "target", "tools", "respkids")
DATA = os.path.expanduser("~/Library/Application Support/com.artcar12.switchyard.dev")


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


def app_pid(app):
    exe = os.path.join(app, "Contents", "MacOS")
    for line in sh("ps", "-axo", "pid=,command=").splitlines():
        pid, _, cmd = line.strip().partition(" ")
        if cmd.startswith(exe):
            return int(pid)
    return None


def helpers(pid):
    cands = []
    for line in sh("ps", "-axo", "pid=,command=").splitlines():
        p, _, cmd = line.strip().partition(" ")
        if "XPCServices/com.apple.WebKit." in cmd:
            cands.append(p)
    if not cands:
        return {}
    out = sh(RESP, "-q", *cands)
    names = {}
    for a, b in re.findall(r"(\d+) -> (-?\d+)", out):
        if int(b) == pid:
            names[int(a)] = "WebKit helper"
    return names


def quit_app(app):
    pid = app_pid(app)
    if pid:
        os.kill(pid, 15)
        for _ in range(50):
            if not app_pid(app):
                break
            time.sleep(0.2)


def set_skin(skin):
    db = os.path.join(DATA, "switchyard.db")
    if not os.path.exists(db):
        return False
    con = sqlite3.connect(db)
    with con:
        for k, v in (("skin", f'"{skin}"'), ("animations", "true")):
            con.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)", (k, v))
    con.close()
    return True


def live_tiles():
    cli = os.path.join(ROOT, "target", "release", "switchyard")
    if not os.access(cli, os.X_OK):
        return "?"
    try:
        import json
        rows = json.loads(sh(cli, "--once", "--json"))
        rows = rows.get("live", rows) if isinstance(rows, dict) else rows
        return str(len(rows))
    except Exception:
        return "?"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("app")
    ap.add_argument("--skins", default="dj_deck,classic,cyberpunk,medieval_hall,reactor,retro_arcade")
    ap.add_argument("--settle", type=float, default=20)
    ap.add_argument("--secs", type=float, default=60)
    a = ap.parse_args()
    a.app = os.path.abspath(a.app)
    if not os.access(RESP, os.X_OK):
        sys.exit(f"missing {RESP}: run spikes/s1-mac-overlay/run.sh build first")
    if not os.path.exists(os.path.join(DATA, "switchyard.db")):
        # First launch makes the dev data dir and its store.
        subprocess.run(["open", "-g", "-n", a.app])
        time.sleep(a.settle)
    ws = int(sh("pgrep", "-x", "WindowServer").split()[0])
    for skin in a.skins.split(","):
        quit_app(a.app)
        if not set_skin(skin):
            sys.exit("the dev build's store isn't there")
        subprocess.run(["open", "-g", "-n", a.app])
        time.sleep(a.settle)
        pid = app_pid(a.app)
        if not pid:
            print(f"{skin}: the app didn't start")
            continue
        procs = {pid: "app", **helpers(pid)}
        t0 = {p: cputime(p) for p in [*procs, ws]}
        w0 = time.monotonic()
        time.sleep(a.secs)
        t1 = {p: cputime(p) for p in [*procs, ws]}
        wall = time.monotonic() - w0
        pct = lambda p: (t1[p] - t0[p]) / wall * 100 if t0[p] is not None and t1[p] is not None else float("nan")
        total = sum(pct(p) for p in procs)
        locked = "loginwindow" in sh("lsappinfo", "info", "-only", "name", sh("lsappinfo", "front").strip())
        load = " ".join(sh("sysctl", "-n", "vm.loadavg").strip(" {}\n").split())
        print(f"{skin}: {total:.2f}% of one core (app {pct(pid):.2f}%, {len(procs) - 1} WebKit helpers),"
              f" WindowServer {pct(ws):.1f}%, live {live_tiles()}, load {load}{', SCREEN LOCKED' if locked else ''}",
              flush=True)
    quit_app(a.app)


if __name__ == "__main__":
    main()
