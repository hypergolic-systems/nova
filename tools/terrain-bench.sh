#!/usr/bin/env bash
# How long KSP's frames take over the ground, Nova's or stock's, on whatever
# machine its KSP runs:
#   tools/terrain-bench.sh [data dir of the server KSP is attached to]
# (default nova-data/laptop). Open a new sandbox game first and be anywhere in
# it (not in the main menu): the script flies a vessel of its own to each
# place, since the camera must be beside the vessel (HeldCamera.cs), and stops
# the clock there. It gives back the camera, KSP's limits on the frame rate
# and the clock when it ends, however it ends. Some five minutes. Run it
# once as it is and once with NOVA_TERRAIN=ksp, at the same window size and
# settings.
set -euo pipefail
cd "$(dirname "$0")/.."
data="${1:-nova-data/laptop}"
# The longest wait for a scene, and for the ground of one view to be ready, s.
scene_wait=600 ground_wait=120
cargo build -q --release --bin nova-dbg
dbg() { target/release/nova-dbg --data-dir "$data" "$@" < /dev/null; }
call() { # op k=v...
  local op=$1 a=""
  shift
  for kv in "$@"; do a+="{\"${kv%%=*}\", \"${kv#*=}\"}, "; done
  dbg ksp "Nova.Client.TestHooks.Call(\"$op\", new Dictionary<string, object> { $a })"
}
control() { dbg control "$1" > /dev/null; }
field() { python3 -c "import json, sys; print(json.load(sys.stdin)['$1'])"; }
until_ksp() { # what, a C# condition: waits until KSP says it is so
  local end=$((SECONDS + scene_wait))
  until [ "$(dbg ksp "$2" 2> /dev/null || true)" = true ]; do
    if [ $SECONDS -ge $end ]; then echo "terrain-bench: gave up after $scene_wait s waiting for $1" >&2; exit 1; fi
    sleep 1
  done
}
give_back() {
  trap - EXIT INT TERM
  local bad=0
  call planet_look on=false > /dev/null || bad=1
  call frame_times on=false > /dev/null || bad=1
  control '{"set_warp": {"rate": 1}}' || bad=1
  control '{"set_paused": {"paused": false}}' || bad=1
  if [ $bad = 1 ]; then echo "terrain-bench: could not give everything back (is KSP still attached?): restart KSP before playing" >&2; fi
}
trap give_back EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# In a game?
scene=$(dbg ksp 'HighLogic.LoadedScene.ToString()')
case "$scene" in
  *SPACECENTER* | *FLIGHT* | *TRACKSTATION* | *EDITOR*) ;;
  *) echo "terrain-bench: KSP is at $scene: open a new sandbox game first" >&2; exit 1 ;;
esac
call frame_times on=true > /dev/null
# It answers null until a frame has passed.
until first=$(call frame_times) && [ "$first" != null ]; do sleep 1; done
nova=$(field nova_terrain <<< "$first")
# The same kinds of place: the space centre, and the foot of a mountain. Each
# with the camera's place and heading, then level ground beside it to stand on.
if [ "$nova" = True ]; then
  mountain="-1.651 -130.329 300 -1.771781 -130.282924"
else
  mountain="-30.670 -12.757 300 -30.740931 -12.722827"
fi
echo "Nova's ground: $nova"
printf '%-14s %8s %10s %8s %9s\n' place height 'median ms' '95 % ms' 'worst ms'
while read -r name lat lon heading vlat vlon; do
  control '{"set_paused": {"paused": false}}'
  call planet_look on=false > /dev/null
  control '{"request_scene": {"scene": "SCENE_TRACKING_STATION"}}'
  until_ksp "the tracking station" 'HighLogic.LoadedScene == GameScenes.TRACKSTATION && !HighLogic.LoadedSceneIsFlight && UnityEngine.Object.FindObjectOfType<KSP.UI.Screens.SpaceTracking>() != null'
  sleep 5
  # By day: shadows cost time too.
  sun="90.0 - Vector3d.Angle(FlightGlobals.Bodies[0].position - FlightGlobals.GetHomeBody().position, FlightGlobals.GetHomeBody().GetSurfaceNVector($vlat, $vlon))"
  if [ "$(dbg ksp "$sun > 25.0")" != true ]; then
    control '{"set_warp": {"rate": 1000}}'
    until_ksp "daylight at the $name" "$sun > 25.0"
    control '{"set_warp": {"rate": 1}}'
  fi
  # Nova's server knows its own ground; stock's it is told, and a metre above it.
  high=0
  if [ "$nova" != True ]; then
    high=$(dbg ksp "FlightGlobals.GetHomeBody().pqsController.GetSurfaceHeight(FlightGlobals.GetHomeBody().GetRelSurfaceNVector($vlat, $vlon)) - FlightGlobals.GetHomeBody().Radius + 1.0" | tail -n1)
  fi
  control "$(python3 -c "
