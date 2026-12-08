#!/usr/bin/env bash
# Client experiments: a flat world with stations that show how some vanilla effects look and feel,
# to be judged in a real Minecraft 26.4 client. Makes the world and runs the 26.4 server in the
# foreground (scripts/play.sh does that). Connect to "localhost"; everything else is on the boards
# in the world. Type "stop" (or press Ctrl+C) to quit. The world is made anew every time.
#
# What each station is for, and where to write down the results: experiments/client/README.md.
#
# Usage: scripts/experiments.sh
# Env:   PORT (default 25565), and JAVA, SERVER_DIR, PLAY_LOCK as in scripts/play.sh. From a git
#        worktree, SERVER_DIR is the main checkout's server/. Only server.jar, eula.txt and the
#        unpacked libraries are used from there: the server runs in RUN_DIR (default
#        out/experiments/server), so the play world and its settings stay as they are.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PORT="${PORT:-25565}"
export RUN_DIR="${RUN_DIR:-$ROOT/out/experiments/server}"
if [[ -z "${SERVER_DIR:-}" ]]; then
    SERVER_DIR="$ROOT/server"
    if [[ ! -f "$SERVER_DIR/server.jar" ]]; then
        SERVER_DIR="$(dirname "$(cd "$ROOT" && git rev-parse --path-format=absolute --git-common-dir)")/server"
    fi
fi
export SERVER_DIR

WORLD="$ROOT/out/experiments/world"
[[ $# -eq 0 ]] || { echo "usage: $0 (no arguments)" >&2; exit 2; }
echo "== make the world of the experiments"
rm -rf "$WORLD"
python3 "$ROOT/experiments/client/make_world.py" "$WORLD" --port "$PORT"
exec "$ROOT/scripts/play.sh" --world "$WORLD" --creative
