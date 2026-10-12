#!/bin/bash
# S2 consent run for Arthur (see ARTHUR.md). Steps: signed build A (first prompt), build B (rebuild, same
# identity), `tauri dev` (unsigned), fallback (only if needed). Each open runs in the background, so a dialog can
# be screenshotted and its wording typed in while it's still on screen. Everything goes to
# results/run-<time>/results.jsonl: app rows tagged by build and step, plus your answers as notes.
# FORCE_FALLBACK=1 runs the fallback even if not needed.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.nvm/versions/node/v24.15.0/bin:$PATH"
AS="$HOME/Library/Application Support"
WORK_DIR="$AS/Claude"; PERS_DIR="$AS/Claude-personal"
APP_A="$HERE/out/A/Switchyard S2.app"; APP_B="$HERE/out/B/Switchyard S2.app"

case "${__CFBundleIdentifier:-}" in com.anthropic.*)
    echo "This terminal runs inside Claude (${__CFBundleIdentifier}). Run it from Terminal.app instead (see ARTHUR.md)."
    exit 1;; esac

RES="$HERE/results/run-$(date +%Y%m%d-%H%M%S)"; mkdir -p "$RES"
LOG="$RES/results.jsonl"; touch "$LOG"
b=$'\e[1m'; n=$'\e[0m'
say()  { printf '%s\n' "$*"; }
step() { printf '\n%s== %s ==%s\n' "$b" "$*" "$n"; }
note() { python3 -c 'import json,sys,time; print(json.dumps({"t":int(time.time()*1000),"op":"note","key":sys.argv[1],"value":sys.argv[2]}))' "$1" "$2" >> "$LOG"; }
ask()  { local a; read -r -p "$2 " a || exit 1; note "$1" "$a"; REPLY="$a"; }
choose() { local a; while true; do read -r -p "$2 [$3] " a || exit 1; case "/$3/" in */"$a"/*) [ -n "$a" ] && break;; esac; done; note "$1" "$a"; REPLY="$a"; }
yn()   { choose "$1" "$2" "y/n"; }
pause() { read -r -p "$1 " _ || exit 1; }
has()  { grep "\"step\":\"$1\"" "$LOG" | grep -q "\"op\":\"$2\""; }   # app row for this step + op exists
# row STEP OP python-expr [arg]: evaluates expr on this step's last row for op (r = result, j = claude-open
# json, p = processes, sys.argv[5] = arg, dd(x) = a data dir as a full path). Unparsable lines are skipped.
row()  { python3 - "$LOG" "$@" <<'PY'
import json,os,sys
# The probe labels a Claude started without --user-data-dir "(default) Claude"; that is the default dir.
def dd(x): return os.path.expanduser("~/Library/Application Support/Claude") if x=="(default) Claude" else x.rstrip("/")
rows=[]
for l in open(sys.argv[1]):
    try: x=json.loads(l)
    except Exception: continue
    if x.get("step")==sys.argv[2] and x.get("op")==sys.argv[3]: rows.append(x)
if not rows: sys.exit(1)
hits=rows; r=rows[-1]["result"]; j=r.get("json") or {}; p=r.get("processes") or {}
print(eval(sys.argv[4]))
PY
}
# Pre-open consent status for the Claude main process of data dir $2 ("none" if the probe didn't see one).
probe_status() { row "$1" probe '([t["status"] for t in r["targets"] if dd(t["dataDir"])==dd(sys.argv[5])] or ["none"])[0]' "$2" 2>/dev/null; }
probe_pid()    { row "$1" probe '([t["claudePid"] for t in r["targets"] if dd(t["dataDir"])==dd(sys.argv[5])] or ["none"])[0]' "$2" 2>/dev/null; }
# Running Claude main processes for data dir $1, matched the way the probe matches them (no --user-data-dir =
# the default dir, which is Work's).
instances() { ps -axo args= | python3 -c '
import os,sys
want=sys.argv[1].rstrip("/"); exe="/Claude.app/Contents/MacOS/Claude"; n=0
for l in sys.stdin:
    i=l.find(exe)
    if i<0: continue
    rest=l[i+len(exe):].rstrip("\n")
    if rest and not rest.startswith(" "): continue
    d=rest.split("--user-data-dir=",1)[1].split(" --")[0].strip() if "--user-data-dir=" in rest else os.path.expanduser("~/Library/Application Support/Claude")
    n+=d.rstrip("/")==want
print(n)' "$1"; }
title() { python3 -c 'import json,glob,sys; f=glob.glob(sys.argv[1]+"/claude-code-sessions/*/*/"+sys.argv[2]+".json"); print(json.load(open(f[0])).get("title","?") if f else "(no record)")' "$1" "$2"; }

kill_bg() {   # $1 step, $2 launcher pid: stop what this step started
    pkill -f -- "--step $1 " 2>/dev/null
    case "$1" in dev*) pkill -f "$HERE/src-tauri/target/debug/switchyard-s2" 2>/dev/null;; esac
    pkill -P "$2" 2>/dev/null; kill "$2" 2>/dev/null; wait "$2" 2>/dev/null
}
SHOWN_HELP=0
dialog_help() {
    printf %s "$RES" | pbcopy   # the results folder path, for the Save dialog
    if [ $SHOWN_HELP = 0 ]; then
        say "   ${b}If a dialog appears, don't click it yet.${n} First:"
        say "     1. Press ${b}Cmd-Shift-3${n} (whole screen). It opens in Preview: press ${b}Cmd-S${n}, then ${b}Cmd-Shift-G${n},"
        say "        ${b}Cmd-V${n} (the results folder is on your clipboard), ${b}Enter${n}, ${b}Save${n}."
        say "     2. Come back here: the script asks you to type the dialog's text."
        say "     3. Only then click the button the script names."
        SHOWN_HELP=1
    else
        say "   (If a dialog appears: don't click yet. Cmd-Shift-3, save it as before, type it here, then click.)"
    fi
}

