#!/usr/bin/env bash
# For the main session, run in its worktree: hands the user the version committed here. Compiles an
# optimized rmlc, puts it where scripts/play.sh looks for it (so the user doesn't have to compile),
# and fast-forwards `master` in the main checkout. Only for versions that passed their tests.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAIN="$(dirname "$(git -C "$HERE" rev-parse --path-format=absolute --git-common-dir)")"
[[ "$HERE" != "$MAIN" ]] || { echo "run this in the main session's worktree" >&2; exit 1; }
cd "$HERE"
ID="$(scripts/source-id.sh "$HERE")" || { echo "uncommitted changes in the compiler's sources" >&2; exit 1; }
# In a folder of its own, so it never waits for a test run in this worktree.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target/handover}"
nice -n 10 cargo build --release --offline --bin rmlc
mkdir -p "$MAIN/target/ready"
cp "$CARGO_TARGET_DIR/release/rmlc" "$MAIN/target/ready/rmlc-$ID.new"
mv "$MAIN/target/ready/rmlc-$ID.new" "$MAIN/target/ready/rmlc-$ID"
git -C "$MAIN" merge --ff-only "$(git rev-parse HEAD)"
# The programs of earlier versions (a running one keeps its file).
find "$MAIN/target/ready" -maxdepth 1 -name 'rmlc-*' ! -name "rmlc-$ID" -delete
echo "handed over $(git log --oneline | head -1)"
