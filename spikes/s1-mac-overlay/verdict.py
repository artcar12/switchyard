#!/usr/bin/env python3
"""Judge an S1 panel event log (target/s1.log) for acceptance criterion 1.

FAIL (the panel misbehaved):
  - the app was active in the "after show" or "after 3 s" state (launch stole focus)
  - any "S1 app didBecomeActive" event, or S1 itself became the frontmost app
  - the app was active at a tile click
  - after a Space change: panel occluded (occlusionVisible=false), not on screen in the window
    server's list, covered by another app window, or below the frontmost normal window's layer
  - in the overlap probe (901): an app window covers the panel
CHECK (the test didn't exercise something; redo that step):
  - no tile click made while the app was inactive (if it was already active, the click proves nothing)
  - fewer than 2 Space changes, or none to a full-screen Space
  - overlap probe missing or no app window behind the panel
"""
import re, sys

path = sys.argv[1] if len(sys.argv) > 1 else "target/s1.log"
lines = open(path).read().splitlines()
fails, checks, oks = [], [], []


def kv(line):
    return dict(re.findall(r'(\w+)=("[^"]*"|\S+)', line))


native = [(i, l) for i, l in enumerate(lines) if "appActive=" in l]

# 1. launch
for when in ("after show:", "after 3 s:"):
    st = [l for l in lines if when in l and "appActive=" in l]
    if not st:
        checks.append(f"no '{when}' state line")
    elif kv(st[0]).get("appActive") != "false":
        fails.append(f"app active {when} {st[0].strip()}")
    else:
        oks.append(f"not active {when.rstrip(':')} (frontmost {kv(st[0]).get('frontmost')})")

# 2. activation events
for l in lines:
    if "BAD: app activated" in l or "S1 ITSELF WAS ACTIVATED" in l:
        fails.append("app became active: " + l.strip()[:200])

# 3. clicks
good_clicks = 0
for i, l in enumerate(lines):
    m = re.search(r"click (tile \d+|background): ", l)
    if not m or "appActive=" not in l:
        continue
    prev = [pl for j, pl in native if j < i and not re.search(r"click (tile|background)", pl)]
    before = kv(prev[-1]).get("appActive") if prev else "?"
    now = kv(l)
    print(f"click {m.group(1)}: active before={before} at click={now.get('appActive')} panelKey={now.get('panelKey')} frontmost={now.get('frontmost')}")
    if now.get("appActive") != "false":
        fails.append(f"app active at click on {m.group(1)}")
    elif before == "false" and m.group(1).startswith("tile"):
        good_clicks += 1
if good_clicks:
    oks.append(f"{good_clicks} tile click(s) with the app inactive before and at the click")
else:
    checks.append("no tile click made while another app was active (step 1-2)")

# 4. Space changes
spaces = {}
for l in lines:
    m = re.search(r"space check (\d+) (native|wininfo): (.*)", l)
    if m:
        spaces.setdefault(int(m.group(1)), {})[m.group(2)] = kv(m.group(3))
full = 0
for n, d in sorted(spaces.items()):
    nat, win = d.get("native", {}), d.get("wininfo", {})
    bad = []
    if nat.get("occlusionVisible") != "true": bad.append("occluded")
    if nat.get("panelVisible") != "true": bad.append("not visible")
    if win.get("panelOnscreen") != "1": bad.append("not in window server's on-screen list")
    elif win.get("occluders", "0") != "0": bad.append(f"covered by {win.get('occluders')}")
    elif int(win.get("panelLayer", -1)) < int(win.get("frontNormalLayer", 99)): bad.append("below front window layer")
    fs = win.get("fullscreenFront") == "true"
    full += fs and not bad
    print(f"space check {n}: front={win.get('frontApp')} fullscreen={fs} -> {'FAIL ' + ', '.join(bad) if bad else 'ok'}")
    if bad:
        fails.append(f"space check {n}: {', '.join(bad)}")
if len(spaces) >= 2:
    oks.append(f"{len(spaces)} Space changes, panel on screen and on top after each" if not any("space check" in f for f in fails) else f"{len(spaces)} Space changes")
else:
    checks.append(f"only {len(spaces)} Space change(s) logged (step 4 needs at least 2)")
if full:
    oks.append(f"panel on top over a full-screen app ({full} check(s))")
else:
    checks.append("no Space change into a full-screen app (step 5)")

# 5. overlap probe
ov = [kv(l.split("wininfo: ", 1)[1]) for l in lines if "probe 901 wininfo:" in l]
if not ov:
    checks.append("overlap probe (step 3) not recorded")
elif ov[0].get("occluders", "0") != "0":
    fails.append(f"overlap probe: panel covered by {ov[0].get('occluders')}")
elif ov[0].get("underlaps", "0") == "0":
    checks.append("overlap probe: no app window behind the panel (drag one over it in step 3)")
else:
    oks.append(f"overlap probe: panel above {ov[0].get('underlaps')}")

keys = [l for l in lines if "ui: keydown" in l]
became_key = any("panel didBecomeKey" in l for l in lines)
print(f"info: panel became key at some point: {became_key}; key presses reaching the page: {len(keys)}")
for o in oks: print("ok:", o)
for c in checks: print("CHECK:", c)
for f in fails: print("FAIL:", f)
print("VERDICT:", "FAIL" if fails else ("INCOMPLETE (see CHECK lines)" if checks else "PASS"))
sys.exit(1 if fails else (2 if checks else 0))
