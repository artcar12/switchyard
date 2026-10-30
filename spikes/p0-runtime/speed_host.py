#!/usr/bin/env python3
"""Stand-in host for speed_host.ts: answers each request from the corpus over the pipe.

  python3 -I speed_host.py CORPUS_HOME json|bin naive|skip

Every reply is read and encoded before Deno starts, so the timed part on this side is only pipe
writes: the measured time is Deno's, not this stand-in's (a Rust host would encode faster than
Python's json.dumps). Samples the Deno process's RSS every 200 ms and adds the peak to Deno's
JSON line.
"""
import json, os, subprocess, sys, threading

HERE = os.path.dirname(os.path.abspath(__file__))


def rss_mb(pid):
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return int(out) / 1024 if out else 0


def main():
    home, wire, mode = sys.argv[1:4]
    d = os.path.join(home, ".claude", "projects", "-corpus")
    files = sorted(os.path.join(d, f) for f in os.listdir(d))
    data = []
    for path in files:
        with open(path, "rb") as f:
            data.append(f.read())
    with open(files[7], "rb") as f:
        f.seek(max(0, len(data[7]) - 256 * 1024))
        tail = f.read()
    if wire == "json":
        replies = [json.dumps({"result": b.decode()}, ensure_ascii=False).encode()[1:] for b in data]
    else:
        replies = [b"" for _ in data]
    env = dict(os.environ, NO_COLOR="1")
    p = subprocess.Popen(
        [os.path.join(HERE, "bin", "deno"), "run", "--quiet", "--no-prompt", "--no-config",
         "--unstable-worker-options", f"--allow-read={HERE}", "speed_host.ts", wire, mode, str(len(files))],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=HERE, env=env)
    peak = [0.0]
    stop = threading.Event()

    def sample():
        while not stop.wait(0.2):
            peak[0] = max(peak[0], rss_mb(p.pid))

    threading.Thread(target=sample, daemon=True).start()
    lock = threading.Lock()
    for req in p.stdout:
        m = json.loads(req)
        if m.get("end"):
            break
        i = m["id"]
        with lock:
            if "ping" in m:
                p.stdin.write(b'{"id":%d,"pong":true}\n' % i)
            elif "prose" in m:
                p.stdin.write(b'{"id":%d,"len":%d}\n' % (i, len(tail)) + tail)
            elif wire == "bin":
                b = data[m["file"]]
                p.stdin.write(b'{"id":%d,"len":%d}\n' % (i, len(b)) + b)
            else:
                p.stdin.write(b'{"id":%d,' % i + replies[m["file"]] + b"\n")
            p.stdin.flush()
    p.stdin.close()
    err = p.stderr.read().decode(errors="replace")
    p.wait()
    stop.set()
    try:
        res = json.loads(err.strip().splitlines()[-1])
        res["peak_rss_mb"] = round(peak[0])
        print(json.dumps(res))
    except (ValueError, IndexError):
        print(err, file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
