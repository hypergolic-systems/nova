# Sourced by build.sh: what `lava-draw` draws, tmp/terrain-shaders/<name>.png.
# lava_view <name> <sun's height> <its bearing from ahead> <air: 0 or 1>
# "<the lava's instants, s>" <terrain-export's arguments>
both() { # name, instants, terrain-export's arguments: by day and by night
  local name=$1 at=$2; shift 2
  lava_view "$name" 38 60 1     "$at" "$@"
  lava_view "$name-night" -30 60 1     "$at" "$@"
}
both lava-orbit "100" --lat -12.8 --lon -14.4 --alt 80000 --heading -138 --pitch -50
both lava-20km  "100" --lat -16.75 --lon -20.2 --alt 20000 --heading 98 --pitch -42
both lava-3km   "100" --lat -16.93 --lon -18.80 --alt 2700 --heading 95 --pitch -28
both lava-300m  "100" --lat -16.905 --lon -18.655 --alt 300 --heading 40 --pitch -30
both lava-2m    "100" --lat -16.8839 --lon -18.6215 --alt 2 --heading 250 --pitch -6
both lava-lake  "100" --lat -16.99 --lon -18.27 --alt 260 --heading -48 --pitch -12
both lava-breach "100" --lat -16.985 --lon -18.52 --alt 650 --heading 62 --pitch -17
both lava-shore "100" --lat -16.735 --lon -18.94 --alt 300 --heading 125 --pitch -22
lava_view lava-flows 38 60 1     "100 102 104 106 108 110 112 114" --lat -16.8839 --lon -18.6215 --alt 25 --heading 250 --pitch -25
