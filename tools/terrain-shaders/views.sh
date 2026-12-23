# Sourced by build.sh: what `draw` draws. view <name> <planet> <sun's height>
# <its bearing from ahead> <morph> <air: 0 or 1> <terrain-export's arguments>
# A new planet's are in a file of their own, views/<planet>.sh.
view kerbin-close   Kerbin 40 -70 0 1 --lat 33.659 --lon 135.726 --alt 2     --heading 200 --pitch -10
view kerbin-valley  Kerbin 35 150 0 1 --lat 9.473  --lon 148.70  --alt 1800  --heading 60  --pitch -14
view kerbin-middle  Kerbin 35 140 0 1 --lat -40.774 --lon 121.5 --alt 2500 --heading 90  --pitch -14
view kerbin-far     Kerbin 35 -60 0 1 --lat -40    --lon 119     --alt 50000 --heading 100 --pitch -35
view ksc-pad        Kerbin 40 150 0 1 --lat -0.0983 --lon -74.5536 --alt 18 --heading 285 --pitch 0
view ksc-high       Kerbin 40 150 0 1 --lat -0.0972 --lon -74.5532 --alt 1200 --heading 280 --pitch -15
view ksc-over       Kerbin 40 150 0 1 --lat -0.0972 --lon -74.62 --alt 350 --heading 40 --pitch -30
view ksc-meadow     Kerbin 40 150 0 1 --lat -0.0972 --lon -74.5532 --alt 1200 --heading 280 --pitch -35
view foot-300       Kerbin 45 60 0 1 --lat -1.651 --lon -130.329 --alt 300 --heading 300 --pitch -10
view foot-30        Kerbin 45 60 0 1 --lat -1.651 --lon -130.329 --alt 30 --heading 300 --pitch -5
view beach          Kerbin 45 60 0 1 --lat 2.9 --lon 43.1935 --alt 2 --heading 50 --pitch -8
view mun-close      Mun    18 -70 0 0    --lat 20 --lon 100 --alt 2      --heading 200 --pitch -12
view mun-middle     Mun    18 -70 0 0    --lat -40 --lon -11 --alt 1500  --heading 180 --pitch -16
view mun-far        Mun    18 -70 0 0    --lat -36 --lon -11 --alt 50000 --heading 180 --pitch -35
view duna-close     Duna   30  60 0 1    --lat 30 --lon 20 --alt 2       --heading 20  --pitch -10
view duna-dunes     Duna   20  75 0 1 --lat -33 --lon -103.2 --alt 300 --heading 60 --pitch -10
view duna-middle    Duna   25  80 0 1 --lat -8 --lon -80 --alt 1500   --heading 90  --pitch -14
view duna-far       Duna   25  80 0 1 --lat -8 --lon -84 --alt 50000  --heading 90  --pitch -30
# From the launch pad, as the owner sees it; and the same ground from higher.
pad="--lat -0.0983 --lon -74.5536"
view pad-noon       Kerbin 55 160 0 1 $pad --alt 18    --heading 285 --pitch -3
view pad-low        Kerbin 6  170 0 1 $pad --alt 18    --heading 285 --pitch -3
view pad-sunset     Kerbin 4  10  0 1 $pad --alt 18    --heading 285 --pitch -3
view pad-bare       Kerbin 55 160 0 0 $pad --alt 18    --heading 285 --pitch -3
view pad-3km        Kerbin 40 110 0 1 $pad --alt 3000  --heading 285 --pitch -12
view pad-20km       Kerbin 40 110 0 1 $pad --alt 20000 --heading 285 --pitch -20
view hills          Kerbin 40 110 0 1 --lat 0.1 --lon -74.75 --alt 400  --heading 285 --pitch -3
view hills-bare     Kerbin 40 110 0 0 --lat 0.1 --lon -74.75 --alt 400  --heading 285 --pitch -3
# The hills behind it, closer to the eye.
view pad-hills      Kerbin 60 150 0 1 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 1
FOV=20 view pad-hills-near Kerbin 60 150 0 1 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 3
FOV=20 view pad-hills-low  Kerbin 25 100 0 1 --lat -0.0972 --lon -74.5577 --alt 30 --heading 285 --pitch 3
