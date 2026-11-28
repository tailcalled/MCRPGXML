#!/usr/bin/env bash
# Regenerates data/26.3/*.txt: the vanilla registry ids (blocks, items, entity types, sounds,
# particles, effects, biomes) the checker validates string literals and vanilla tags against,
# and the block-state properties of every block (block_states.txt, used to rotate blocks).
#
# Runs Mojang's own data generator from the local server jar (`--reports`). Nothing is
# downloaded: the jar is the one the user put in server/ by hand (CLAUDE.md, "Mojang files").
# The generator is not a server, but it is a JVM of similar size, so it follows the same rules
# as the smoke test: one at a time machine-wide (same lock file) and only with enough free RAM.
#
# Usage: scripts/gen-registries.sh
# Env:   JAVA        Java 25 binary (default: the Minecraft launcher's bundled runtime)
#        SERVER_DIR  folder with server.jar (default: server/ here, or of the main checkout)
#        MIN_FREE_MB RAM that must be available before starting (default 3072)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION=26.3
MIN_FREE_MB="${MIN_FREE_MB:-3072}"
JAVA="${JAVA:-$HOME/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java}"
GIT_COMMON="$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)"
if [[ -z "${SERVER_DIR:-}" ]]; then
    SERVER_DIR="$ROOT/server"
    [[ -f "$SERVER_DIR/server.jar" ]] || SERVER_DIR="$(dirname "$GIT_COMMON")/server"
fi
OUT_DIR="$ROOT/data/$VERSION"

fail() { echo "gen-registries: $*" >&2; exit 1; }
[[ -f "$SERVER_DIR/server.jar" ]] || fail "missing $SERVER_DIR/server.jar (the user copies it in by hand)"
[[ -x "$JAVA" ]] || fail "Java 25 not found at $JAVA (set JAVA=...)"
command -v jq >/dev/null || fail "needs jq"
command -v unzip >/dev/null || fail "needs unzip"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/rml-registries.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

LOCK="$GIT_COMMON/smoke-test.lock"
exec 9>"$LOCK"
echo "== waiting for the one-JVM-at-a-time lock ($LOCK)"
flock -w "${LOCK_TIMEOUT:-1800}" 9 || fail "another server held the lock too long"
free_mb() { awk '/MemAvailable/ {print int($2/1024)}' /proc/meminfo; }
(( $(free_mb) >= MIN_FREE_MB )) || fail "not enough free RAM ($(free_mb) MB < $MIN_FREE_MB MB)"

echo "== running the data generator (--reports)"
# The bundler's main class is swapped for the data generator; bundlerRepoDir reuses the
# libraries already unpacked in server/.
(cd "$WORK" && "$JAVA" -Xmx2G -DbundlerRepoDir="$SERVER_DIR" \
    -DbundlerMainClass=net.minecraft.data.Main -jar "$SERVER_DIR/server.jar" \
    --reports --output "$WORK/generated" >"$WORK/log.txt" 2>&1) || { cat "$WORK/log.txt"; fail "data generator failed"; }
REG="$WORK/generated/reports/registries.json"
[[ -f "$REG" ]] || { cat "$WORK/log.txt"; fail "no registries.json"; }

mkdir -p "$OUT_DIR"
# One id per line, without the minecraft: prefix, sorted bytewise.
reg() {
    jq -r --arg r "minecraft:$1" '.[$r].entries | keys[]' "$REG" \
        | sed 's/^minecraft://' | LC_ALL=C sort -u >"$OUT_DIR/$2.txt"
    [[ -s "$OUT_DIR/$2.txt" ]] || fail "registry minecraft:$1 is empty or missing"
}
reg block blocks
reg item items
reg entity_type entities
reg sound_event sounds
reg particle_type particles
reg mob_effect effects
reg block_entity_type block_entities
# Block states: one line per block that has properties, `id prop=default,v2,v3 prop2=...`:
# properties in the generator's order, each with its default value first, then the others in
# the generator's order (blocks.json report).
BLOCKS="$WORK/generated/reports/blocks.json"
[[ -f "$BLOCKS" ]] || fail "no blocks.json report"
{
    echo "# Block-state properties of every 26.3 block that has any, from the data generator's"
    echo "# blocks.json report (scripts/gen-registries.sh; do not edit)."
    echo "# Format: id prop=default,other,other ... (the default state's value comes first)"
    jq -r 'to_entries[] | select(.value.properties != null)
        | (.value.states | map(select(.default == true))[0].properties) as $d
        | (.key | sub("^minecraft:"; "")) + " "
          + (.value.properties | to_entries
             | map(.key as $k | $k + "=" + (([$d[$k]] + (.value - [$d[$k]])) | join(",")))
             | join(" "))' \
        "$BLOCKS" | LC_ALL=C sort
} >"$OUT_DIR/block_states.txt"
(( $(wc -l <"$OUT_DIR/block_states.txt") > 100 )) || fail "block_states.txt is suspiciously short"
# Biomes are a data-driven registry: list the vanilla data pack inside the versioned jar.
INNER="$(ls "$SERVER_DIR"/versions/*/server-*.jar | head -n1)"
unzip -Z1 "$INNER" 'data/minecraft/worldgen/biome/*.json' \
    | sed -e 's#^data/minecraft/worldgen/biome/##' -e 's#\.json$##' | LC_ALL=C sort -u >"$OUT_DIR/biomes.txt"
[[ -s "$OUT_DIR/biomes.txt" ]] || fail "no biomes found in $INNER"

for f in "$OUT_DIR"/*.txt; do echo "   $(wc -l <"$f") $(basename "$f")"; done
echo "== wrote $OUT_DIR"