# consent_open STEP OP ID DATA_DIR WINDOW BUTTON PROBE_LABEL LAUNCHER...
# Runs `info probe OP ID` in the background and walks through any dialog.
consent_open() {
    local st="$1" op="$2" id="$3" dir="$4" win="$5" button="$6" plabel="$7"; shift 7
    local want; want="$(basename "$dir")"
    REPLY=""
    touch "$RES/.m-$st"
    dialog_help
    "$@" "$st" "info probe $op $id" &
    local pid=$! t=0
    while ! has "$st" probe; do
        if ! kill -0 "$pid" 2>/dev/null; then
            wait "$pid"; say "   ${b}FAILED${n}: the $st app didn't start (exit $?)."; note "$st-failed" "no probe row"; return 1
        fi
        sleep 0.5; t=$((t+1))
        [ $t -lt 600 ] || { kill_bg "$st" "$pid"; say "   ${b}FAILED${n}: no start after 5 min."; note "$st-failed" timeout; return 1; }
    done
    local pre; pre="$(probe_status "$st" "$dir")"; note "$st-preprobe" "$pre"
    say "   build $(row "$st" info 'hits[-1]["build"]'); responsible process $(row "$st" info 'r.get("responsibleExe")')"
    say "   $plabel before the open: $pre"
    t=0; while ! has "$st" "$op" && [ $t -lt 4 ]; do sleep 0.25; t=$((t+1)); done
    local dialog=n
    if has "$st" "$op" && [ "$(row "$st" "$op" 'r.get("elapsedMs") or 0')" -lt 1000 ]; then
        note "$st-dialog" "none (open finished in under 1 s)"
    else
        while ! has "$st" "$op" && kill -0 "$pid" 2>/dev/null; do
            yn "$st-dialog" "   The open is waiting. Is a dialog showing now? (n = not yet)"
            [ "$REPLY" = y ] && { dialog=y; break; }
            sleep 2
        done
        if [ $dialog = n ]; then
            yn "$st-dialog-missed" "   Did a dialog appear (and get answered) before you saw this question?"
            [ "$REPLY" = y ] && dialog=memory
        fi
        if [ $dialog != n ]; then
            [ $dialog = memory ] && say "   Type it from memory (logged as such):" || say "   Type it exactly (spelling, quotes, punctuation):"
            ask "$st-dialog-title"   "   1. the bold first line:"
            ask "$st-dialog-body"    "   2. the smaller text under it (all of it, one line):"
            ask "$st-dialog-buttons" "   3. the button labels, left to right:"
            note "$st-dialog-source" "$dialog"
            [ $dialog = y ] && say "   Now click ${b}$button${n} on the dialog."
        fi
    fi
    wait "$pid"; local rc=$?
    note "$st-launcher-exit" "$rc"
    local shots; shots=$(find "$RES" -maxdepth 1 -name '*.png' -newer "$RES/.m-$st" | wc -l | tr -d ' ')
    note "$st-screenshots" "$shots"; [ $dialog = y ] && [ "$shots" = 0 ] && say "   (no screenshot saved in the results folder; the typed text will do)"
    if ! has "$st" "$op"; then say "   ${b}FAILED${n}: no result from the $st open (launcher exit $rc)."; note "$st-failed" "no $op row"; return 1; fi
    local code got gpid launched ppid
    code="$(row "$st" "$op" 'r.get("exit")')"; got="$(row "$st" "$op" 'j.get("instance")')"
    gpid="$(row "$st" "$op" 'j.get("pid")')"; launched="$(row "$st" "$op" 'j.get("launched")')"; ppid="$(probe_pid "$st" "$dir")"
    say "   result: exit $code, $(row "$st" "$op" 'r.get("elapsedMs")') ms, instance $got, pid $gpid, launched $launched $(row "$st" "$op" 'j.get("error") or ""')"
    if [ "$code" != 0 ]; then note "$st-routing" "not delivered: exit $code"
    elif [ "$got" = "$want" ] && [ "$gpid" = "$ppid" ] && [ "$launched" = False ]; then note "$st-routing" "ok $got pid $gpid"
    else say "   ${b}routing check failed: expected $want pid $ppid launched False, got $got pid $gpid launched $launched${n}"; note "$st-routing" "MISMATCH want=$want/$ppid got=$got/$gpid launched=$launched"; fi
    [ "$op" = open-fallback ] && say "   disclaim re-spawn seen: $(row "$st" "$op" 'p.get("disclaimRespawnSeen")')"
    if [ "$code" = 0 ]; then
        choose "$st-visible" "   In ${b}$win${n}: is the throwaway showing? f = showing and window in front, s = showing but not in front, n = not showing" "f/s/n"
    fi
    return 0
}
run_bundle() { local app="$1" st="$2"; open -n -W "$app" --args --s2 --log "$LOG" --step "$st" $3; }
run_dev()    { S2_BUILD_TAG=dev S2_STEP="$1" S2_ARGS="$2" S2_LOG="$LOG" npm run tauri -- dev --no-watch >>"$RES/tauri-dev.log" 2>&1; }
switch_away() { pause "Click any ${b}other${n} session in $1 (not the throwaway), then click back here and press Enter."; }

