#!/usr/bin/env bash
# Where the development loop's time goes (measurement only; changes nothing but its own folder).
# Run in a worktree with no uncommitted changes to src/ (the edit probe reverts with git checkout).
#
#   scripts/timing.sh compile [OUT]   dev build; then a one-statement edit inside a function body in
#                                     src/script, src/terrain, src/check: `cargo build`, `cargo check`
#                                     and `cargo test --no-run` after it (and after the revert)
#   scripts/timing.sh tests [OUT]     every test's time (libtest --report-time, JSON), in parallel and
#                                     with --test-threads=1; OUT/tests-{par,seq}.txt, slowest first
#   scripts/timing.sh maps [OUT]      `rmlc build` of the Lamplighter and the gallery, dev and release
#
# Everything runs under `nice -n 10`. Each line of OUT/log.txt carries the load average before and
# after: other builds on the machine change the numbers by 2-4x, so compare runs at a similar load.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
what="${1:?compile | tests | maps}"
OUT="${2:-${TMPDIR:-/tmp}/rml-timing}"
mkdir -p "$OUT"

# t LABEL CMD...: time CMD, log "label | rc | load before | load after | seconds".
t() {
    local label="$1" l0 l1 t0 t1 rc
    shift
    l0="$(cut -d' ' -f1-3 /proc/loadavg)"
    t0=$(date +%s.%N)
    nice -n 10 "$@" >"$OUT/out-$label.txt" 2>&1
    rc=$?
    t1=$(date +%s.%N)
    l1="$(cut -d' ' -f1-3 /proc/loadavg)"
    printf '%s | rc=%s | load %s -> %s | %.1f s\n' "$label" "$rc" "$l0" "$l1" "$(echo "$t1 - $t0" | bc)" | tee -a "$OUT/log.txt"
}

# body_edit FILE: `std::hint::black_box(0u8);` as the first statement of the file's first function
# whose signature fits on one line (a change that reaches code generation, unlike a new dead fn).
body_edit() {
    local line
    line=$(grep -nE '^\s*(pub(\([a-z]+\))? )?fn \w+.*\{\s*$' "$1" | grep -v const | head -1 | cut -d: -f1)
    sed -i "${line}a\\    std::hint::black_box(0u8);" "$1"
}

case "$what" in
compile)
    t dev cargo build --offline
    t test-build cargo test --no-run --offline
    for f in src/script/calls.rs src/terrain/shape.rs src/check/expr.rs; do
        m=$(basename "$(dirname "$f")")
        body_edit "$f"
        t "edit-$m-build" cargo build --offline
        t "edit-$m-check" cargo check --offline
        t "edit-$m-test-build" cargo test --no-run --offline
        git checkout -- "$f"
        t "revert-$m-build" cargo build --offline
        t "revert-$m-test-build" cargo test --no-run --offline
    done
    ;;
tests)
    cargo test --no-run --offline -q 2>/dev/null
    bins=$(cargo test --no-run --offline --message-format=json 2>/dev/null |
        python3 -c 'import sys, json
for l in sys.stdin:
    m = json.loads(l)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
        print(m["executable"])')
    for mode in par seq; do
        : >"$OUT/tests-$mode.raw"
        extra=()
        [[ $mode == seq ]] && extra=(--test-threads=1)
        for b in $bins; do
            name=$(basename "$b" | sed 's/-[0-9a-f]*$//')
            # RUSTC_BOOTSTRAP only for the test binary (libtest's --report-time), so nothing rebuilds.
            RUSTC_BOOTSTRAP=1 nice -n 10 "$b" -Z unstable-options --format json --report-time "${extra[@]}" 2>/dev/null |
                python3 -c 'import sys, json
for l in sys.stdin:
    try: m = json.loads(l)
    except Exception: continue
    if "exec_time" in m and m.get("type") in ("test", "suite"):
        print("%.2f %s::%s %s" % (m["exec_time"], sys.argv[1], m.get("name", "SUITE"), m["event"]))' "$name" >>"$OUT/tests-$mode.raw"
        done
        sort -rn "$OUT/tests-$mode.raw" >"$OUT/tests-$mode.txt"
        echo "== $mode: $OUT/tests-$mode.txt"
        head -35 "$OUT/tests-$mode.txt"
    done
    ;;
maps)
    cargo build --offline -q && cargo build --release --offline -q --bin rmlc
    for prof in debug release; do
        for map in lamplighter gallery; do
            for i in 1 2; do
                t "map-$prof-$map-$i" "target/$prof/rmlc" build "examples/$map/map.rml" --out "$OUT/world-$map-$prof" --seed 1
            done
        done
    done
    ;;
*) echo "usage: $0 compile | tests | maps [OUT]" >&2; exit 2 ;;
esac
