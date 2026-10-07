#!/bin/bash
# S2 consent run for Arthur. Walks through: signed build A (first prompt), build B (rebuild, same identity),
# `tauri dev` (unsigned), and the fallback (only if needed). Everything goes to results/run-<time>/:
# results.jsonl (app output + your answers) and the screenshots. See ARTHUR.md.
# FORCE_FALLBACK=1 runs the fallback step even if A and B passed.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.nvm/versions/node/v24.15.0/bin:$PATH"
AS="$HOME/Library/Application Support"
WORK_DIR="$AS/Claude"; PERS_DIR="$AS/Claude-personal"
APP_A="$HERE/out/A/Switchyard S2.app"; APP_B="$HERE/out/B/Switchyard S2.app"
RES="$HERE/results/run-$(date +%Y%m%d-%H%M%S)"; mkdir -p "$RES"
LOG="$RES/results.jsonl"
SHOTS="$(defaults read com.apple.screencapture location 2>/dev/null || echo "$HOME/Desktop")"; SHOTS="${SHOTS/#\~/$HOME}"

b=$'\e[1m'; n=$'\e[0m'
say()  { printf '\n%s\n' "$*"; }
step() { printf '\n%s== %s ==%s\n' "$b" "$*" "$n"; }
note() { python3 -c 'import json,sys,time; print(json.dumps({"t":int(time.time()*1000),"op":"note","key":sys.argv[1],"value":sys.argv[2]}))' "$1" "$2" >> "$LOG"; }
ask()  { local a; read -r -p "$2 " a || exit 1; note "$1" "$a"; REPLY="$a"; }
yn()   { local a; while true; do read -r -p "$2 [y/n] " a || exit 1; case "$a" in y|n) break;; esac; done; note "$1" "$a"; REPLY="$a"; }
run_app() { open -n -W "$1" --args --s2 --log "$LOG" "${@:2}"; }   # launched by launchd: its own responsible process
last() { python3 - "$LOG" "$1" <<'PY'
import json,sys
rows=[json.loads(l) for l in open(sys.argv[1])]
hits=[x for x in rows if x["op"]==sys.argv[2]]
if not hits: sys.exit(print("   (no result logged: did the app start?)"))
r=hits[-1]["result"]
j=r.get("json") or {}
print(f'   exit {r.get("exit")}  {r.get("elapsedMs")} ms  instance={j.get("instance")} pid={j.get("pid")} launched={j.get("launched")}  {j.get("error") or ""}')
PY
}
probe_line() { python3 - "$LOG" <<'PY'
import json,sys
rows=[json.loads(l) for l in open(sys.argv[1])]
p=[x for x in rows if x["op"]=="probe"][-1]
i=[x for x in rows if x["op"]=="info"][-1]["result"]
print(f'   build {p["build"]}: responsible process {i.get("responsibleExe")}')
for t in p["result"]["targets"]: print(f'   consent for Claude pid {t["claudePid"]}: {t["status"]} = {t["meaning"]}')
PY
}
shot() {   # $1 marker file, $2 name: copy screenshots taken since the marker
    sleep 6  # the floating thumbnail delays the file
    local f i=0
    while IFS= read -r f; do i=$((i+1)); cp "$f" "$RES/$2-$i.png"; echo "   saved $RES/$2-$i.png"; done \
        < <(find "$SHOTS" -maxdepth 1 -newer "$1" -name '*.png' 2>/dev/null)
    [ "$i" -gt 0 ] || echo "   (no new screenshot found in $SHOTS)"
    note "screenshots-$2" "$i"
}
dialog_help() {
    say "${b}If a dialog appears${n} (\"... wants access to control ...\"):"
    say "  1. Screenshot it: press ${b}Cmd-Shift-4${n}, then ${b}Space${n}, then click the dialog."
    say "  2. Then click ${b}$1${n}."
}

[ -d "$APP_A" ] && [ -d "$APP_B" ] || { echo "No signed builds here: running ./build-all.sh (about 20 min)."; ./build-all.sh || exit 1; }
note env "$(sw_vers -productVersion) TERM_PROGRAM=${TERM_PROGRAM:-} __CFBundleIdentifier=${__CFBundleIdentifier:-}"
note dr-A "$(codesign -d -r- "$APP_A" 2>&1 | grep designated) cdhash $(codesign -dvvv "$APP_A" 2>&1 | sed -n 's/^CDHash=//p')"
note dr-B "$(codesign -d -r- "$APP_B" 2>&1 | grep designated) cdhash $(codesign -dvvv "$APP_B" 2>&1 | sed -n 's/^CDHash=//p')"

step "1/6 Both Claude instances"
while true; do
    w=$(ps -axo args= | grep -cE -e "MacOS/Claude --user-data-dir=$WORK_DIR( |\$)")
    p=$(ps -axo args= | grep -cE -e "MacOS/Claude --user-data-dir=$PERS_DIR( |\$)")
    [ "$w" -ge 1 ] && [ "$p" -ge 1 ] && break
    say "Not both running (Work: $w, Personal: $p). Open ${b}~/Applications/Claude Work${n} and ${b}~/Applications/Claude Personal${n}, then press Enter."
    read -r _ || exit 1
done
note claude-mains "work=$w personal=$p"; echo "   both running"

