#!/usr/bin/env bash
# Check what a server can check of the client experiments: runs scripts/experiments.sh as the user
# would, but in a scratch folder, on the smoke test's port and under its lock (so it can run beside
# a play session). Then it runs the pack's own test, which pushes every button with an arrow and
# looks at blocks and entities tick by tick, and scans the log for problems.
#
# Usage: experiments/client/check.sh
# Env:   PORT (default 25591), TIMEOUT (hang guard for each wait in seconds, default 600), KEEP=1
#        (keep the scratch folder), and JAVA, SERVER_DIR as in scripts/play.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TIMEOUT="${TIMEOUT:-600}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/rml-experiments.XXXXXX")"
LOG="$WORK/stdout.log"
PID=
cleanup() {
    if [[ -n "$PID" ]] && kill -0 "$PID" 2>/dev/null; then
        kill "$PID" 2>/dev/null || true
        wait "$PID" 2>/dev/null || true
    fi
    if [[ "${KEEP:-}" == 1 ]]; then echo "== kept $WORK"; else rm -rf "$WORK"; fi
}
trap cleanup EXIT
fail() { echo "EXPERIMENTS FAIL: $*" >&2; exit 1; }

LOCK="$(cd "$ROOT" && git rev-parse --path-format=absolute --git-common-dir)/smoke-test.lock"
exec 8>"$LOCK"
echo "== waiting for the smoke-test lock"
flock -w 1800 8 || fail "a smoke test held the lock too long"
free_mb() { awk '/MemAvailable/ {print int($2/1024)}' /proc/meminfo; }
for _ in $(seq 1 90); do
    (($(free_mb) >= 3072)) && break
    sleep 10
done
(($(free_mb) >= 3072)) || fail "not enough free RAM"

mkfifo "$WORK/stdin"
echo "== start scripts/experiments.sh in $WORK"
RUN_DIR="$WORK/server" PORT="${PORT:-25591}" PLAY_LOCK="$WORK/play.lock" \
    "$ROOT/scripts/experiments.sh" <"$WORK/stdin" >"$LOG" 2>&1 8>&- &
PID=$!
exec 3>"$WORK/stdin"
wait_for() {
    for ((i = 0; i < TIMEOUT * 2; i++)); do
        if grep -qE "$1" "$LOG"; then return 0; fi
        kill -0 "$PID" 2>/dev/null || { cat "$LOG"; fail "the server went away while waiting for: $1"; }
        sleep 0.5
    done
    tail -50 "$LOG" | cut -c1-500
    fail "timed out waiting for: $1 (if the machine was suspended, retry)"
}
wait_for '\[Server\] The stations are ready'
echo "== run the test"
echo "function xp:test/start" >&3
# More ticks than the whole test takes (about 12000): after a sprint the server goes at normal speed,
# and pauses once it has been empty for a minute.
echo "tick sprint 40000" >&3
wait_for '\[Server\] xp test done'
echo "stop" >&3
exec 3>&-
wait "$PID" || fail "the server exited with status $?"
PID=

ok="$(grep -cE '\[Server\] xp ok ' "$LOG" || true)"
grep -oE 'xp test done.*|xp FAILED .*' "$LOG" || true
want="$(sed -nE 's/.*xp test done: ([0-9]+) checks.*/\1/p' "$LOG")"
# Expected on a local offline server; "Can't keep up" only says how busy the machine is.
IGNORE='OFFLINE/INSECURE MODE|make no attempt to authenticate|hackers to connect|set "online-mode" to "true"|Can.t keep up!'
problems="$(grep -E '/(WARN|ERROR|FATAL)\]|Exception|Couldn.t load|Failed to|<--\[HERE\]' "$LOG" | grep -vE "$IGNORE" | cut -c1-500 || true)"
[[ -z "$problems" ]] || { head -20 <<<"$problems"; fail "problems in the log"; }
[[ "$ok" == "$want" ]] || fail "$ok of $want checks passed"
echo "EXPERIMENTS OK: all $ok checks passed, log clean"
