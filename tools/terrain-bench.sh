#!/usr/bin/env bash
# How long KSP's frames take over the ground, Nova's or stock's, on whatever
# machine its KSP runs:
#   tools/terrain-bench.sh [data dir of the server KSP is attached to]
# (default nova-data/laptop). Have any vessel in flight on Kerbin first. It
# moves the camera for about four minutes, then gives it back. KSP's own
# limits on the frame rate are off meanwhile. Run it once with NOVA_TERRAIN=nova
# and once without, at the same window size and settings.
set -euo pipefail
cd "$(dirname "$0")/.."
data="${1:-nova-data/laptop}"
dbg() { cargo run -q --release --bin nova-dbg -- --data-dir "$data" ksp "$1" < /dev/null; }
call() { # op k=v...
  local op=$1 a=""
  shift
  for kv in "$@"; do a+="{\"${kv%%=*}\", \"${kv#*=}\"}, "; done
  dbg "Nova.Client.TestHooks.Call(\"$op\", new Dictionary<string, object> { $a })"
}
call frame_times on=true > /dev/null
nova=$(sleep 1; call frame_times | grep -o '"nova_terrain":[a-z]*' | cut -d: -f2)
# The same kinds of place: the space centre, and the foot of a mountain.
if [ "$nova" = true ]; then mountain="-25.856 -134.199 240"; else mountain="-30.670 -12.757 300"; fi
echo "Nova's ground: $nova"
printf '%-14s %8s %10s %8s %9s\n' place height 'median ms' '95 % ms' 'worst ms'
while read -r name lat lon heading; do
  for above in 2 300 3000 20000; do
    call planet_look latitude=$lat longitude=$lon above=$above heading=$heading pitch=-10 > /dev/null
    sleep 20
    call frame_times > /dev/null
    sleep 6
    call frame_times | python3 -c "
import json, sys
d = json.load(sys.stdin)
print('%-14s %6d m %10.1f %8.1f %9.1f   %s, %s' % ('$name', $above, d['median_ms'], d['ms_95'], d['worst_ms'], d['device'], d['screen']))"
    [ "$nova" = true ] && call planet | python3 -c "
import json, sys
d = json.load(sys.stdin)
print('%25s %d patches, %.1f M triangles, %.0f MB, %d still to come; Nova\'s own work %.2f ms a frame (median)' % ('', d['drawn'], d['triangles'] / 1e6, d['mesh_mb'], d['waiting_for'], d['median_ms']))" || true
  done
done <<< "space-centre -0.0972 -74.52 270
mountain $mountain"
call planet_look on=false > /dev/null
call frame_times on=false > /dev/null
