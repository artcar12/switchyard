#!/bin/bash
# S2 consent run for Arthur (see ARTHUR.md). Steps: signed build A (first prompt), build B (rebuild, same
# identity), `tauri dev` (unsigned), fallback (only if needed). Each open runs in the background so a dialog's
# wording can be typed in while it is still on screen. Everything goes to results/run-<time>/results.jsonl:
# app rows tagged by build and step, plus your answers. FORCE_FALLBACK=1 runs the fallback even if not needed.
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
yn()   { local a; while true; do read -r -p "$2 [y/n] " a || exit 1; case "$a" in y|n) break;; esac; done; note "$1" "$a"; REPLY="$a"; }
has()  { grep "\"step\":\"$1\"" "$LOG" | grep -q "\"op\":\"$2\""; }   # app row for this step + op exists
# Prints a field of this step's last row for op: row STEP OP python-expr (r = result, j = claude-open json)
row()  { python3 - "$LOG" "$1" "$2" "$3" <<'PY'
import json,sys
rows=[json.loads(l) for l in open(sys.argv[1]) if '"step":' in l]
hits=[x for x in rows if x.get("step")==sys.argv[2] and x["op"]==sys.argv[3]]
if not hits: sys.exit(1)
r=hits[-1]["result"]; j=r.get("json") or {}; p=r.get("processes") or {}
print(eval(sys.argv[4]))
PY
}
startup_info() {   # $1 step
    say "   build $(row "$1" info 'hits[-1]["build"]'), responsible process: $(row "$1" info 'r.get("responsibleExe")')"
    say "   consent before the open: $(row "$1" probe '"; ".join("pid %s: %s (%s)" % (t["claudePid"], t["status"], t["meaning"]) for t in r["targets"])')"
}

# consent_open STEP OP ID EXPECTED_INSTANCE WINDOW BUTTON_TEXT LAUNCHER...
# Runs `info probe OP ID` in the background; if the open hasn't finished 6 s after the probe, a dialog is
# probably up: get its wording typed in before it is clicked.
consent_open() {
    local st="$1" op="$2" id="$3" want="$4" win="$5" button="$6"; shift 6
    "$@" "$st" "info probe $op $id" &
    local pid=$! t=0
    while ! has "$st" probe; do
        kill -0 "$pid" 2>/dev/null || { wait "$pid"; say "   ${b}FAILED${n}: the $st app didn't start (exit $?)."; note "$st-failed" "no probe row"; return 1; }
        sleep 0.5; t=$((t+1)); [ $t -lt 600 ] || { say "   ${b}FAILED${n}: no start after 5 min."; return 1; }
    done
    startup_info "$st"
    t=0; while ! has "$st" "$op" && [ $t -lt 12 ]; do sleep 0.5; t=$((t+1)); done
    if has "$st" "$op"; then
        note "$st-dialog" "none (open finished without waiting)"
    else
        say "   The open is waiting. ${b}A dialog should be on screen. Don't click it yet.${n}"
        while ! has "$st" "$op" && kill -0 "$pid" 2>/dev/null; do
            yn "$st-dialog" "Is a dialog showing? (n = keep waiting)"
            [ "$REPLY" = y ] && break
            sleep 3
        done
        if [ "$REPLY" = y ]; then
            say "   Copy it exactly (spelling, quotes, punctuation):"
            ask "$st-dialog-title"   "   1. the bold first line:"
            ask "$st-dialog-body"    "   2. the smaller text under it (all of it, one line):"
            ask "$st-dialog-buttons" "   3. the button labels, left to right:"
            say "   Now click ${b}$button${n} on the dialog."
        fi
    fi
    wait "$pid"; local rc=$?
    note "$st-launcher-exit" "$rc"
    if ! has "$st" "$op"; then say "   ${b}FAILED${n}: no result from the $st open (launcher exit $rc)."; return 1; fi
    say "   result: exit $(row "$st" "$op" 'r.get("exit")'), $(row "$st" "$op" 'r.get("elapsedMs")') ms, routed to $(row "$st" "$op" 'j.get("instance")') pid $(row "$st" "$op" 'j.get("pid")') $(row "$st" "$op" 'j.get("error") or ""')"
    local got code; got="$(row "$st" "$op" 'j.get("instance")')"; code="$(row "$st" "$op" 'r.get("exit")')"
    if [ "$code" != 0 ]; then note "$st-routing" "not delivered: exit $code"
    elif [ "$got" = "$want" ]; then note "$st-routing" "ok $got"
    else say "   ${b}routing: expected $want, got $got${n}"; note "$st-routing" "WRONG want=$want got=$got"; fi
    if [ "$op" = open-fallback ]; then
        say "   disclaim re-spawn seen: $(row "$st" "$op" 'p.get("disclaimRespawnSeen")') (child responsible: $(row "$st" "$op" '[c.get("responsibleExe") for c in p.get("children",[])]'))"
    fi
    [ "$(row "$st" "$op" 'r.get("exit")')" = 0 ] && { yn "$st-window-front" "Did the ${b}$win${n} window come to the front?"; }
    return 0
}
run_bundle() { local app="$1" st="$2"; open -n -W "$app" --args --s2 --log "$LOG" --step "$st" $3; }
run_dev()    { S2_BUILD_TAG=dev S2_STEP="$1" S2_ARGS="$2" S2_LOG="$LOG" npm run tauri -- dev --no-watch >>"$RES/tauri-dev.log" 2>&1; }

