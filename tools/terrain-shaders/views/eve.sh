# Sourced by build.sh: Eve, for `draw` (view) and `sea-draw` (sea_view).
view eve-olympus-far Eve 40 -60 0 1 --lat -30 --lon -161   --alt 50000 --heading 30  --pitch -30
view eve-olympus     Eve 40 -60 0 1 --lat -26.8 --lon -158.4 --alt 2000 --heading 0  --pitch -6
view eve-folds-far   Eve 35 -70 0 1 --lat -9 --lon -47     --alt 50000 --heading 120 --pitch -30
view eve-folds       Eve 35 -70 0 1 --lat -13 --lon -34    --alt 2000  --heading 120 --pitch -10
view eve-plains      Eve 30 70 0 1  --lat -0.65 --lon 21   --alt 2000  --heading 0   --pitch -12
view eve-close       Eve 40 60 0 1  --lat -0.65 --lon 21   --alt 2     --heading 0   --pitch -8
view eve-crust       Eve 25 70 0 1  --lat -0.65 --lon 21   --alt 40    --heading 0   --pitch -12
view eve-sand        Eve 25 75 0 1  --lat -29.3 --lon 64     --alt 600   --heading 60  --pitch -10
PLANET=Eve sea_view eve-lake-far   50 60 1 "3" --lat -4.64 --lon 3   --alt 50000 --heading 0   --pitch -25
PLANET=Eve sea_view eve-coast      45 60 1 "3" --lat 2 --lon 76.3    --alt 2000  --heading 200 --pitch -12
PLANET=Eve sea_view eve-rift       40 60 1 "3" --lat -30 --lon 104  --alt 2500  --heading 60  --pitch -12
PLANET=Eve sea_view eve-shore      40 60 1 "3" --lat 2 --lon 75.893  --alt 3     --heading 270 --pitch -4
