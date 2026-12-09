#!/usr/bin/env bash
# Smoke test for the world/datapack back end: generate the demo world, load it on the real
# Minecraft 26.4 dedicated server, check from the server console that our blocks, block
# entities, biomes, entities, game rules and datapack arrived, then stop the server and fail on
# any warning or error in its log.
#
# With --map FILE, it compiles that map with `rmlc build` instead (e.g. examples/tiny/map.rml)
# and checks what the build report says it placed: the road under the spawn, the first
# vanilla block, container, `build` prop, entity and placeholder marker, and that the datapack
# loaded. With a map, it also checks the first click box (interaction entity) the scripts placed,
# and then runs script functions from the console and waits for conditions:
#   --use          run the function the first `use`/`talk` handler starts (as the server: the
#                  smoke test can't click as a player)
#   --call ID      run `function ID` (repeatable; after --use, in the order given)
#   --run CMD      run a console command (repeatable, in order with --call)
#   --steps        also do what the map's own comments say: every line `// Smoke: run CMD` or
#                  `// Smoke: expect COND` in the .rml files of its folder (file by file, in
#                  name order), as if written with --run and --expect (examples/gallery)
#   --expect COND  an `execute` condition that must come true (repeatable), e.g.
#                  'if score #tiny_hollow.lamp_lit tiny_hollow.state matches 1'
# In --run and --expect, `{chest}` is the first container's position from the build report
# (never a hardcoded coordinate), e.g. 'if items block {chest} container.* minecraft:emerald',
# and `{box:ID}` the box of the element with `id="ID"`, e.g. 'if entity @e[{box:pips_house}]',
# and `{pos:ID}` its low corner as a block position, e.g. 'if data block {pos:oswins_chest} lock'.
# `{sign}` is the first sign that follows the state (a building's re-applied `sign`).
# `{door}` is the first doorway a script locks (`lock_doors()`) and `{doorstate}` its door as built.
# `{swap:SUFFIX}` is the first block a reactive unit (path ending in SUFFIX) changes, and
# `{swap:SUFFIX:R}` that block in its look R, e.g. 'if block {swap:lamp_post} {swap:lamp_post:1}',
# and `{swaplook:SUFFIX:R}` a condition that every block the unit changes shows look R (block
# states included), e.g. --expect '{swaplook:hall_floor:1}' (checked in parts of 64 blocks).
# `{fog:SUFFIX:F:D}` is a block at the ground of the area with fog whose path ends in SUFFIX and
# its biome at fog step F and dark step D, e.g. --expect 'if biome {fog:lane:6:3}'.
# With --debug the map is built with its debug book (`rmlc build --debug`), and `{debug:LABEL}`
# is the function of the book's line LABEL, `{debugat:LABEL}` where its teleport goes, e.g.
#   --run 'execute as @e[tag=probe] run function {debug:fen_shrine}'
#   --expect 'positioned {debugat:fen_shrine} if entity @e[tag=probe,distance=..1]'
# The tiny map's check (light() sets the state and completes the quest step):
#   scripts/smoke-test.sh --map examples/tiny/map.rml --use \
#       --expect 'if score #tiny_hollow.lamp_lit tiny_hollow.state matches 1' \
#       --expect 'if score #tiny_hollow/map/first_light/parts/lamp.completed tiny_hollow.state matches 1'
#
# With --world DIR the map is one somebody else made (scripts/net-server.sh): DIR/world, with its
# build report in DIR/layout.env. After the checks it types the lines of DIR/console.txt into the
# server's console (a line `WAIT text` waits until the server has said `text`) and leaves the
# server's output in DIR/server.log.
#
# The server runs in a scratch directory (a copy of nothing from the repo except the generated
# world); `server/` only provides server.jar, eula.txt and the bundler's library cache.
#
# Usage: scripts/smoke-test.sh [--world DIR | --map FILE [--debug] [--steps] [--use] [--call ID | --run CMD]... [--expect COND]...]
# Env:   SEED (default 42)
#        CHOICES    passed to `rmlc build --choices` (`chat`, the default, or `dialog`)
#        TIMEOUT    hang guard in seconds for each wait (default 300; a wait that times out
#                   after the machine was suspended means "retry", not "broken")
#        EXPECT_TIMEOUT  the same for each --expect (default TIMEOUT); one that never passes is
#                   noted and the others still checked, so a short one finds them all soon
#        JAVA       Java 25 binary (default: the Minecraft launcher's bundled runtime)
#        SERVER_DIR folder with server.jar + eula.txt (default: server/ of this checkout, or of
#                   the main checkout when run from a git worktree)
#        PORT       server port (default 25591, away from a play server on 25565)
#        MIN_FREE_MB RAM that must be available before starting (default 3072)
#        KEEP=1     keep the scratch directory (world + logs) for inspection
#
# Never downloads anything. At most one smoke server runs at a time machine-wide (lock file in
# the shared git dir).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAP=
MADE=
DEBUG=
USE=
STEPS=
CALLS=()
EXPECTS=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --map) MAP="$(realpath "$2")"; shift 2 ;;
        --world) MADE="$(realpath "$2")"; MAP="$MADE/world"; shift 2 ;;
        --use) USE=1; shift ;;
        --debug) DEBUG=--debug; shift ;;
        --steps) STEPS=1; shift ;;
        --call) CALLS+=("function $2"); shift 2 ;;
        --run) CALLS+=("$2"); shift 2 ;;
        --expect) EXPECTS+=("$2"); shift 2 ;;
        *) echo "usage: $0 [--world DIR | --map FILE [--debug] [--steps] [--use] [--call ID | --run CMD]... [--expect COND]...]" >&2; exit 2 ;;
    esac
