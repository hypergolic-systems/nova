# Sourced by build.sh: what `sea-draw` draws, tmp/terrain-shaders/<name>.png.
# sea_view <name> <sun's height> <its bearing from ahead> <air: 0 or 1>
# "<the sea's instants, s>" <terrain-export's arguments>
beach="--lat 2.9 --lon 43.1935"
sea_view sea-beach-2     35  60 1     "3"       $beach --alt 2     --heading 50 --pitch -8
sea_view sea-beach-300   35  60 1     "3"       $beach --alt 300   --heading 50 --pitch -18
sea_view sea-beach-3000  35  60 1     "3"       $beach --alt 3000  --heading 50 --pitch -20
sea_view sea-beach-20000 35  60 1     "3"       $beach --alt 20000 --heading 50 --pitch -25
sea_view sea-open-low     6   8 1     "3 3.5 4" --lat -7 --lon -61 --alt 3 --heading 90 --pitch -6
sea_view sea-open-noon   60  60 1     "3"       --lat -7 --lon -61 --alt 3 --heading 90 --pitch -10
sea_view sea-open-30     35  60 1     "3"       --lat -7 --lon -61 --alt 30 --heading 90 --pitch -12
sea_view sea-open-1000   35  60 1     "3"       --lat -7 --lon -61 --alt 1000 --heading 90 --pitch -25
