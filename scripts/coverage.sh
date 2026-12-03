#!/usr/bin/env bash
# Rust code coverage of the compiler, as two separate measurements (docs/COVERAGE.md):
#   tests  what the whole `cargo test` suite runs
#   maps   what an instrumented `rmlc check` and `rmlc build` run on real maps, and nothing else
# The gap between them is what the coverage gallery should show (docs/BACKLOG.md).
#
# Usage: scripts/coverage.sh                            tests, maps and gaps
#        scripts/coverage.sh tests
#        scripts/coverage.sh maps [--name NAME] [MAP...]   default: every example and tests/maps probe.
#                                                       With MAPs the report is called `some-maps`
#                                                       unless --name says otherwise.
#        scripts/coverage.sh gaps [NAME]                compare the `tests` report with the maps
#                                                       report NAME (default `maps`)
#        scripts/coverage.sh clean                      delete the instrumented builds; the reports
#                                                       are kept
# Env:   SEED        the seed maps are built with (default 0)
#        BUILD_ARGS  more arguments for `rmlc build`, e.g. "--debug --choices dialog"
#        JOBS        processes to run the unit tests in (default 6; each takes up to 600 MB of RAM)
#        MIN_FREE_GB stop when the disk has less free space than this (default 8)
#
# Writes to out/coverage/NAME/ (git-ignored):
#   coverage.lcov  the full report (line and function counts), for any lcov reader
#   files.tsv      per file: lines, lines hit, functions, functions hit (test code left out)
#   summary.txt    the printed table
#   regions.txt    llvm-cov's own table, with regions (it counts test code inside source files)
# `gaps` writes out/coverage/gaps-NAME/: maps-miss.txt (lines tests reach and the maps don't) and
# nothing.txt (lines neither reaches), both grouped by file and function, with the source text.
#
# Needs `cargo-llvm-cov`, the rustup `llvm-tools` component and python3; it never installs anything.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CALLER="$PWD"
cd "$ROOT"
OUT="$ROOT/out/coverage"
SEED="${SEED:-0}"
MIN_FREE_GB="${MIN_FREE_GB:-8}"
JOBS="${JOBS:-6}"
read -r -a BUILD_EXTRA <<<"${BUILD_ARGS:-}"
# One target folder per measurement: cargo-llvm-cov reports on every binary and profile it finds
# in its folder, so this is what keeps the tests out of the maps' report.
TARGETS="$ROOT/target/coverage"

# Same optimization as the test profile (world generation is slow without), no debug info and
# no incremental files: coverage needs neither, and they are most of the size.
export CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
export CARGO_INCREMENTAL=0

fail() { echo "coverage: $*" >&2; exit 1; }

need_space() {
    local free
    free="$(df --output=avail -BG "$ROOT" | tail -1 | tr -dc 0-9)"
    ((free >= MIN_FREE_GB)) || fail "only $free GB free on this disk (MIN_FREE_GB=$MIN_FREE_GB)"
}

# report NAME: write the reports of the measurement in $CARGO_LLVM_COV_TARGET_DIR.
report() {
    local dir="$OUT/$1"
    cargo llvm-cov report --offline --lcov --output-path "$dir/coverage.lcov"
    cargo llvm-cov report --offline >"$dir/regions.txt"
    python3 "$ROOT/scripts/coverage_report.py" summary "$dir" | tee "$dir/summary.txt"
    echo "== wrote $dir"
}

run_tests() {
    need_space
    mkdir -p "$OUT/tests"
    export CARGO_LLVM_COV_TARGET_DIR="$TARGETS/tests"
    echo "== tests: the whole suite, instrumented"
    # Our own test binaries too: a removed test's old binary would stay in the report.
    cargo llvm-cov clean --offline --workspace
    # The unit tests run in several processes of one thread each: threads would share the
    # coverage counters, which makes twelve of them as slow as one.
    local names i pids=() log="$OUT/tests/log"
    names="$(cargo llvm-cov --offline --no-report --lib -- --list --format terse | sed -n 's/: test$//p')"
    [[ -n "$names" ]] || fail "found no unit tests"
    for ((i = 0; i < JOBS; i++)); do
        # shellcheck disable=SC2046 # test names have no spaces
        cargo llvm-cov --offline -q --no-report --lib -- --exact --test-threads 1 \
            $(awk -v n="$JOBS" -v i="$i" 'NR % n == i' <<<"$names") >"$log.$i" 2>&1 &
        pids+=($!)
    done
    for ((i = 0; i < JOBS; i++)); do
        wait "${pids[$i]}" || { tail -n 40 "$log.$i"; fail "unit tests failed ($log.$i)"; }
        grep "^test result" "$log.$i"
    done
    cargo llvm-cov --offline --no-report --bins --test '*'
    report tests
}

