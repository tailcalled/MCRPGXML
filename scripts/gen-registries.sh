#!/usr/bin/env bash
# Regenerates data/$VERSION/*.txt (data/26.4/): the vanilla registry ids (blocks, items, entity types, sounds,
# particles, effects, biomes) the checker validates string literals and vanilla tags against,
# the block-state properties of every block (block_states.txt, used to rotate blocks), and the
# components that give items a use (item_uses.txt, removed by `consumable={false}` and the like).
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
VERSION=26.4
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
JAR_VERSION="$(unzip -p "$SERVER_DIR/server.jar" version.json | jq -r .id)"
[[ "$JAR_VERSION" == "$VERSION" ]] || fail "$SERVER_DIR/server.jar is $JAR_VERSION, not $VERSION"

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
    echo "# Block-state properties of every $VERSION block that has any, from the data generator's"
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
# Item uses: per item, the default components that make using (right-clicking) it do something
# (drink, eat, equip, glide, block, play...), from the generator's per-item component reports.
# `consumable={false}` / `equippable={false}` remove them (docs/SCRIPT.md, "Items"), so "Lamp Oil" can't be drunk.
COMPS="$WORK/generated/reports/minecraft/components/item"
[[ -d "$COMPS" ]] || fail "no item component reports"
USES='["minecraft:consumable","minecraft:food","minecraft:use_remainder","minecraft:equippable","minecraft:glider","minecraft:death_protection","minecraft:jukebox_playable","minecraft:instrument","minecraft:blocks_attacks","minecraft:kinetic_weapon","minecraft:piercing_weapon"]'
{
    echo "# Default components of $VERSION items that give them a use (scripts/gen-registries.sh; do not edit)."
    echo "# Format: item component component ... (without the minecraft: prefix)"
    for f in "$COMPS"/*.json; do
        jq -r --arg id "$(basename "$f" .json)" --argjson uses "$USES" \
            '[.components | keys[] | select(. as $k | $uses | index($k))] | map(sub("^minecraft:"; ""))
             | select(length > 0) | $id + " " + join(" ")' "$f"
    done | LC_ALL=C sort
} >"$OUT_DIR/item_uses.txt"
(( $(wc -l <"$OUT_DIR/item_uses.txt") > 50 )) || fail "item_uses.txt is suspiciously short"
# Biomes are a data-driven registry: list the vanilla data pack inside the versioned jar.
INNER="$SERVER_DIR/versions/$VERSION/server-$VERSION.jar"
[[ -f "$INNER" ]] || fail "missing $INNER (the bundler unpacks it on the first run of a $VERSION server.jar)"
unzip -Z1 "$INNER" 'data/minecraft/worldgen/biome/*.json' \
    | sed -e 's#^data/minecraft/worldgen/biome/##' -e 's#\.json$##' | LC_ALL=C sort -u >"$OUT_DIR/biomes.txt"
[[ -s "$OUT_DIR/biomes.txt" ]] || fail "no biomes found in $INNER"
# Each biome's temperature (and modifier, e.g. `frozen`): water freezes and snow falls where it
# is below 0.15 (lower still with height above y 80). The terrain keeps water out of those.
while read -r b; do
    flat="$(unzip -p "$INNER" "data/minecraft/worldgen/biome/$b.json" | tr -d '\n ')"
    t="$(grep -o '"temperature":[-0-9.]*' <<<"$flat" | head -n1 | cut -d: -f2)"
    m="$(grep -o '"temperature_modifier":"[a-z]*"' <<<"$flat" | cut -d'"' -f4 || true)" # (most biomes have none)
    echo "$b $t${m:+ $m}"
done <"$OUT_DIR/biomes.txt" >"$OUT_DIR/biome_temperatures.txt"
[[ -s "$OUT_DIR/biome_temperatures.txt" ]] || fail "no biome temperatures found in $INNER"
# Each biome's settings as one line of compact JSON, without its `features` and `carvers` (worldgen
# only): a fog biome copies them and sets its own fog and sky (src/version/biomes.rs).
{
    echo "# Settings of every $VERSION biome, from the vanilla data pack (scripts/gen-registries.sh; do not edit)."
    echo "# Format: biome {json without features and carvers}"
    while read -r b; do
        echo "$b $(unzip -p "$INNER" "data/minecraft/worldgen/biome/$b.json" | jq -cS 'del(.features, .carvers)')"
    done <"$OUT_DIR/biomes.txt"
} >"$OUT_DIR/biome_settings.txt"
(( $(grep -vc '^#' "$OUT_DIR/biome_settings.txt") == $(wc -l <"$OUT_DIR/biomes.txt") )) || fail "biome_settings.txt is incomplete"

for f in "$OUT_DIR"/*.txt; do echo "   $(wc -l <"$f") $(basename "$f")"; done
echo "== wrote $OUT_DIR"