done
if [[ -z "$MAP" && ( -n "$USE" || -n "$DEBUG" || -n "$STEPS" || ${#CALLS[@]} -gt 0 || ${#EXPECTS[@]} -gt 0 ) ]]; then
    echo "--debug, --steps, --use, --call, --run and --expect need --map" >&2; exit 2
fi
if [[ -n "$STEPS" ]]; then
    # `// Smoke: run ...` and `// Smoke: expect ...` beside what they check.
    while IFS= read -r line; do
        case "$line" in
            "run "*) CALLS+=("${line#run }") ;;
            "expect "*) EXPECTS+=("${line#expect }") ;;
            *) echo "--steps: not \`run\` or \`expect\`: $line" >&2; exit 2 ;;
        esac
    done < <(cd "$(dirname "$MAP")" && LC_ALL=C sed -n 's|^ *// Smoke: ||p' ./*.rml)
    ((${#EXPECTS[@]})) || { echo "--steps: no \`// Smoke:\` lines next to $MAP" >&2; exit 2; }
fi
SEED="${SEED:-42}"
TIMEOUT="${TIMEOUT:-300}"
EXPECT_TIMEOUT="${EXPECT_TIMEOUT:-$TIMEOUT}"
PORT="${PORT:-25591}"
MIN_FREE_MB="${MIN_FREE_MB:-3072}"
JAVA="${JAVA:-$HOME/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java}"
GIT_COMMON="$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)"
if [[ -z "${SERVER_DIR:-}" ]]; then
    SERVER_DIR="$ROOT/server"
    [[ -f "$SERVER_DIR/server.jar" ]] || SERVER_DIR="$(dirname "$GIT_COMMON")/server"
fi

fail() { echo "SMOKE FAIL: $*" >&2; exit 1; }
# at_chest <text>: `{chest}` replaced by the first container's position, and `{box:ID}` by the
# box of the element with `id="ID"` as selector arguments (`x=..,y=..,z=..,dx=..,dy=..,dz=..`),
# both from the build report.
at_chest() {
    if [[ "$1" == *"{chest}"* && -z "${CHEST:-}" ]]; then fail "{chest} used, but the map has no container"; fi
    local t="${1//\{chest\}/${CHEST:-}}"
    # `{sign}`: the first sign that follows the state (a building's `sign` re-applied).
    if [[ "$t" == *"{sign}"* && -z "${SIGN:-}" ]]; then fail "{sign} used, but the map has no sign that follows the state"; fi
    t="${t//\{sign\}/${SIGN:-}}"
    # `{door}`: the first doorway a script locks; `{doorstate}`: its door as built (lower half).
    if [[ ( "$t" == *"{door}"* || "$t" == *"{doorstate}"* ) && -z "${DOOR:-}" ]]; then fail "{door} used, but no script locks a doorway"; fi
    t="${t//\{door\}/${DOOR:-}}"
    t="${t//\{doorstate\}/${DOOR_STATE:-}}"
    # `{debug:LABEL}`, `{debugat:LABEL}`: a line of the debug book (`--debug`): its function, and
    # where its teleport goes.
    while [[ "$t" =~ \{debug(at)?:([^}]+)\} ]]; do
        local whole="${BASH_REMATCH[0]}" at="${BASH_REMATCH[1]}" label="${BASH_REMATCH[2]}" k found=
        for ((k = 0; k < ${DEBUGS:-0}; k++)); do
            local lv="DEBUG_$k"
            if [[ "${!lv}" == "$label" ]]; then found=$k; break; fi
        done
        [[ -n "$found" ]] || fail "$whole used, but the debug book has no line $label (build with --debug)"
        local key="DEBUG_${found}_FN"
        if [[ -n "$at" ]]; then key="DEBUG_${found}_AT"; fi
        [[ -n "${!key:-}" ]] || fail "$whole: the line $label has no teleport"
        t="${t//"$whole"/${!key}}"
    done
    while [[ "$t" =~ \{box:([A-Za-z0-9_]+)\} ]]; do
        local id="${BASH_REMATCH[1]}" var="BOX_${BASH_REMATCH[1]}"
        [[ -n "${!var:-}" ]] || fail "{box:$id} used, but the build report has no element with id=\"$id\""
        t="${t//\{box:$id\}/${!var}}"
    done
    # `{pos:ID}`: the low corner of that box as a block position (`x y z`), e.g. a container's.
    while [[ "$t" =~ \{pos:([A-Za-z0-9_]+)\} ]]; do
        local id="${BASH_REMATCH[1]}" var="BOX_${BASH_REMATCH[1]}"
        [[ -n "${!var:-}" ]] || fail "{pos:$id} used, but the build report has no element with id=\"$id\""
        [[ "${!var}" =~ ^x=(-?[0-9]+),y=(-?[0-9]+),z=(-?[0-9]+), ]] || fail "{pos:$id}: can't read ${!var}"
        t="${t//\{pos:$id\}/${BASH_REMATCH[1]} ${BASH_REMATCH[2]} ${BASH_REMATCH[3]}}"
    done
    # `{swap:SUFFIX}`: the first block the reactive unit whose path ends in SUFFIX changes;
    # `{swap:SUFFIX:R}`: that block in the unit's look R (0 is the first variant's).
    while [[ "$t" =~ \{swap:([^}:]+)(:([0-9]+))?\} ]]; do
        local whole="${BASH_REMATCH[0]}" suffix="${BASH_REMATCH[1]}" look="${BASH_REMATCH[3]}" k found=
        for ((k = 0; k < ${SWAPS:-0}; k++)); do
            local pv="SWAP_$k"
            if [[ "${!pv}" == *"$suffix" ]]; then found=$k; break; fi
        done
        [[ -n "$found" ]] || fail "$whole used, but the build report has no reactive unit ending in $suffix"
        local at="SWAP_${found}_AT" states="SWAP_${found}_STATES" rep
        if [[ -n "$look" ]]; then
            read -r -a arr <<<"${!states}"
            rep="${arr[$look]:-}"
            [[ -n "$rep" ]] || fail "$whole: the unit has no look $look"
        else
            rep="${!at}"
        fi
        t="${t//"$whole"/$rep}"
    done
    while [[ "$t" =~ \{swaplook:([^}:]+):([0-9]+)\} ]]; do
        local whole="${BASH_REMATCH[0]}" suffix="${BASH_REMATCH[1]}" look="${BASH_REMATCH[2]}" k found=
        for ((k = 0; k < ${SWAPS:-0}; k++)); do
            local pv="SWAP_$k"
            if [[ "${!pv}" == *"$suffix" ]]; then found=$k; break; fi
        done
        [[ -n "$found" ]] || fail "$whole used, but the build report has no reactive unit ending in $suffix"
        local lv="SWAP_${found}_LOOK_${look}"
        [[ -n "${!lv:-}" ]] || fail "$whole: the unit has no look $look"
        t="${t//"$whole"/${!lv}}"
    done
    # `{fog:SUFFIX:F:D}`: a block at the ground of the area with fog whose path ends in SUFFIX,
    # and the biome it has at fog step F and dark step D (its base biome at 0 and 0), e.g.
    # --expect 'if biome {fog:lane:6:3}'.
    while [[ "$t" =~ \{fog:([^}:]+):([0-9]+):([0-9]+)\} ]]; do
        local whole="${BASH_REMATCH[0]}" suffix="${BASH_REMATCH[1]}" f="${BASH_REMATCH[2]}" d="${BASH_REMATCH[3]}" k found=
        for ((k = 0; k < ${FOGS:-0}; k++)); do
            local pv="FOG_$k"
            if [[ "${!pv}" == *"$suffix" ]]; then found=$k; break; fi
        done
        [[ -n "$found" ]] || fail "$whole used, but the build report has no area with fog ending in $suffix"
        local at="FOG_${found}_AT" base="FOG_${found}_BASE" biome
        if [[ "$f$d" == 00 ]]; then
            biome="${!base}"
        else
            biome="${!base}"
            biome="$NAMESPACE:fog/${biome#minecraft:}/f${f}_d${d}"
        fi
        t="${t//"$whole"/${!at} $biome}"
    done
    printf '%s' "$t"
}

[[ -f "$SERVER_DIR/server.jar" ]] || fail "missing $SERVER_DIR/server.jar (the user copies it in by hand)"
grep -qx 'eula=true' "$SERVER_DIR/eula.txt" 2>/dev/null || fail "EULA not accepted in $SERVER_DIR/eula.txt (the user's decision)"
[[ -x "$JAVA" ]] || fail "Java 25 not found at $JAVA (set JAVA=...)"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/rml-smoke.XXXXXX")"
SERVER_PID=
cleanup() {
    if [[ -n "$SERVER_PID" ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
        kill "$SERVER_PID" 2>/dev/null || true
        for _ in $(seq 1 20); do kill -0 "$SERVER_PID" 2>/dev/null || break; sleep 0.5; done
        kill -9 "$SERVER_PID" 2>/dev/null || true
    fi
    exec 3>&- 2>/dev/null || true
    if [[ "${KEEP:-}" == 1 ]]; then echo "== kept $WORK"; else rm -rf "$WORK"; fi
}
trap cleanup EXIT

if [[ -n "$MADE" ]]; then
    cp -r "$MADE/world" "$WORK/world"
    cp "$MADE/layout.env" "$WORK/layout.env"
else
echo "== build and generate (seed $SEED)"
(cd "$ROOT" && cargo build --offline -q)
RMLC="$ROOT/target/debug/rmlc"
if [[ -n "$MAP" ]]; then
    generate() { "$RMLC" build "$MAP" --out "$1" --seed "$SEED" --choices "${CHOICES:-chat}" $DEBUG; }
else
    generate() { "$RMLC" demo-world --out "$1" --seed "$SEED"; }
fi
generate "$WORK/world" >"$WORK/layout.env"
# Same folder name both times: it is part of the output (server.properties' level-name).
generate "$WORK/again/world" >/dev/null 2>&1
diff -r "$WORK/world" "$WORK/again/world" >/dev/null || fail "two runs with seed $SEED wrote different worlds"
rm -rf "$WORK/again"
fi
# Positions come from the generator, never hardcoded (KEY="x y z" / KEY='text' lines).
# shellcheck disable=SC1091
source "$WORK/layout.env"
grep -v '^SWAP_[0-9]*_LOOK_' "$WORK/layout.env" # (whole looks are long: for {swaplook:...})

# Machine-wide guards: one smoke server at a time, and enough free RAM (running the machine out
# of memory breaks the user's other programs).
LOCK="$GIT_COMMON/smoke-test.lock"
exec 9>"$LOCK"
echo "== waiting for smoke-test lock ($LOCK)"
flock -w "${LOCK_TIMEOUT:-1800}" 9 || fail "another smoke test held the lock too long"
free_mb() { awk '/MemAvailable/ {print int($2/1024)}' /proc/meminfo; }
for _ in $(seq 1 90); do
    (( $(free_mb) >= MIN_FREE_MB )) && break
    echo "== only $(free_mb) MB RAM available (need $MIN_FREE_MB); waiting"
    sleep 10
done
(( $(free_mb) >= MIN_FREE_MB )) || fail "not enough free RAM ($(free_mb) MB < $MIN_FREE_MB MB); close something and retry"

cp "$SERVER_DIR/eula.txt" "$WORK/eula.txt"
# The server.properties the compiler recommends, used the way a host would (copied next to
# server.jar), plus test-only settings. The world folder is `world`, so level-name must match.
EXAMPLE="$WORK/world/server.properties.example"
[[ -f "$EXAMPLE" ]] || fail "the world has no server.properties.example"
grep -qx 'level-name=world' "$EXAMPLE" || { cat "$EXAMPLE"; fail "server.properties.example: level-name is not the world folder"; }
grep -qx 'gamemode=adventure' "$EXAMPLE" || { cat "$EXAMPLE"; fail "server.properties.example: gamemode is not adventure"; }
TEST_ONLY="server-ip=127.0.0.1
server-port=$PORT
max-tick-time=-1
online-mode=false
enable-rcon=false
enable-query=false
max-players=1
view-distance=4
simulation-distance=4
pause-when-empty-seconds=-1"
# A test-only line must not override a recommended one, or the test checks something hosts don't get.
while IFS='=' read -r key _; do
    if grep -q "^$key=" "$EXAMPLE"; then fail "test-only setting $key overrides the recommended one"; fi
done <<<"$TEST_ONLY"
{ cat "$EXAMPLE"; printf '\n# Smoke test only:\n%s\n' "$TEST_ONLY"; } >"$WORK/server.properties"

FIFO="$WORK/stdin"
OUT="$WORK/stdout.log"
mkfifo "$FIFO"
echo "== start server in $WORK"
# bundlerRepoDir: the bundler unpacks its libraries into server/ once instead of every run.
(cd "$WORK" && exec "$JAVA" -Xmx2G -DbundlerRepoDir="$SERVER_DIR" -jar "$SERVER_DIR/server.jar" nogui <"$FIFO" >"$OUT" 2>&1) &
SERVER_PID=$!
exec 3>"$FIFO" # keep the server's stdin open until we close it
send() { echo "$1" >&3; }

# wait_for <regex>: wait until the server output matches (hang guard: TIMEOUT seconds).
wait_for() {
    local i
    for ((i = 0; i < TIMEOUT * 2; i++)); do
        grep -qE "$1" "$OUT" && return 0
        kill -0 "$SERVER_PID" 2>/dev/null || { cat "$OUT"; fail "server exited while waiting for: $1"; }
        sleep 0.5
    done
    cat "$OUT"
    fail "timed out after ${TIMEOUT}s waiting for: $1 (if the machine was suspended, retry)"
}
# check <name> <execute-condition...>: the server says smoke:<name> once the condition holds.
# Re-sent every half second, so conditions that need loading or game ticks can come true.
check() {
    local name="$1" cond="$2" shown="${3:+  $3}" i tries=$((TIMEOUT * 2))
    if [[ -n "${SOFT:-}" ]]; then tries=$((EXPECT_TIMEOUT * 2)); fi
    for ((i = 0; i < tries; i++)); do
        send "execute $cond run say smoke:$name"
        sleep 0.5
        # Match only the `say` output: a command error echoes the command text, ending in <--[HERE].
        grep -qE "\\[Server\\] smoke:$name\$" "$OUT" && { echo "   ok  $name$shown"; return 0; }
        kill -0 "$SERVER_PID" 2>/dev/null || { cat "$OUT"; fail "server exited during check $name"; }
    done
    # A script's condition: note it and go on, so one run tells everything that is wrong.
    if [[ -n "${SOFT:-}" ]]; then
        echo "   FAILED  $name$shown: never passed: execute $cond"
        return 1
    fi
    fail "check $name never passed: execute $cond"
}

wait_for 'Done \([0-9.]+s\)!'
echo "== server up; checking"

send "datapack list"
wait_for 'data pack\(s\) enabled'
grep -E 'data pack\(s\) enabled' "$OUT" | grep -qF "[$PACK_ID" || { grep -E 'data pack' "$OUT"; fail "datapack $PACK_ID is not enabled"; }
echo "   ok  datapack enabled"
send "seed"
wait_for 'Seed: \['
grep -qF "Seed: [$SEED]" "$OUT" || { grep -F 'Seed: [' "$OUT"; fail "world seed is not $SEED"; }
echo "   ok  seed"

if [[ -n "$MAP" ]]; then
    # The compiled map's load function marks it as loaded (handlers aren't compiled yet).
    check loaded_ok "if score $LOADED_HOLDER $LOADED_OBJECTIVE matches 1"
    send "execute store result score #advance_time $LOADED_OBJECTIVE run gamerule advance_time"
    check advance_time_off "if score #advance_time $LOADED_OBJECTIVE matches 0"
    send "execute store result score #spawn_mobs $LOADED_OBJECTIVE run gamerule spawn_mobs"
    check spawn_mobs_off "if score #spawn_mobs $LOADED_OBJECTIVE matches 0"

    # Load the ground (strips at most 256 chunks each: forceload takes no more per command)
    # and one chunk well outside it.
    read -r GX0 _ GZ0 <<<"$GROUND_MIN"
    read -r GX1 GY GZ1 <<<"$GROUND_MAX"
    OUTSIDE="$((GX1 + 200)) $GY $GZ0"
    ZCHUNKS=$(( (GZ1 >> 4) - (GZ0 >> 4) + 1 ))
    # (one chunk less than fits, as a strip that doesn't start on a chunk border spans one more)
    STRIP=$(( 16 * (256 / ZCHUNKS > 1 ? 256 / ZCHUNKS - 1 : 1) ))
    for ((x = GX0; x <= GX1; x += STRIP)); do
        send "forceload add $x $GZ0 $((x + STRIP - 1 < GX1 ? x + STRIP - 1 : GX1)) $GZ1"
    done
    send "forceload add $((GX1 + 200)) $GZ0"
    check ground_loaded "if loaded $SPAWN if loaded $GROUND_MIN if loaded $GROUND_MAX"
    check floor_ok "if block $FLOOR $FLOOR_BLOCK if block $SPAWN minecraft:air"
    check heightmap_ok "positioned $SPAWN positioned over motion_blocking if block ~ ~-1 ~ $FLOOR_BLOCK"
    # The first thing of each kind the build report lists (when the map has one).
    # Blocks with their (turned) states, e.g. a chest facing the road.
    if [[ -n "${BLOCK:-}" ]]; then check block_ok "if block $BLOCK $BLOCK_STATE"; fi
    if [[ -n "${CHEST:-}" ]]; then check container_ok "if block $CHEST $CHEST_STATE"; fi
    if [[ -n "${BUILT:-}" ]]; then check built_ok "if block $BUILT $BUILT_STATE"; fi
    if [[ -n "${ENTITY:-}" ]]; then check entity_ok "positioned $ENTITY if entity @e[type=$ENTITY_ID,tag=$NAMESPACE,dx=0,dy=0,dz=0]"; fi
    if [[ -n "${MARKER:-}" ]]; then check marker_ok "if block $MARKER minecraft:oak_sign if data block $MARKER front_text{messages:[\"$MARKER_LINE\"]}"; fi
    check void_ok "if loaded $OUTSIDE if biome $OUTSIDE minecraft:the_void if block $OUTSIDE minecraft:air"
    # The scripts' click box over the first element with a `use`/`talk` handler.
    if [[ -n "${INTERACTION:-}" ]]; then
        check interaction_ok "positioned $INTERACTION if entity @e[type=minecraft:interaction,tag=$INTERACTION_TAG,distance=..2]"
    fi
    # Runtime scripts: run handlers and functions from the console, then wait for conditions
    # (re-checked every half second, so functions that wait get their game ticks).
    if [[ -n "$USE" ]]; then
        [[ -n "${USE_FUNCTION:-}" ]] || fail "--use: the map has no use/talk handler"
        send "function $USE_FUNCTION"
        echo "   ran $USE_FUNCTION ($USE_EVENT on $USE_ELEMENT)"
    fi
    for c in "${CALLS[@]}"; do
        c="$(at_chest "$c")"
        send "$c"
        echo "   ran $c"
    done
    i=0
    SOFT=1
    broken=0
    for cond in "${EXPECTS[@]}"; do
        i=$((i + 1))
        # A condition in parts (`{swaplook:...}` is too long for one command): each must pass.
        full="$(at_chest "$cond")"
        if [[ "$full" == *" | "* ]]; then
            j=0
            while [[ -n "$full" ]]; do
                j=$((j + 1))
                part="${full%% | *}"
                if [[ "$part" == "$full" ]]; then full=; else full="${full#* | }"; fi
                check "script_${i}_$j" "$part" >/dev/null || { part=; break; }
            done
            if [[ -n "$part" ]]; then
                echo "   ok  script_$i ($j parts)  $cond"
            else
                echo "   FAILED  script_$i, part $j: never passed: $cond"
                broken=$((broken + 1))
            fi
        else
            check "script_$i" "$full" "$cond" || broken=$((broken + 1))
        fi
    done
    SOFT=
    if ((broken)); then
        grep -F -B1 '<--[HERE]' "$OUT" | sort -u | head -40 || true
        fail "$broken of ${#EXPECTS[@]} script conditions never passed"
    fi
else
    grep -qF "Hello from the RML demo datapack (seed $SEED)" "$OUT" || fail "load function did not say hello"
    echo "   ok  load function ran"
    # The tick function counts game ticks (no wall-clock assumption).
    check tick_ok "if score $TICK_HOLDER $TICK_OBJECTIVE matches 20.."
    # Game rules from game_rules.dat (query results: 1 = true, 0 = false).
    send "execute store result score #advance_time $TICK_OBJECTIVE run gamerule advance_time"
    check advance_time_off "if score #advance_time $TICK_OBJECTIVE matches 0"

    # Load the platform and one chunk far outside it (generated by the game: must be void).
    read -r PX0 _ PZ0 <<<"$PLATFORM_MIN"
    read -r PX1 _ PZ1 <<<"$PLATFORM_MAX"
    read -r OX _ OZ <<<"$OUTSIDE"
    send "forceload add $PX0 $PZ0 $PX1 $PZ1"
    send "forceload add $OX $OZ"
    check platform_loaded "if loaded $SPAWN if loaded $PLATFORM_MIN if loaded $PLATFORM_MAX"
    check floor_ok "if block $FLOOR $FLOOR_BLOCK if block $SPAWN minecraft:air"
    # Heightmaps are left out of our chunks; the game must have computed them on load.
    check heightmap_ok "positioned $SPAWN positioned over motion_blocking if block ~ ~-1 ~ $FLOOR_BLOCK"
    check chest_ok "if block $CHEST minecraft:chest[facing=west] if data block $CHEST Items[{id:\"$CHEST_ITEM\",Slot:13b}]"
    check sign_ok "if block $SIGN minecraft:oak_sign if data block $SIGN front_text{messages:[\"$SIGN_LINE\"]}"
    check desert_ok "if biome $DESERT minecraft:desert"
    check plains_ok "if biome $PLAINS minecraft:plains"
    check villager_ok "positioned $VILLAGER if entity @e[type=minecraft:villager,tag=$NPC_TAG,name=\"$VILLAGER_NAME\",dx=0,dy=0,dz=0]"
    check void_ok "if loaded $OUTSIDE if biome $OUTSIDE minecraft:the_void if block $OUTSIDE minecraft:air"
fi

if [[ -n "$MADE" ]]; then
    echo "== type $MADE/console.txt"
    while IFS= read -r line; do
        case "$line" in
            "WAIT "*) wait_for "\\[Server\\] ${line#WAIT }\$"; echo "   ok  ${line#WAIT }" ;;
            *) send "$line" ;;
        esac
    done <"$MADE/console.txt"
fi

send "say smoke:checks_done"
wait_for 'smoke:checks_done'
send "stop"
exec 3>&-
for ((i = 0; i < TIMEOUT * 2; i++)); do
    kill -0 "$SERVER_PID" 2>/dev/null || break
    sleep 0.5
done
kill -0 "$SERVER_PID" 2>/dev/null && fail "server did not stop within ${TIMEOUT}s"
wait "$SERVER_PID" || fail "server exited with status $?"
SERVER_PID=
if [[ -n "$MADE" ]]; then cp "$OUT" "$MADE/server.log"; fi

echo "== scan log"
# Expected on a local offline test server; "Can't keep up" only reflects machine load.
IGNORE='OFFLINE/INSECURE MODE|make no attempt to authenticate|hackers to connect|set "online-mode" to "true"|Can.t keep up! Is the server overloaded'
problems="$(grep -E '/(WARN|ERROR|FATAL)\]' "$OUT" | grep -vE "$IGNORE" || true)"
[[ -z "$problems" ]] || { echo "$problems" >&2; fail "unexpected warnings or errors in the server log"; }
if grep -qE 'Falling back to the default|Unable to read|Exception|Couldn.t load|Failed to' "$OUT"; then
    grep -nE 'Falling back to the default|Unable to read|Exception|Couldn.t load|Failed to' "$OUT" >&2
    fail "load problem reported"
fi
if grep -qF '<--[HERE]' "$OUT"; then
    grep -nF -B1 '<--[HERE]' "$OUT" >&2
    fail "a console command did not parse"
fi
grep -E 'Hello from|Seed: |data pack\(s\) enabled|Done \(' "$OUT"
echo "SMOKE OK: ${MAP:-demo world}, seed $SEED, $PACK_ID enabled, checked blocks/block entities/entities/game rules${EXPECTS:+, ${#EXPECTS[@]} script condition(s)}, log clean"
