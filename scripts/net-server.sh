#!/usr/bin/env bash
# The safety net's server run (docs/SCRIPT.md, "The server run"): a few hundred generated programs
# and the command facts (src/script/net/facts.rs) in one datapack, run once on the real Minecraft
# server, and every score they leave compared with what the simulator says. Lists every
# difference; fails if there is one.
#
# Run it after changing the simulator, the generator or the Minecraft version, and before trusting
# a new way of compiling. A few minutes. Uses scripts/smoke-test.sh (its lock, its RAM rule, its
# port); never downloads anything.
#
# Usage: scripts/net-server.sh [FOLDER]   (default: out/net; everything made is left there)
# Env:   RML_NET_COUNT  how many programs (default 300)
#        RML_NET_SEED   their seed (default 1)
#        and what smoke-test.sh takes
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$(realpath -m "${1:-$ROOT/out/net}")"
mkdir -p "$OUT"

echo "== generate, compile and simulate"
(cd "$ROOT" && RML_NET_OUT="$OUT" nice -n 10 cargo test --offline --lib net::write_server_run -- --ignored --nocapture) \
    | grep -E 'programs,|panicked|FAILED' || { echo "could not make the datapack" >&2; exit 1; }

nice -n 10 "$ROOT/scripts/smoke-test.sh" --world "$OUT"

echo "== compare with the simulator"
python3 - "$OUT" <<'EOF'
import re, sys

out = sys.argv[1]
label, got = None, {}
for line in open(f"{out}/server.log", encoding="utf-8", errors="replace"):
    line = line.rstrip()
    if m := re.search(r"net:read (\w+)$", line):
        label = m[1]
    elif re.search(r"net:read_\w+_done$", line):
        label = None
    elif label and (m := re.search(r": (\S+) has (-?\d+) \[(\S+)\]$", line)):
        got[label, m[1], m[3]] = m[2]
    elif label and (m := re.search(r"Can't get value of (\S+) for (\S+?); none is set", line)):
        got[label, m[2], m[1].strip("[]")] = "unset"

seen, bad = 0, []
for line in open(f"{out}/expected.txt"):
    label, holder, objective, want = line.split()
    have = got.get((label, holder, objective), "(not read)")
    seen += 1
    if have != want:
        bad.append(f"{label}: {holder}: the simulator says {want}, the server {have}")
for b in bad:
    print(b)
print(f"{seen} scores compared, {len(bad)} differences")
sys.exit(1 if bad else 0)
EOF
