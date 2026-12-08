#!/usr/bin/env bash
# Play-test a map: build it into a fresh world, put it in server/, and run the 26.4 server in the
# foreground with its interactive console. Connect from the Minecraft client to "localhost".
# Type "stop" (or press Ctrl+C) to quit; rerun the script after changing the sources (the play
# world is rebuilt every time, so nothing you do in it is kept).
#
# Usage: scripts/play.sh [MAP] [--creative] [--debug]
#   MAP          root .rml file (default: examples/tiny/map.rml)
#   --creative   play in creative mode, to fly around and inspect (the map's own difficulty: peaceful
#                would remove its hostile mobs, and mobs leave creative players alone)
#   --debug      build with the debug book (teleports, events, state; docs/SCRIPT.md "Debug build")
#   --world DIR  use this ready-made world folder instead of building a map (scripts/experiments.sh)
# Env:   SEED (default 42), JAVA (default: the launcher's bundled Java 25), PORT (default 25565),
#        SERVER_DIR  folder with server.jar and eula.txt (default: server/)
#        RUN_DIR     folder the server runs in: its settings, logs and the world (default: SERVER_DIR)
#        PLAY_LOCK   lock file that allows one session at a time (default: in the shared git folder)
#
# Needs server/server.jar and server/eula.txt (eula=true), both provided by the user by hand.
# This script never downloads anything.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SERVER="$(realpath -m "${SERVER_DIR:-$ROOT/server}")"
RUN="$(realpath -m "${RUN_DIR:-$SERVER}")"
SEED="${SEED:-42}"
PORT="${PORT:-25565}"
JAVA="${JAVA:-$HOME/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java}"
LEVEL=play_world
BUILD_OUT="$ROOT/out/play/$LEVEL"

MAP="examples/tiny/map.rml"
CREATIVE=false
DEBUG=
WORLD=
while [[ $# -gt 0 ]]; do
    case "$1" in
        --creative) CREATIVE=true ;;
        --debug) DEBUG=--debug ;;
        --world) WORLD="${2:?--world needs a folder}"; shift ;;
        -*) echo "unknown option: $1" >&2; exit 2 ;;
        *) MAP="$1" ;;
    esac
    shift
done

fail() { echo "PLAY FAIL: $*" >&2; exit 1; }

[[ -f "$SERVER/server.jar" ]] || fail "missing $SERVER/server.jar (the user provides it by hand)"
grep -qx 'eula=true' "$SERVER/eula.txt" 2>/dev/null || fail "EULA not accepted in $SERVER/eula.txt"
[[ -x "$JAVA" ]] || fail "Java 25 not found at $JAVA (set JAVA=...)"
if [[ -n "$WORLD" ]]; then
    [[ -d "$WORLD" ]] || fail "no such world folder: $WORLD"
else
    [[ -f "$ROOT/$MAP" || -f "$MAP" ]] || fail "no such map: $MAP"
fi

# One play session at a time (it owns its folder and port 25565). Smoke tests have their own lock,
# scratch folder and port, so they can run alongside a play session (user, 2026-11-29).
GIT_COMMON="$(cd "$ROOT" && git rev-parse --path-format=absolute --git-common-dir)"
LOCK="${PLAY_LOCK:-$GIT_COMMON/play.lock}"
exec 9>"$LOCK"
flock -n 9 || fail "another play session is running; stop it first"

if [[ -z "$WORLD" ]]; then
    echo "== build $MAP (seed $SEED)"
    rm -rf "$BUILD_OUT"
    mkdir -p "$(dirname "$BUILD_OUT")"
    # The compiler: the one handed over with this version (scripts/hand-over.sh) if its sources are as
    # committed, else compiled here. In a build folder of its own: cargo lets only one build at a time
    # use a folder, and a play session mustn't wait for anyone else's (user, 2026-12-04).
    RMLC="$ROOT/target/ready/rmlc-$("$ROOT/scripts/source-id.sh" "$ROOT" || true)"
    if [[ ! -x "$RMLC" ]]; then
        echo "== compile rmlc (a few minutes after an update)"
        export CARGO_TARGET_DIR="$ROOT/target/play"
        (cd "$ROOT" && cargo build --offline --bin rmlc)
        RMLC="$CARGO_TARGET_DIR/debug/rmlc"
    fi
    echo "== build the world"
    (cd "$ROOT" && time RMLC_STD="$ROOT/std" "$RMLC" build "$MAP" --out "$BUILD_OUT" --seed "$SEED" $DEBUG >/dev/null)
    WORLD="$BUILD_OUT"
fi

echo "== copy world to $RUN/$LEVEL"
mkdir -p "$RUN"
[[ "$RUN" == "$SERVER" ]] || cp "$SERVER/eula.txt" "$RUN/eula.txt"
rm -rf "${RUN:?}/$LEVEL"
cp -r "$WORLD" "$RUN/$LEVEL"

# server.properties: start from what the compiler recommends for this map
# (server.properties.example in the world folder), then local play-test settings.
# Other keys already in that server.properties are kept.
PROPS="$RUN/server.properties"
touch "$PROPS"
set_prop() {
    if grep -q "^$1=" "$PROPS"; then
        sed -i "s|^$1=.*|$1=$2|" "$PROPS"
    else
        echo "$1=$2" >>"$PROPS"
    fi
}
while IFS='=' read -r key value; do
    [[ -z "$key" || "$key" == \#* ]] && continue
    set_prop "$key" "$value"
done <"$WORLD/server.properties.example"
set_prop level-name "$LEVEL"
set_prop server-port "$PORT"
set_prop server-ip 127.0.0.1
# Bound to 127.0.0.1, so offline mode and no whitelist are safe (26.x turns the whitelist on).
set_prop online-mode false
set_prop white-list false
set_prop enable-rcon false
if $CREATIVE; then
    set_prop gamemode creative
    set_prop force-gamemode true
fi

echo "== starting server; connect to localhost:$PORT, type 'stop' to quit"
cd "$RUN"
exec "$JAVA" -Xmx2G -DbundlerRepoDir="$SERVER" -jar "$SERVER/server.jar" nogui
