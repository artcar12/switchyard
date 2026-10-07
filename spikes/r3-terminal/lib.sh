# shellcheck shell=sh
# Shared helpers for the R3 spike, POSIX sh. Sourced by mac-test.sh and linux-test.sh.
# write_resume_script mirrors what Switchyard's Rust builder must emit
# (see REPORT-section.md, "Command builder").

# sq WORD -> WORD as one POSIX single-quoted shell word.
# Rule: wrap in '...', and turn every ' into '\'' . Nothing else is special
# inside single quotes ($, `, \, ", !, *, spaces, non-ASCII, newlines are literal).
# (Spike limitation: $(...) drops trailing newlines; the Rust builder has no such issue.)
sq() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

# write_resume_script FILE CWD ARGV0 [ARGS...]
# Writes a self-deleting /bin/sh script that cds to CWD and execs ARGV.
write_resume_script() {
  _f=$1; _cwd=$2; shift 2
  {
    printf '#!/bin/sh\n'
    printf '# Switchyard resume script (generated; deletes itself when run)\n'
    printf 'cd -- %s || { rm -f -- "$0"; printf '\''switchyard: cannot cd to %%s (press Return)\\n'\'' %s; read _; exit 1; }\n' "$(sq "$_cwd")" "$(sq "$_cwd")"
    printf 'rm -f -- "$0"\n'
    printf 'exec'
    for _a in "$@"; do printf ' %s' "$(sq "$_a")"; done
    printf '\n'
  } > "$_f"
  chmod 700 "$_f"
}

# The resume args every case passes (after the marker path). Awkward on purpose.
UUID=0f3c2a8e-1b2d-4c5e-9f00-123456789abc
# with_test_args CMD...: run CMD... with the awkward args appended.
with_test_args() { "$@" --resume "$UUID" "arg with spaces" "it's" '$HOME' '*' 'ü 日本' '"dq"' '' '-p'; }

# write_expected FILE MARKER: the arg[N]=[...] lines a correct run records.
write_expected() {
  _ef=$1; _m=$2
  {
    printf 'arg[1]=[%s]\n' "$_m"
    printf 'arg[2]=[--resume]\narg[3]=[%s]\narg[4]=[arg with spaces]\narg[5]=[it'"'"'s]\n' "$UUID"
    printf 'arg[6]=[$HOME]\narg[7]=[*]\narg[8]=[ü 日本]\narg[9]=["dq"]\narg[10]=[]\narg[11]=[-p]\n'
  } > "$_ef"
}

# write_fake_agent FILE: an "agent" that records what it received, then exits.
# Its first arg is the marker path; the rest are the resume args under test.
write_fake_agent() {
  cat > "$1" <<'EOF'
#!/bin/sh
m=$1; t="$m.tmp"
date +%s > "$m.start"
{
  echo "pwd_logical=$(pwd)"
  echo "pwd_physical=$(pwd -P)"
  echo "argc=$#"
  i=1; for a in "$@"; do printf 'arg[%d]=[%s]\n' "$i" "$a"; i=$((i+1)); done
  echo "SHELL=${SHELL-<unset>}"
  echo "TERM_PROGRAM=${TERM_PROGRAM-<unset>}"
  echo "TERM=${TERM-<unset>}"
  echo "COLORTERM=${COLORTERM-<unset>}"
  echo "LANG=${LANG-<unset>} LC_ALL=${LC_ALL-<unset>}"
  echo "XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP-<unset>} WAYLAND_DISPLAY=${WAYLAND_DISPLAY-<unset>}"
  echo "PATH=$PATH"
  echo "tty=$(tty 2>&1)"
  for c in claude opencode agy; do echo "which_$c=$(command -v "$c" || echo '<not on PATH>')"; done
  echo "parents:"
  chain=""; p=$$; n=0
  while [ -n "$p" ] && [ "$p" -gt 1 ] && [ $n -lt 8 ]; do
    line=$(ps -o pid=,ppid=,comm= -p "$p" 2>/dev/null)
    echo "  $line"
    c=$(ps -o comm= -p "$p" 2>/dev/null); c=${c##*/}
    chain="$chain${chain:+ < }$c"
    p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' '); n=$((n+1))
  done
  echo "chain=$chain"
  echo "parent_args=$(ps -o args= -p "$PPID" 2>/dev/null)"
} > "$t" 2>&1
mv -f "$t" "$m"
echo "fake agent: recorded to $m; exiting in 4s"
sleep 4
exit 0
EOF
  chmod 755 "$1"
}

# start_delay MARKER T0: seconds from T0 until the agent process started.
start_delay() { if [ -f "$1.start" ]; then echo $(( $(cat "$1.start") - $2 )); else echo "?"; fi; }

# wait_marker MARKER SECS -> 0 if it appeared; sets WAITED (seconds, rounded).
wait_marker() {
  _n=0; _lim=$(( $2 * 2 ))
  while [ ! -f "$1" ] && [ $_n -lt $_lim ]; do sleep 0.5; _n=$((_n+1)); done
  WAITED=$(( _n / 2 ))
  [ -f "$1" ]
}

# host_of MARKER: first ancestor that is not a shell, login or the agent itself.
host_of() {
  sed -n 's/^chain=//p' "$1" | tr '<' '\n' | sed 's/^ *//;s/ *$//' |
    grep -v -E '^-?(sh|zsh|bash|dash|fish|login|fake agent|fake|systemd|init|launchd)$' | head -n 1
}

# check_marker MARKER CWD EXPECTED -> "cwd argv claude/opencode/agy host"
check_marker() {
  _m=$1; _cwd=$2; _e=$3
  _pc=$(sed -n 's/^pwd_logical=//p' "$_m")
  [ "$_pc" = "$_cwd" ] && _c=ok || _c=WRONG
  grep '^arg\[' "$_m" | cmp -s - "$_e" && _a=ok || _a=WRONG
  _p=""
  for x in claude opencode agy; do
    grep -q "^which_$x=<not on PATH>" "$_m" && _p="$_p${_p:+/}-" || _p="$_p${_p:+/}y"
  done
  _h=$(host_of "$_m" | tr ' ' '_')
  printf '%s %s %s %s' "$_c" "$_a" "$_p" "${_h:-?}"
}