# one_run ARGS...: run the instrumented rmlc, print one line, remember failures.
one_run() {
    if cargo llvm-cov run --offline -q --no-report --bin rmlc -- "$@" >"$WORK/log" 2>&1; then
        echo "   ok      $1 ${2#"$ROOT"/}"
    else
        echo "   FAILED  $1 ${2#"$ROOT"/}"
        tail -5 "$WORK/log" | sed 's/^/           /'
        FAILED=$((FAILED + 1))
    fi
}

run_maps() {
    local name="" map maps=()
    while (($#)); do
        case "$1" in
            --name) (($# >= 2)) || fail "--name needs a name"; name="$2"; shift 2 ;;
            -*) fail "unknown option: $1" ;;
            *) if [[ -f "$CALLER/$1" ]]; then maps+=("$CALLER/$1"); else maps+=("$1"); fi; shift ;;
        esac
    done
    if ((${#maps[@]})); then
        name="${name:-some-maps}"
    else
        name="${name:-maps}"
        maps=(examples/*/map.rml tests/maps/*.rml)
    fi
    [[ "$name" =~ ^[A-Za-z0-9_-]+$ && "$name" != tests ]] || fail "not a name for a maps report: $name"
    for map in "${maps[@]}"; do [[ -f "$map" ]] || fail "no such map: $map"; done
    need_space
    mkdir -p "$OUT/$name"
    export CARGO_LLVM_COV_TARGET_DIR="$TARGETS/maps"
    WORK="$(mktemp -d "${TMPDIR:-/tmp}/rml-coverage.XXXXXX")"
    trap 'rm -rf "$WORK"' EXIT
    FAILED=0
    echo "== maps: ${#maps[@]} maps (seed $SEED)"
    # Build first (`--help` runs none of the compiler), so that a Rust error stops here.
    cargo llvm-cov run --offline -q --no-report --bin rmlc -- --help >/dev/null
    cargo llvm-cov clean --offline --profraw-only
    for map in "${maps[@]}"; do
        one_run check "$map"
        one_run build "$map" --out "$WORK/world" --seed "$SEED" "${BUILD_EXTRA[@]}"
        rm -rf "$WORK/world"
    done
    report "$name"
    # A map that doesn't compile stops early and so hides later passes: say so and fail.
    ((FAILED == 0)) || fail "$FAILED runs failed, so the maps report is incomplete"
}

run_gaps() {
    local name="${1:-maps}"
    [[ -f "$OUT/tests/coverage.lcov" ]] || fail "no tests report yet: run scripts/coverage.sh tests"
    [[ -f "$OUT/$name/coverage.lcov" ]] || fail "no maps report $name yet: run scripts/coverage.sh maps"
    # Reports hold line numbers: with other sources since, the lines shown would be the wrong ones.
    local lcov
    for lcov in "$OUT/tests/coverage.lcov" "$OUT/$name/coverage.lcov"; do
        [[ -z "$(find src -name '*.rs' -newer "$lcov" -print -quit)" ]] ||
            echo "coverage: warning: src/ changed since ${lcov#"$ROOT"/} was made; measure it again" >&2
    done
    mkdir -p "$OUT/gaps-$name"
    python3 "$ROOT/scripts/coverage_report.py" gaps "$OUT/tests" "$OUT/$name" "$OUT/gaps-$name"
    echo "== wrote $OUT/gaps-$name"
}

command -v cargo-llvm-cov >/dev/null || fail "cargo-llvm-cov is not installed (docs/DEPENDENCIES.md)"
command -v python3 >/dev/null || fail "needs python3"

case "${1:-all}" in
    all) run_tests; run_maps; run_gaps ;;
    tests) run_tests ;;
    maps) shift; run_maps "$@" ;;
    gaps) shift; run_gaps "$@" ;;
    clean) rm -rf "$TARGETS" ;;
    *) fail "unknown command: $1 (tests, maps, gaps or clean)" ;;
esac
