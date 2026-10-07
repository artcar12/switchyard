#!/usr/bin/env python3
"""Fake xdg-open for test/fake-linux.sh. Like `gio open` on a cold start, it leaves a long-lived
child (the "app") holding the inherited stdout/stderr, then exits 0. A collector that captures the
opener's output would hang until that child exits. It also bumps the record's lastFocusedAt, as
the real app does when the link lands."""
import glob
import json
import os
import subprocess
import sys
import time

subprocess.Popen(["/bin/sleep", "600"])  # inherits our stdio, like the launched app
sid = sys.argv[1].rsplit("/", 1)[-1]
for f in glob.glob(os.path.expanduser("~/.config/Claude/claude-code-sessions/**/" + sid + ".json"), recursive=True):
    j = json.load(open(f))
    j["lastFocusedAt"] = int(time.time() * 1000)
    json.dump(j, open(f, "w"))
print("fake opener: sent", flush=True)
