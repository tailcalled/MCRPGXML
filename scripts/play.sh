#!/usr/bin/env bash
# Play-test a map: build it into a fresh world, put it in server/, and run the 26.3 server in the
# foreground with its interactive console. Connect from the Minecraft client to "localhost".
# Type "stop" (or press Ctrl+C) to quit; rerun the script after changing the sources (the play
# world is rebuilt every time, so nothing you do in it is kept).
#
# Usage: scripts/play.sh [MAP] [--creative]
#   MAP          root .rml file (default: examples/tiny/map.rml)
#   --creative   play in creative mode with peaceful difficulty, to fly around and inspect
# Env:   SEED (default 42), JAVA (default: the launcher's bundled Java 25), PORT (default 25565).
#
# Needs server/server.jar and server/eula.txt (eula=true), both provided by the user by hand.
# This script never downloads anything.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SERVER="$ROOT/server"
SEED="${SEED:-42}"
PORT="${PORT:-25565}"
JAVA="${JAVA:-$HOME/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java}"
LEVEL=play_world
BUILD_OUT="$ROOT/out/play/$LEVEL"

MAP="examples/tiny/map.rml"
CREATIVE=false
for arg in "$@"; do
    case "$arg" in
        --creative) CREATIVE=true ;;
        -*) echo "unknown option: $arg" >&2; exit 2 ;;
        *) MAP="$arg" ;;
    esac
done

fail() { echo "PLAY FAIL: $*" >&2; exit 1; }

[[ -f "$SERVER/server.jar" ]] || fail "missing $SERVER/server.jar (the user provides it by hand)"
grep -qx 'eula=true' "$SERVER/eula.txt" 2>/dev/null || fail "EULA not accepted in $SERVER/eula.txt"
[[ -x "$JAVA" ]] || fail "Java 25 not found at $JAVA (set JAVA=...)"
[[ -f "$ROOT/$MAP" || -f "$MAP" ]] || fail "no such map: $MAP"

# One Minecraft server at a time on this machine (RAM): share the smoke test's lock, and say so
# instead of waiting, since this is interactive.
GIT_COMMON="$(cd "$ROOT" && git rev-parse --path-format=absolute --git-common-dir)"
LOCK="$GIT_COMMON/smoke-test.lock"
exec 9>"$LOCK"
flock -n 9 || fail "another Minecraft server (a smoke test or a play session) is running; try again when it's done"

echo "== build $MAP (seed $SEED)"
rm -rf "$BUILD_OUT"
mkdir -p "$(dirname "$BUILD_OUT")"
(cd "$ROOT" && cargo run -q --offline -- build "$MAP" --out "$BUILD_OUT" --seed "$SEED" >/dev/null)

echo "== copy world to server/$LEVEL"
rm -rf "${SERVER:?}/$LEVEL"
cp -r "$BUILD_OUT" "$SERVER/$LEVEL"

# server.properties: start from what the compiler recommends for this map
# (server.properties.example in the world folder), then local play-test settings.
# Other keys already in server/server.properties are kept.
PROPS="$SERVER/server.properties"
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
done <"$BUILD_OUT/server.properties.example"
set_prop level-name "$LEVEL"
set_prop server-port "$PORT"
set_prop server-ip 127.0.0.1
# Bound to 127.0.0.1, so offline mode and no whitelist are safe (26.3 turns the whitelist on).
set_prop online-mode false
set_prop white-list false
set_prop enable-rcon false
if $CREATIVE; then
    set_prop gamemode creative
    set_prop difficulty peaceful
    set_prop force-gamemode true
fi

echo "== starting server; connect to localhost:$PORT, type 'stop' to quit"
cd "$SERVER"
exec "$JAVA" -Xmx2G -DbundlerRepoDir="$SERVER" -jar server.jar nogui