[ -d "$APP_A" ] && [ -d "$APP_B" ] || { say "No signed builds here: running ./build-all.sh (about 20 min)."; ./build-all.sh || exit 1; }
note env "macOS $(sw_vers -productVersion) TERM_PROGRAM=${TERM_PROGRAM:-} __CFBundleIdentifier=${__CFBundleIdentifier:-}"
for T in A B; do
    app="$HERE/out/$T/Switchyard S2.app"
    note "sig-$T" "$(codesign -d -r- "$app" 2>&1 | grep designated) cdhash $(codesign -dvvv "$app" 2>&1 | sed -n 's/^CDHash=//p') sidecar: $(codesign -dvvv "$app/Contents/MacOS/claude-open" 2>&1 | grep -E '^(Identifier|CodeDirectory|CDHash)' | tr '\n' ' ')"
done

step "1/6 Both Claude instances"
while true; do
    w=$(instances "$WORK_DIR"); p=$(instances "$PERS_DIR")
    [ "$w" -ge 1 ] && [ "$p" -ge 1 ] && break
    say "Not both running (Work: $w, Personal: $p). Open ${b}~/Applications/Claude Work${n} and ${b}~/Applications/Claude Personal${n}, then press Enter."
    pause ""
done
say "   both running"

step "2/6 Throwaway sessions"
snap() { find "$WORK_DIR/claude-code-sessions" "$PERS_DIR/claude-code-sessions" -name 'local_*.json' 2>/dev/null | sort; }
snap > "$RES/.before"
say "In ${b}Claude Work${n}: Code tab > New session > type ${b}s2 throwaway work${n} > Enter. Wait for the reply."
say "In ${b}Claude Personal${n}: Code tab > New session > type ${b}s2 throwaway personal${n} > Enter. Wait for the reply."
say "Then, in ${b}each${n} window, click any ${b}other${n} session, so the throwaway is no longer showing."
pause "Click back here and press Enter."
snap > "$RES/.after"
pick() { comm -13 "$RES/.before" "$RES/.after" | grep "/$1/claude-code-sessions/" | tail -1 | xargs -I{} basename {} .json; }
W="$(pick Claude)"; P="$(pick Claude-personal)"
while true; do
    [ -n "$W" ] || read -r -p "No new work session found. Paste its id (local_...): " W || exit 1
    [ -n "$P" ] || read -r -p "No new personal session found. Paste its id (local_...): " P || exit 1
    run_bundle "$APP_A" A-resolve "info probe resolve $W resolve $P"
    rw="$(python3 - "$LOG" "$W" "$P" <<'PY'
