"""Builds a FAKE Claude desktop install for test/fake-linux.sh (run as the test user in a container)."""
import json
import os
import subprocess
import time
import uuid

H = os.path.expanduser("~")
PY = "/usr/bin/python3"
acct, org, host, cli = (str(uuid.uuid4()) for _ in range(4))
rec_dir = f"{H}/.config/Claude/claude-code-sessions/{acct}/{org}"
os.makedirs(rec_dir)
os.makedirs(f"{H}/.claude/sessions")
cwd = f"{H}/Projects/secret-client-repo"
slug = cwd.replace("/", "-")
os.makedirs(f"{H}/.claude/projects/{slug}")
with open(f"{H}/.claude/projects/{slug}/{cli}.jsonl", "w") as f:
    f.write(json.dumps({"type": "user", "cwd": cwd, "timestamp": "2026-10-07T10:00:00Z",
                        "message": {"role": "user", "content": "PRIVATE PROMPT TEXT"}}) + "\n")
json.dump({"sessionId": f"local_{host}", "cliSessionId": cli, "cwd": cwd, "originCwd": cwd, "title": "PRIVATE TITLE",
           "isArchived": False, "lastActivityAt": 1791100000000, "lastFocusedAt": 1791100000000,
           "email": "someone@example.com", "accountUuid": acct}, open(f"{rec_dir}/local_{host}.json", "w"))
# A record one folder deeper than the Mac layout (discovery must not assume <acct>/<org>/).
os.makedirs(f"{rec_dir}/extra-level")
json.dump({"sessionId": f"local_{uuid.uuid4()}", "cliSessionId": str(uuid.uuid4()), "title": "PRIVATE DEEP TITLE",
           "isArchived": True}, open(f"{rec_dir}/extra-level/local_deep.json", "w"))
json.dump({"mcpServers": {"client-crm": {"command": "x", "env": {"API_TOKEN": "abc"}}}},
          open(f"{H}/.config/Claude/claude_desktop_config.json", "w"))
# Chromium's dangling singleton symlinks (crashed collect.py once).
os.symlink("tester-host-12345", f"{H}/.config/Claude/SingletonLock")
os.symlink("/tmp/nonexistent-cookie", f"{H}/.config/Claude/SingletonCookie")
os.makedirs(f"{H}/.local/share/applications")
open(f"{H}/.local/share/applications/claude-desktop.desktop", "w").write(
    "[Desktop Entry]\nName=Claude\nExec=/opt/Claude/claude %u\nMimeType=x-scheme-handler/claude;\nStartupWMClass=Claude\n")

open("/tmp/sleeper.py", "w").write("import time\ntime.sleep(600)\n")
# The CLI runs a tool whose args contain --type= (must not make the CLI look like an Electron main).
open("/tmp/cli.py", "w").write(
    "import subprocess, time\n"
    f"subprocess.Popen(['/usr/bin/rg', '/tmp/sleeper.py', '--type=py', 'acme-secret-pattern'], executable='{PY}')\n"
    "time.sleep(600)\n")
open("/tmp/main.py", "w").write(
    "import subprocess, time\n"
    f"subprocess.Popen(['/opt/Claude/claude', '/tmp/sleeper.py', '--type=renderer'], executable='{PY}')\n"
    f"cli = subprocess.Popen(['{H}/.local/bin/claude', '/tmp/cli.py', '--output-format', 'stream-json', '-acme-billing-prod', 'fix', 'my', 'secret', 'bug'], executable='{PY}')\n"
    "time.sleep(600)\n")
main = subprocess.Popen(["/opt/Claude/claude", "/tmp/main.py", "--user-data-dir=" + H + "/.config/Claude"], executable=PY)
time.sleep(2)
out = subprocess.run(["ps", "-o", "pid=,args=", "--ppid", str(main.pid)], capture_output=True, text=True).stdout
cli_pid = int([l for l in out.splitlines() if ".local/bin/claude" in l][0].split()[0])
lstart = subprocess.run(["ps", "-o", "lstart=", "-p", str(cli_pid)], capture_output=True, text=True,
                        env={"LC_ALL": "C"}).stdout
t = time.mktime(time.strptime(" ".join(lstart.split()), "%a %b %d %H:%M:%S %Y"))
json.dump({"pid": cli_pid, "sessionId": cli, "cwd": cwd, "startedAt": 1791100000000,
           "procStart": time.asctime(time.gmtime(t)), "kind": "interactive", "entrypoint": "claude-desktop",
           "hostSessionId": f"local_{host}", "status": "idle", "statusUpdatedAt": 1791100000000},
          open(f"{H}/.claude/sessions/{cli_pid}.json", "w"))
open(f"{H}/.claude/sessions/{cli_pid}.{os.urandom(32).hex()}.key", "w").write("SECRET")
print("fake install ready")