import json, math
print(json.dumps({'dev_place': {'craft': 'slice', 'name': 'Bench, $name', 'activate': True, 'surface': {
  'body': 1, 'latitude': math.radians($vlat), 'longitude': math.radians($vlon), 'altitude': float('$high')}}}))")"
  control '{"request_scene": {"scene": "SCENE_FLIGHT"}}'
  until_ksp "the flight at the $name" "HighLogic.LoadedSceneIsFlight && FlightGlobals.ready && FlightGlobals.ActiveVessel.vesselName == \"Bench, $name\""
  # Stock's loading picture stays 400 frames before a vessel that is on rails,
  # as all of Nova's are: seconds on a graphics card, a quarter of an hour on
  # llvmpipe. The scene is ready: take it down.
  dbg ksp 'foreach (var m in UnityEngine.Object.FindObjectsOfType<LoadingBufferMask>()) { m.StopAllCoroutines(); typeof(LoadingBufferMask).GetMethod("Hide", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).Invoke(m, null); }' > /dev/null
  sleep 3
  control '{"set_paused": {"paused": true}}'
  away=$(dbg ksp "(FlightGlobals.ActiveVessel.GetWorldPos3D() - FlightGlobals.GetHomeBody().GetWorldSurfacePosition($lat, $lon, FlightGlobals.ActiveVessel.altitude)).magnitude / 1000.0" | tail -n1)
  high_sun=$(dbg ksp "$sun" | tail -n1)
  printf '%s: the vessel stands %.1f km from the place, the Sun %.0f degrees up\n' "$name" "$away" "$high_sun"
  for above in 2 300 3000 20000; do
    call planet_look latitude=$lat longitude=$lon above=$above heading=$heading pitch=-10 > /dev/null
    waited=$SECONDS note=""
    if [ "$nova" = True ]; then
      # Nothing still to come, three times running: the first looks may be of the view before.
      still=0
      while [ $still -lt 3 ]; do
        sleep 1
        coming=$(call planet | field waiting_for)
        if [ "$coming" = 0 ]; then still=$((still + 1)); else still=0; fi
        if [ $((SECONDS - waited)) -ge $ground_wait ]; then note="NOT SETTLED: $coming patches still to come after $ground_wait s"; break; fi
      done
    else
      # Stock's says nothing of the kind: its quads, until their number stands.
      still=0 before=""
      while [ $still -lt 5 ]; do
        sleep 1
        now=$(dbg ksp 'FlightGlobals.GetHomeBody().pqsController.GetComponentsInChildren<PQ>(true).Length' | tail -n1)
        if [ "$now" = "$before" ]; then still=$((still + 1)); else still=0; fi
        before=$now
        if [ $((SECONDS - waited)) -ge $ground_wait ]; then note="NOT SETTLED: stock is still building quads after $ground_wait s"; break; fi
      done
    fi
    waited=$((SECONDS - waited))
    call frame_times > /dev/null
    # Six seconds; a machine that draws too few frames in them is given longer.
    for window in 6 30 60; do
      sleep $window
      times=$(call frame_times)
      if [ "$times" != null ] && [ "$(field frames <<< "$times")" -ge 20 ]; then break; fi
    done
    if [ "$times" = null ]; then echo "terrain-bench: no frame in $window s" >&2; exit 1; fi
    python3 -c "
import json, sys
d = json.load(sys.stdin)
print('%-14s %6d m %10.1f %8.1f %9.1f   %s, %s; %d frames; ready after %d s' % ('$name', $above, d['median_ms'], d['ms_95'], d['worst_ms'], d['device'], d['screen'], d['frames'], $waited))" <<< "$times"
    if [ -n "$note" ]; then echo "    $note"; fi
    if [ "$nova" = True ]; then
      call planet | python3 -c "
import json, sys
d = json.load(sys.stdin)
print('%25s %d patches, %.1f M triangles, %.0f MB, %d still to come; Nova\'s own work %.2f ms a frame (median)' % ('', d['drawn'], d['triangles'] / 1e6, d['mesh_mb'], d['waiting_for'], d['median_ms']))"
    fi
  done
done <<< "space-centre -0.0972 -74.52 270 -0.122309 -74.593429
mountain $mountain"