import json,sys
rows=[]
for l in open(sys.argv[1]):
    try: x=json.loads(l)
    except Exception: continue
    if x.get("step")=="A-resolve" and x.get("op")=="resolve": rows.append(x)
for sid in sys.argv[2:]:
    m=[x["result"] for x in rows if sid in x["result"].get("argv",[])]
    j=(m[-1].get("json") or {}) if m else {}
    print(f'{sid} -> instance={j.get("instance")} pid={j.get("pid")} sessionPid={j.get("sessionPid")} {j.get("error") or ""}')
PY
)"
    say "   work:     $(title "$WORK_DIR" "$W")"; say "   personal: $(title "$PERS_DIR" "$P")"; say "$rw" | sed 's/^/   /'
    yn sessions-confirmed "Are these the two throwaways you just made (work -> Claude, personal -> Claude-personal, both with a pid)?"
    [ "$REPLY" = y ] && break
    W=""; P=""
done
note sessions "work=$W personal=$P"

LABEL_APP="consent state for Switchyard S2 (the process macOS will ask about)"
step "3/6 Build A: first open (expect ONE dialog, naming Switchyard S2)"
say "Opening the ${b}work${n} throwaway with build A."
consent_open A-work open "$W" "$WORK_DIR" "Claude Work" "Allow (may say OK)" "$LABEL_APP" run_bundle "$APP_A"
say "Opening the ${b}personal${n} throwaway with build A (expect no dialog)."
consent_open A-personal open "$P" "$PERS_DIR" "Claude Personal" "Allow" "$LABEL_APP" run_bundle "$APP_A"

