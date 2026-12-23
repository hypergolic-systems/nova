# Sourced by build.sh: what `draw` draws. view <name> <planet> <sun's height>
# <its bearing from ahead> <morph> <haze per km> <terrain-export's arguments>
view ksc-pad        Kerbin 40 150 0 0.011 --lat -0.0983 --lon -74.5536 --alt 18 --heading 285 --pitch 0
view ksc-high       Kerbin 40 150 0 0.011 --lat -0.0972 --lon -74.5532 --alt 1200 --heading 280 --pitch -15
view ksc-over       Kerbin 40 150 0 0.011 --lat -0.0972 --lon -74.62 --alt 350 --heading 40 --pitch -30
view kerbin-close   Kerbin 40 -70 0 0.00 --lat 33.659 --lon 135.726 --alt 2     --heading 200 --pitch -10
view kerbin-valley  Kerbin 35 150 0 0.01 --lat 9.473  --lon 148.70  --alt 1800  --heading 60  --pitch -14
view kerbin-middle  Kerbin 35 140 0 0.01 --lat -40.774 --lon 121.5 --alt 2500 --heading 90  --pitch -14
view kerbin-far     Kerbin 35 -60 0 0.01 --lat -40    --lon 119     --alt 50000 --heading 100 --pitch -35
view mun-close      Mun    18 -70 0 0    --lat 20 --lon 100 --alt 2      --heading 200 --pitch -12
view mun-middle     Mun    18 -70 0 0    --lat -40 --lon -11 --alt 1500  --heading 180 --pitch -16
view mun-far        Mun    18 -70 0 0    --lat -36 --lon -11 --alt 50000 --heading 180 --pitch -35
view duna-close     Duna   30  60 0 0    --lat 30 --lon 20 --alt 2       --heading 20  --pitch -10
view duna-dunes     Duna   20  75 0 0.01 --lat -33 --lon -103.2 --alt 300 --heading 60 --pitch -10
view duna-middle    Duna   25  80 0 0.01 --lat -8 --lon -80 --alt 1500   --heading 90  --pitch -14
view duna-far       Duna   25  80 0 0.01 --lat -8 --lon -84 --alt 50000  --heading 90  --pitch -30
# From the launch pad, as the owner stood: the hills 5 to 30 km off, then closer to the eye.
view pad-hills      Kerbin 60 150 0 0.011 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 1
FOV=20 view pad-hills-near Kerbin 60 150 0 0.011 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 3
FOV=20 view pad-hills-low  Kerbin 25 100 0 0.011 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 3
