#!/usr/bin/env bash
# nova-server for KSP on the laptop (`just laptop-server`): on the dev box's
# tailnet address, fixed ports (debug channel 47603), the laptop's token, development commands on,
# the game's rules relaxed for test flights (--debug: immortal crew).
# Rebuilds and restarts it when server/, proto/ or data/ change; a failed
# build keeps the running server. One server per KSP session: when KSP says
# Goodbye the server exits and a fresh one is started.
#
#   tools/laptop-server.sh [gamedata]    (default game-laptop/GameData)
#
# Whose terrain craft stand on is NOVA_TERRAIN's to say, on both sides: `nova`
# for Nova's own planets, unset or `ksp` for KSP's. A KSP set otherwise than
# the server is refused at its main menu, naming both.
#
# Run from the repository root. Ctrl-C stops the server and the loop.
set -uo pipefail

gamedata="${1:-game-laptop/GameData}"
data_dir="nova-data/laptop"
bin="target/release/nova-server"
stamp="target/laptop-server.stamp"

[ -d "$gamedata" ] || { echo "laptop-server: $gamedata does not exist (the laptop's GameData is not synced yet)" >&2; exit 1; }
ip="$(tailscale ip -4 2>/dev/null | head -n1)"
[ -n "$ip" ] || { echo "laptop-server: no tailnet address (is tailscale up?)" >&2; exit 1; }
# The token `just laptop` writes into attach.txt: made once, then reused, so
# that a KSP holding it is not refused after a restart of this loop.
mkdir -p "$data_dir"
[ -s "$data_dir/token" ] || od -An -tx1 -N16 /dev/urandom | tr -d ' \n' > "$data_dir/token"
token="$(cat "$data_dir/token")"

say() { echo "laptop-server: $*"; }

build() {
    mkdir -p "$(dirname "$stamp")"
    touch "$stamp"
    cargo build --release -p nova-server
}

server=""
started=0

start() {
    "$bin" --listen "$ip" --advertise "$ip" --control-port 47600 --topics-port 47601 --token "$token" \
        --debug-port 47603 --realtime-port 47604 --no-parent-watch --linger-secs 86400 --dev-commands --debug --data-dir "$data_dir" \
        --gamedata "$gamedata" --definitions data &
    server=$!
    started=$(date +%s)
    if [ "${NOVA_TERRAIN:-ksp}" = nova ]; then
        say "terrain: Nova's own (NOVA_TERRAIN=nova). KSP must be started with it too: on the Mac, NOVA_TERRAIN=nova KSP.app/Contents/MacOS/KSP"
    else
        say "terrain: KSP's (NOVA_TERRAIN is not set). For Nova's own, set NOVA_TERRAIN=nova here and in KSP's environment"
    fi
    say "started nova-server (pid $server) on $ip:47600, topics ws://$ip:47601/topics, debug $ip:47603; logs $data_dir/nova-server.log and KSP's $data_dir/ksp.log"
}

stop() {
    [ -n "$server" ] || return 0
    kill -TERM "$server" 2>/dev/null
    wait "$server" 2>/dev/null
    server=""
}

trap 'stop; exit 0' INT TERM
trap 'stop' EXIT

build || { echo "laptop-server: the first build failed" >&2; exit 1; }
start

while true; do
    sleep 1
    if ! kill -0 "$server" 2>/dev/null; then
        wait "$server" 2>/dev/null
        code=$?
        server=""
        if [ $(( $(date +%s) - started )) -lt 2 ]; then
            say "nova-server exited at once (code $code); its last log line:"
            tail -n1 "$data_dir/nova-server.log" 2>/dev/null
            say "retrying in 10 s"
            sleep 10
        else
            say "nova-server exited (code $code; KSP's Goodbye ends it): starting a fresh one"
            sleep 1
        fi
        start
        continue
    fi
    changed="$(find server proto data -type f -newer "$stamp" -print -quit 2>/dev/null)"
    if [ -n "$changed" ]; then
        say "$changed changed: rebuilding"
        if build; then
            say "build succeeded: restarting nova-server"
            stop
            start
        else
            say "build FAILED: the running nova-server (pid $server) keeps running"
        fi
    fi
done