[ -d "$APP_A" ] && [ -d "$APP_B" ] || { say "No signed builds here: running ./build-all.sh (about 20 min)."; ./build-all.sh || exit 1; }
note env "macOS $(sw_vers -productVersion) TERM_PROGRAM=${TERM_PROGRAM:-} __CFBundleIdentifier=${__CFBundleIdentifier:-}"
for T in A B; do
    app="$HERE/out/$T/Switchyard S2.app"
    note "sig-$T" "$(codesign -d -r- "$app" 2>&1 | grep designated) cdhash $(codesign -dvvv "$app" 2>&1 | sed -n 's/^CDHash=//p') sidecar: $(codesign -dvvv "$app/Contents/MacOS/claude-open" 2>&1 | grep -E '^(Identifier|CodeDirectory)' | tr '\n' ' ')"
done

step "1/6 Both Claude instances"
while true; do
    w=$(ps -axo args= | grep -cE -e "MacOS/Claude --user-data-dir=$WORK_DIR( |\$)")
    p=$(ps -axo args= | grep -cE -e "MacOS/Claude --user-data-dir=$PERS_DIR( |\$)")
    [ "$w" -ge 1 ] && [ "$p" -ge 1 ] && break
    say "Not both running (Work: $w, Personal: $p). Open ${b}~/Applications/Claude Work${n} and ${b}~/Applications/Claude Personal${n}, then press Enter."
    read -r _ || exit 1
done
say "   both running"

step "2/6 Throwaway sessions"
snap() { find "$WORK_DIR/claude-code-sessions" "$PERS_DIR/claude-code-sessions" -name 'local_*.json' 2>/dev/null | sort; }
snap > "$RES/.before"
say "In ${b}Claude Work${n}: Code tab > New session > type ${b}s2 throwaway work${n} > Enter. Wait for the reply."
say "In ${b}Claude Personal${n}: Code tab > New session > type ${b}s2 throwaway personal${n} > Enter. Wait for the reply."
read -r -p "Then click back into this terminal and press Enter. " _ || exit 1
snap > "$RES/.after"
pick() { comm -13 "$RES/.before" "$RES/.after" | grep "/$1/claude-code-sessions/" | tail -1 | xargs -I{} basename {} .json; }
W="$(pick Claude)"; P="$(pick Claude-personal)"
while true; do
    [ -n "$W" ] || read -r -p "No new work session found. Paste its id (local_...): " W || exit 1
    [ -n "$P" ] || read -r -p "No new personal session found. Paste its id (local_...): " P || exit 1
    run_bundle "$APP_A" A-resolve "info probe resolve $W resolve $P"
    title() { python3 -c 'import json,glob,sys; f=glob.glob(sys.argv[1]+"/claude-code-sessions/*/*/"+sys.argv[2]+".json"); print(json.load(open(f[0])).get("title","?") if f else "(no record)")' "$1" "$2"; }
    rw="$(python3 - "$LOG" "$W" "$P" <<'PY'
import json,sys
rows=[json.loads(l) for l in open(sys.argv[1]) if '"step":"A-resolve"' in l and '"op":"resolve"' in l]
for sid in sys.argv[2:]:
    m=[x["result"] for x in rows if sid in x["result"]["argv"]]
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

step "3/6 Build A: first open (expect ONE dialog, naming Switchyard S2)"
say "Opening the work throwaway with build A."
consent_open A-work open "$W" Claude "Claude Work" "Allow (may say OK)" run_bundle "$APP_A"
say "Opening the personal throwaway with build A (expect no dialog)."
consent_open A-personal open "$P" Claude-personal "Claude Personal" "Allow" run_bundle "$APP_A"

step "4/6 Build B: rebuilt, same identity (expect NO dialog)"
consent_open B-work open "$W" Claude "Claude Work" "Allow" run_bundle "$APP_B"
consent_open B-personal open "$P" Claude-personal "Claude Personal" "Allow" run_bundle "$APP_B"

step "5/6 tauri dev (unsigned, from this terminal)"
say "Compiling and checking who macOS would ask (no open yet; first time takes a minute or two)..."
if run_dev dev-pre "info probe" && has dev-pre probe; then
    startup_info dev-pre
    if [ "$(row dev-pre probe 'min(t["status"] for t in r["targets"])')" = 0 ]; then
        say "   Already allowed for that process: no dialog expected."
    else
        say "   Not yet allowed for that process: expect a dialog naming it."
    fi
    consent_open dev open "$W" Claude "Claude Work" \
        "Allow ONLY if it names Switchyard S2 or switchyard-s2; for anything else (your terminal, node, sh, ...) click Don't Allow" run_dev
    note dev-tauri-exit "see tauri-dev.log"
else
    say "   ${b}FAILED${n}: tauri dev didn't run. Last lines of $RES/tauri-dev.log:"; tail -5 "$RES/tauri-dev.log"
    note dev-failed "$(tail -3 "$RES/tauri-dev.log")"
fi

step "6/6 Fallback (sidecar without CLAUDE_OPEN_DISCLAIMED: claude-open asks for itself)"
named="$(grep '"key": "A-work-dialog-title"' "$LOG" | tail -1)"
if [ "${FORCE_FALLBACK:-0}" = 1 ] || ! grep -q '"key": "A-work-dialog", "value": "y"' "$LOG" \
   || ! echo "$named" | grep -qi switchyard || grep -q '"key": "B-[a-z]*-dialog", "value": "y"' "$LOG"; then
    say "Needed (or forced)."
    consent_open fb-work open-fallback "$W" Claude "Claude Work" "Allow" run_bundle "$APP_A"
    consent_open fb-personal open-fallback "$P" Claude-personal "Claude Personal" "Allow" run_bundle "$APP_B"
else
    say "Not needed: A asked once, naming Switchyard, and B didn't ask."; note fallback skipped
fi

step "Done"
say "Results: $RES"
say "Tell the agent: ${b}S2 run done${n}. You can archive the two throwaway sessions now."