step "4/6 Build B: rebuilt, same identity (expect NO dialog)"
switch_away "each Claude window"
consent_open B-work open "$W" "$WORK_DIR" "Claude Work" "Allow" "$LABEL_APP" run_bundle "$APP_B"
consent_open B-personal open "$P" "$PERS_DIR" "Claude Personal" "Allow" "$LABEL_APP" run_bundle "$APP_B"

step "5/6 tauri dev (unsigned, from this terminal)"
say "Compiling and checking who macOS would ask (no open yet; the first time takes a minute or two)..."
run_dev dev-pre "info probe"; rc=$?; note dev-pre-exit "$rc"
if [ $rc = 0 ] && has dev-pre probe; then
    say "   responsible process: $(row dev-pre info 'r.get("responsibleExe")')"
    s="$(probe_status dev-pre "$WORK_DIR")"; note dev-pre-probe "$s"
    case "$s" in
        0)     say "   Already allowed for that process: no dialog expected.";;
        -1744) say "   Not decided yet for that process: expect a dialog naming it.";;
        -1743) say "   Already ${b}denied${n} for that process: the open will fail (exit 4) without a dialog.";;
        none)  say "   ${b}The probe saw no Claude Work process.${n} Is it still running?";;
        *)     say "   Unexpected probe status $s.";;
    esac
    switch_away "Claude Work"
    consent_open dev open "$W" "$WORK_DIR" "Claude Work" \
        "Allow ONLY if it names Switchyard S2 or switchyard-s2; for anything else (your terminal, node, sh, ...) click Don't Allow" \
        "consent state for the process above" run_dev
else
    say "   ${b}FAILED${n}: tauri dev didn't run (exit $rc). Last lines of $RES/tauri-dev.log:"; tail -5 "$RES/tauri-dev.log"
    note dev-failed "exit $rc: $(tail -3 "$RES/tauri-dev.log")"
fi

step "6/6 Fallback (sidecar without CLAUDE_OPEN_DISCLAIMED: claude-open asks for itself)"
pre_a="$(grep '"key": "A-work-preprobe"' "$LOG" | tail -1 | sed 's/.*"value": "\(.*\)"}/\1/')"
named="$(grep '"key": "A-work-dialog-title"' "$LOG" | tail -1)"
a_dialog=n; grep -q '"key": "A-work-dialog", "value": "y"' "$LOG" && a_dialog=y
grep -q '"key": "A-work-dialog-missed", "value": "y"' "$LOG" && a_dialog=y
need=n; why=""
if [ "$pre_a" = -1744 ]; then
    [ $a_dialog = n ] && { need=y; why="A asked nothing although consent was undecided"; }
    [ $a_dialog = y ] && ! echo "$named" | grep -qi switchyard && { need=y; why="A's dialog didn't name Switchyard"; }
else
    say "   (A's first open isn't evidence either way: consent for Switchyard S2 was already '$pre_a' before it.)"
fi
grep -qE '"key": "B-[a-z]+-dialog(-missed)?", "value": "y"' "$LOG" && { need=y; why="${why:+$why; }B asked again"; }
[ "${FORCE_FALLBACK:-0}" = 1 ] && { need=y; why="${why:+$why; }forced"; }
note fallback-needed "$need $why"
if [ $need = y ]; then
    say "Needed: $why. Both opens use build A: the sidecar is byte-identical in A and B, so B would not test a rebuild."
    switch_away "each Claude window"
    LABEL_FB="consent state for Switchyard S2 (NOT the client asked here, the sidecar, which can't be probed)"
    consent_open fb-work open-fallback "$W" "$WORK_DIR" "Claude Work" "Allow" "$LABEL_FB" run_bundle "$APP_A"
    consent_open fb-personal open-fallback "$P" "$PERS_DIR" "Claude Personal" "Allow" "$LABEL_FB" run_bundle "$APP_A"
else
    say "Not needed: A asked once, naming Switchyard, and B didn't ask."
fi

step "Done"
say "Results: $RES"
say "Tell the agent: ${b}S2 run done${n}. You can archive the two throwaway sessions now."