step "2/6 Throwaway sessions"
snap() { find "$WORK_DIR/claude-code-sessions" "$PERS_DIR/claude-code-sessions" -name 'local_*.json' 2>/dev/null | sort; }
snap > "$RES/.before"
say "In ${b}Claude Work${n}: Code tab > New session > type ${b}s2 throwaway work${n} > Enter. Wait for the reply."
say "In ${b}Claude Personal${n}: Code tab > New session > type ${b}s2 throwaway personal${n} > Enter. Wait for the reply."
say "Then in ${b}each${n} window click some ${b}other${n} session, so you can see the open switch back."
read -r -p "Press Enter when done. " _ || exit 1
snap > "$RES/.after"
pick() { comm -13 "$RES/.before" "$RES/.after" | grep "/$1/claude-code-sessions/" | tail -1 | xargs -I{} basename {} .json; }
W="$(pick Claude)"; P="$(pick Claude-personal)"
if [ -z "$W" ] || [ -z "$P" ]; then
    say "Couldn't find both new sessions (work='$W' personal='$P'). Paste the ids if you know them (local_...),"
    [ -n "$W" ] || { read -r -p "work hostSessionId: " W; }
    [ -n "$P" ] || { read -r -p "personal hostSessionId: " P; }
fi
note sessions "work=$W personal=$P"; echo "   work=$W  personal=$P"

step "3/6 Build A: first open (expect ONE prompt naming Switchyard S2)"
run_app "$APP_A" info probe resolve "$W" resolve "$P"
probe_line
dialog_help "Allow (it may say OK)"
say "Opening the ${b}work${n} throwaway now..."
touch "$RES/.m3"; run_app "$APP_A" open "$W"; last open
shot "$RES/.m3" prompt-A-work
yn A-work-dialog "Did a dialog appear?"
if [ "$REPLY" = y ]; then
    ask A-work-dialog-app "Which app did it say wants access (exact name)?"
    ask A-work-dialog-text "Type the dialog text if the screenshot failed (else Enter):"
fi
yn A-work-routed "Did ${b}Claude Work${n} come to the front showing 's2 throwaway work'?"
say "Opening the ${b}personal${n} throwaway now..."
touch "$RES/.m3b"; run_app "$APP_A" open "$P" probe; last open; probe_line
shot "$RES/.m3b" prompt-A-personal
yn A-personal-dialog "Did a dialog appear this time?"
yn A-personal-routed "Did ${b}Claude Personal${n} come to the front showing 's2 throwaway personal'?"

step "4/6 Build B: rebuilt, same identity (expect NO prompt)"
say "Click another session in each Claude window again, then press Enter."; read -r _ || exit 1
dialog_help "Allow"
touch "$RES/.m4"; run_app "$APP_B" info probe open "$W"; probe_line; last open
yn B-work-routed "Did Claude Work come to the front showing 's2 throwaway work'?"
run_app "$APP_B" open "$P"; last open
yn B-personal-routed "Did Claude Personal come to the front showing 's2 throwaway personal'?"
shot "$RES/.m4" prompt-B
yn B-dialog "Did ANY dialog appear during build B?"
B_DIALOG="$REPLY"

step "5/6 tauri dev (unsigned, run from this terminal)"
say "Click another session in Claude Work, then press Enter. (First run compiles for a minute.)"; read -r _ || exit 1
dialog_help "Don't Allow if it names your terminal app, Allow if it names Switchyard S2"
touch "$RES/.m5"
S2_ARGS="info probe open $W" S2_LOG="$LOG" npm run tauri -- dev --no-watch >"$RES/tauri-dev.log" 2>&1
last open; probe_line
shot "$RES/.m5" prompt-dev
yn dev-dialog "Did a dialog appear?"
if [ "$REPLY" = y ]; then ask dev-dialog-app "Which app did it name (exact)?"; ask dev-clicked "Which button did you click?"; fi
yn dev-routed "Did Claude Work come to the front showing 's2 throwaway work'?"

step "6/6 Fallback (spawn without CLAUDE_OPEN_DISCLAIMED: claude-open asks for itself)"
A_APP_NAME="$(grep '"key": "A-work-dialog-app"' "$LOG" | tail -1)"
if [ "${FORCE_FALLBACK:-0}" = 1 ] || [ "$B_DIALOG" = y ] || ! grep -q '"key": "A-work-dialog", "value": "y"' "$LOG" || ! echo "$A_APP_NAME" | grep -qi switchyard; then
    say "Needed (or forced). Click another session in each Claude window, then press Enter."; read -r _ || exit 1
    dialog_help "Allow"
    touch "$RES/.m6"; run_app "$APP_A" open-fallback "$W"; last open-fallback
    shot "$RES/.m6" prompt-fallback
    yn fb-dialog "Did a dialog appear?"
    [ "$REPLY" = y ] && ask fb-dialog-app "Which app did it name (exact)?"
    yn fb-work-routed "Did Claude Work come to the front showing 's2 throwaway work'?"
    run_app "$APP_B" open-fallback "$P"; last open-fallback
    yn fb-personal-routed "Did Claude Personal come to the front (no dialog this time)?"
else
    say "Not needed: A prompted once naming Switchyard and B didn't prompt."; note fallback skipped
fi

step "Done"
say "Results: $RES"
say "Tell the agent: ${b}S2 run done${n}. You can archive the two throwaway sessions now."
say "(The spike left entries under System Settings > Privacy & Security > Automation; remove them there if you like.)"
