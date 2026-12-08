#!/usr/bin/env bash
# The fog experiment's server: a copy of the Lamplighter play world with the fog datapack, the
# resource pack served on localhost, and the 26.4 server on port 25570, in the background.
#
# Usage: experiments/fog/run.sh start [--fresh]   copy the world (only the first time, or with
#                                                  --fresh), write the packs, start both servers
#        experiments/fog/run.sh stop              stop the Minecraft server and the pack server
#        experiments/fog/run.sh cmd 'COMMAND'     type a command into the server console
#        experiments/fog/run.sh log               follow the server log
#        experiments/fog/run.sh status            is it running?
#
# Env:   RUN_DIR (default out/fog), SERVER_DIR (folder with server.jar, eula.txt and play_world;
#        default: the main checkout's server/), PORT (25570), PACK_PORT (8765), JAVA, FOG_LOCK.
# Holds a lock of its own (RUN_DIR/fog.lock), not the play lock: scripts/play.sh (port 25565) may
# run beside it. Never downloads anything.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HERE="$ROOT/experiments/fog"
GIT_COMMON="$(cd "$ROOT" && git rev-parse --path-format=absolute --git-common-dir)"
RUN="$(realpath -m "${RUN_DIR:-$ROOT/out/fog}")"
SERVER="$(realpath -m "${SERVER_DIR:-$(dirname "$GIT_COMMON")/server}")"
PORT="${PORT:-25570}"
PACK_PORT="${PACK_PORT:-8765}"
JAVA="${JAVA:-$HOME/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java}"
LOCK="${FOG_LOCK:-$RUN/fog.lock}"
WORLD="$RUN/play_world"

fail() { echo "FOG FAIL: $*" >&2; exit 1; }
alive() { [[ -f "$RUN/$1.pid" ]] && kill -0 "$(cat "$RUN/$1.pid")" 2>/dev/null; }

start() {
    local fresh=false
    [[ "${1:-}" == --fresh ]] && fresh=true
    alive server && fail "already running (experiments/fog/run.sh stop)"
    [[ -f "$SERVER/server.jar" ]] || fail "missing $SERVER/server.jar (the user provides it by hand)"
    grep -qx 'eula=true' "$SERVER/eula.txt" 2>/dev/null || fail "EULA not accepted in $SERVER/eula.txt"
    [[ -x "$JAVA" ]] || fail "Java 25 not found at $JAVA"
    mkdir -p "$RUN"
    exec 9>"$LOCK"
    flock -n 9 || fail "another fog server is running; stop it first"
    exec 9>&-

    mkdir -p "$RUN/pack"
    if $fresh || [[ ! -d "$WORLD" ]]; then
        [[ -d "$SERVER/play_world" ]] || fail "no world to copy at $SERVER/play_world"
        echo "== copy $SERVER/play_world"
        rm -rf "$WORLD"
        cp -r "$SERVER/play_world" "$WORLD"
        rm -f "$WORLD/session.lock"
    fi
    echo "== write the packs"
    local sha1
    sha1="$(python3 -I "$HERE/make_pack.py" "$WORLD" "$RUN/pack/fog_rp.zip")"
    cp "$SERVER/eula.txt" "$RUN/eula.txt"
    # The play server's operators (the options are /function commands, which need op).
    for f in ops.json usercache.json; do
        [[ -f "$SERVER/$f" && ! -f "$RUN/$f" ]] && cp "$SERVER/$f" "$RUN/$f"
    done
    cat >"$RUN/server.properties" <<EOF
# Written by experiments/fog/run.sh
level-name=play_world
server-ip=127.0.0.1
server-port=$PORT
online-mode=false
white-list=false
enforce-whitelist=false
enable-rcon=false
gamemode=adventure
force-gamemode=true
difficulty=normal
spawn-protection=0
pause-when-empty-seconds=0
resource-pack=http://127.0.0.1:$PACK_PORT/fog_rp.zip
resource-pack-sha1=$sha1
require-resource-pack=false
resource-pack-prompt={"text":"The fog experiments' resource pack: veils, a grey pumpkin blur, an invisible white boss bar."}
EOF
    echo "== serve the resource pack on 127.0.0.1:$PACK_PORT (sha1 $sha1)"
    alive pack || {
        setsid nohup python3 -I -m http.server "$PACK_PORT" --bind 127.0.0.1 --directory "$RUN/pack" \
            >"$RUN/pack.log" 2>&1 </dev/null &
        echo $! >"$RUN/pack.pid"
    }
    echo "== start the server on 127.0.0.1:$PORT (log: $RUN/logs/latest.log)"
    : >"$RUN/console.in"
    # The server reads its console from console.in (run.sh cmd appends to it) and holds the fog lock.
    (
        cd "$RUN"
        exec setsid nohup bash -c '
            exec 9>"$1"; flock -n 9 || exit 1
            exec "$2" -Xmx2G -DbundlerRepoDir="$3" -jar "$3/server.jar" nogui < <(exec tail -n0 -F console.in 9>&-)
        ' fog-server "$LOCK" "$JAVA" "$SERVER" >"$RUN/stdout.log" 2>&1 </dev/null &
        echo $! >"$RUN/server.pid"
    )
    for _ in $(seq 1 600); do
        grep -q 'Done (' "$RUN/stdout.log" 2>/dev/null && { echo "== ready: connect to localhost"; return 0; }
        alive server || { tail -30 "$RUN/stdout.log"; fail "the server went away"; }
        sleep 0.5
    done
    fail "no 'Done' after 5 minutes (if the machine was suspended, check $RUN/stdout.log)"
}

stop() {
    if alive server; then
        echo stop >>"$RUN/console.in"
        for _ in $(seq 1 120); do alive server || break; sleep 0.5; done
        alive server && kill -- "-$(cat "$RUN/server.pid")" 2>/dev/null || true
        # The console's tail lives in the same session.
        pkill -s "$(cat "$RUN/server.pid")" 2>/dev/null || true
    fi
    alive pack && kill "$(cat "$RUN/pack.pid")" || true
    rm -f "$RUN/server.pid" "$RUN/pack.pid"
    echo "== stopped"
}

case "${1:-}" in
    start) shift; start "$@" ;;
    stop) stop ;;
    cmd) shift; alive server || fail "not running"; echo "$*" >>"$RUN/console.in" ;;
    log) exec tail -F "$RUN/logs/latest.log" ;;
    status) alive server && echo "server running (pid $(cat "$RUN/server.pid"))" || echo "server not running"
            alive pack && echo "pack server running" || echo "pack server not running" ;;
    *) sed -n '2,16p' "$0"; exit 2 ;;
esac
