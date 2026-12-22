# Findings

## No-go 1: can it make interesting enough terrain, at the speed we need?

**Speed: yes.** Four worker threads keep up with a 200 m/s descent, 300 m/s at
500 m and low orbit on all three planets. At the client's present drawing
distance the worst second needs about 1.3 threads and a scene's first view
takes up to 2.2 s. **The verdict below depends on drawing rough ground finer:
that needs about 2 threads in the worst second, up to 7.8 s for a first view
in the mountains, and up to 2 300 patches (4.6 million triangles).**

**Interesting: yes for mountain faces, cliffs and dry river valleys, drawn
finer; not yet for steppes, volcanoes seen close, or islands seen from the
beach.** At the present drawing distance rock faces look smooth: the detail is
in the generator, but too few triangles are drawn to show it.

This is judged from our own viewer's pictures of the ground; the globes are
compared with stock's below.

### The owner's landforms

"Close" is from the ground and from 1 km; "far" is from 50 km. **Every "good"
here was judged from pictures drawn with `--rough 4 --grain`**: split finer than
the client splits, and with a stand-in for ground textures. Drawn as the client
splits today, mountain faces and cliffs are only fair.

| Landform | Close | Far | Falls short in |
|---|---|---|---|
| Mountain faces | Good: ribs, gullies, tilted ledges, rock showing through snow | Fair | Some crests are drawn as saws. From orbit they are a brown and grey net with patches of snow on the highest |
| Rock cliffs | Good: 500 to 1 000 m gorge walls with flutes, ledges, buttresses and scree | Good | No overhangs. The ground beyond the brink is plain. Odd pinnacles stand on some brinks |
| Archipelagos | Fair: a steep green island and a curved beach | Good | From the beach, little but slope and water. Few small islands or stacks; some seas read as lakes in a green sheet |
| Real volcanoes | Fair: rugged high slopes, summit crater | Good: a dark cone with a snow cap | Close up they could be any mountain: no lava flows with edges, no fresh vents. A few white teeth are left along the rim |
| Steppes | Weak: broad steps of 75 to 95 m ending in low scarps, with outliers, and flat plain between | Fair | Much of it is still plain to the horizon. Needs dry channels and scattered rock |
| River valleys | Good in dry country: a level river in a stepped gorge | Good | Not drainage; see below |

**Rivers are not drainage.** Water does not flow in this generator. A river is
a line of equal value in a noise, cut to sea level. So it is always level,
always reaches the sea, and makes convincing gorges and valleys. But it has no
tree of tributaries, does not widen downstream, and may close on itself. In
mountains the valley floor climbs to about 750 m and is dry. Gullies do run
downhill and branch, but each knows only the slope where it stands. A player
following a river will notice; one flying over it probably will not. Real
drainage means a pass over the whole planet beforehand, stored as data.

**The Mun** is convincing from 500 m up to a globe: terraced and rayed craters,
joined lava plains, a winding rille. On foot it is bland, and rays show a
ripple when drawn coarsely. **Duna** has a canyon with stepped walls, tables,
dune seas and a cracked northern plain. Level beds crossed by upright flutes
make a waffle grid on its canyon walls. Beds are now buried in the gullies and
stand out only on the ribs, which breaks up most of it; it still shows on the
tallest buttresses. From orbit its shield volcanoes are still faint round discs.

### The planets from space

Drawn by `globe-view`, which lights a globe as KSP lights its scaled ones
(gamma space, sun at 0.9) and stands within 5 to 8 % of KSP's own pictures of
the first recipes. **These verdicts are from that stand-in, not from KSP.**

| | Against stock's | Mean colour of the disc by day: stock, first recipes, now |
|---|---|---|
| Kerbin | Better: varied coasts, dry belts, woods, ice. Snow lies in broken patches on high ground, brighter than stock's | 35 49 55; 56 to 122, 74 to 123, 68 to 95; 32 to 81, 49 to 83, 53 to 58 |
| Mun | Better: joined dark maria whose shores fade and break up, bright rays, highlands full of craters | 81 80 78; 115 to 135 grey; 84 to 106 grey |
| Duna | Somewhat better by day: joined, ragged canyon troughs with dark floors, dark regions, sand that thins out in streaks. Stock's still has more relief where the sun is low | 98 48 35; 140 to 147, 95 to 100, 67 to 69; 99 to 109, 50 to 54, 34 to 36 |

Left as they are on purpose, and still weak:

- Steppe is mostly plain from the ground.
- A volcano close up could be any mountain; from orbit volcanoes are bullseyes.
- Islands are all of one grain.
- Rivers keep one width from end to end.

What mattered, in order: darker and more saturated palettes; edges broken by
noise with energy at every scale; more than one shade in each kind of country.
None of it needed the shader: the Mun's three unused materials became dark and
pale highlands and crater floors.

    cargo run --release -p nova-terrain --example globe-view -- Mun 4096 16 mun.png 8,0,10 8,0,70

### Tears, found in review

The first version had vertical tears: places where the ground leapt with no
slope between. The worst were 104 m in Kerbin's mountains and about 1 900 m
inside a bend of Duna's canyon. Our test looked at isolated pairs of points and
could hardly meet one.

Most had one cause. Gullies are cut to a depth and direction taken from the
ground's slope, so where the slope leaps, as at a crease, the gullies on either
side do not meet. Slopes fed to `Detail::erode` must be continuous, and creases
are now rounded (`Field::over`, `Highest`). The others were dunes whose two
sides did not meet at the brink, a canyon width read from the nearest leg of
its course, and texture that switched off at the shoreline.

A second review found what was left: the middles of large craters, torn by up
to 41 m. The slope of the central peak did not come to nothing there, so it
pointed every way at once. The peak is now level at its middle.

A third found that a new rule read the distance to Duna's canyon far outside
the canyon, where the recipe swapped a rough course for a finer one: the scarp
leapt by up to 38 m round a ring 62 km out. The swap had been harmless only
because nothing read the value there. The canyon is now one continuous shape.
While mending it we made the same kind of fault again, 72 m, where the fallen
ground at the canyon's mouth stopped being asked for inside the reach of its
smooth join; a walk aimed there found it. **Anything skipped "because it is too
far to matter" must be past the reach of every use of it, smooth joins
included.**

All the tears we know of are mended. What the tests cover:

- Walks of 400 m in 2 m steps, 1 500 spread over each planet, and longer or
  denser ones over mountains, islands, dunes, coasts, river mouths, canyon bends
  and summit craters. Every steep step is halved down to a hundredth of a
  millimetre, and 5 cm left there fails.
- Walks in 2 cm steps straight over the middle of every large crater a survey
  finds on the Mun and Duna, 300 small ones on each, and volcanoes, basins and
  poles. The spread walks never cross a point, which is how these were missed.
- Walks of 6 km across the shores of the Mun's maria and the edge of Duna's
  lowlands; from bare ground onto both of Duna's ice sheets; over every bend,
  join and end of its canyon; and 1 876 walks of 12 km all round it.
- Eleven faults were planted, each a skip moved to where it matters: ice,
  canyon (three), scarp, the Mun's shores (two) and basins, steppe steps, sea
  cliffs, rivers. All were found. Three were found by a single walk (one of
  the canyon's, its mouth, and the steppe), so those walks are only just dense
  enough.
- Once, by hand: 16 000 walks of 12 km in 8 m steps over each planet and 12 000
  of 24 km round the canyon, 108 million samples. No tear.
- The slope at the middle of each kind of crater and volcano, by itself.

They sample; they do not prove there is no tear elsewhere. This class of fault
is easy to bring back: anyone writing a recipe has to know that a slope must be
continuous, and must come to nothing at the middle of anything round.

### Drawing distance decides how rock looks

The client splits a patch when it is nearer than 1.7 times its side. A face
2 km away then has a vertex about every 37 m, and nothing under about 100 m
across can be drawn. The viewer's `--rough 4` splits out to 4 sides, but only
where a patch says it leaves out more than 1.2 % of its distance (`omitted_m`).
The same cliff then shows its flutes and ledges. Flat ground costs little more.

| Flight at 300 m/s, 500 m up | Patches, now | Patches, `--rough 4` | Threads, now | Threads, `--rough 4` |
|---|---|---|---|---|
| Kerbin, plain (10, 40) | 721 | 916 | 0.5 | 0.5 |
| Kerbin, gorge (5.4, -147.6) | 580 | 1 561 | 0.8 | 1.7 |
| Kerbin, mountains (3, -136.8) | 790 | 2 266 | 0.8 | 1.8 |
| Mun, highlands (10, 40) | 598 | 1 477 | 0.5 | 1.3 |
| Duna, canyon (-8, -80) | 298 | 565 | 0.1 | 0.5 |

Threads here are the most new patches in one second times what a patch cost in
that same first view. Rugged ground costs 14 to 17 ms a patch, more than a
planet's average.

A patch is 2 048 triangles, so the mountains are 4.6 million. The generator
affords that; whether KSP's renderer does is a question for no-go 2. The cheaper
way is a normal map per patch, finer than its mesh. **I recommend one of the
two; without either, cliffs look like putty at 1 to 5 km.**

### Cost

AMD Threadripper 2970WX (2018), plain x86-64, one thread, 1 089 vertices a
patch. The machine was busy (load 39 to 102 on 42 cores), so these are high
rather than low: one noise call took 31 to 81 ns between runs. Sixty patches a
level spread over the planet, the best of three runs of each.

| | Mean a patch, by level | Worst patch |
|---|---|---|
| Kerbin | 7 to 11 ms | 18 ms |
| Mun | 4 to 17 ms | 33 ms |
| Duna | 6 to 16 ms | 75 ms |

The aim of 15 ms everywhere is met on Kerbin and nearly on the other two, whose
finest patches average up to 17 ms. The recipes this replaced took 14 to
22, 12 to 37 and 24 to 39 ms at a lighter load (about 27).

| Worst of the flights | First view, 4 threads | Threads in the worst second |
|---|---|---|
| Falling at 200 m/s from 6 km | 0.9 to 1.7 s | 1.3 |
| 300 m/s, 500 m up | 1.1 to 2.2 s | 0.9 |
| Orbit at 15 km | 0.7 to 1.4 s | 0.3 |
| Orbit at 75 km | 0.4 to 0.9 s | 0.1 |
| Falling, `--rough 4` | 1.5 to 4.2 s | 1.4 |
| 300 m/s, `--rough 4` | 2.2 to 7.8 s | 1.8 |
| Orbit at 15 km, `--rough 4` | 0.7 to 1.5 s | 0.5 |

The first view is all patches round the eye, not only those in sight. It is a
wait on entering a scene; drawing coarse patches first would hide most of it.
"Threads" is the most new patches in any one second times a patch's cost: the
bench uses the slowest level's mean over the whole planet, which is too low for
rugged ground, so the 1.8 is from the first view's cost there. Neither counts
sending a mesh to KSP.

Not done: about a fifth of a patch goes on sampling its parent again for the
blend between levels, which keeping the parent's heights would save.

Looking right from space costs little. The recipes from before that work and
these, sampled in turn in one process, 6 000 places spread over each planet at
2, 30, 300, 1 200 and 10 000 m, the best of 20, run
three times (load 24 to 38, and 58 to 70 for the last):

| | Mean change | Worst spacing |
|---|---|---|
| Kerbin | +2 to +6 % | +7 % |
| Mun | -6 to -9 % | +5 % |
| Duna | -6 to -8 % | +6 % |

An earlier figure of 14 % for the Mun was too low; it was 19 %. What it cost was
finding the craters, not drawing them, and that is now quicker for every planet
without moving any ground: things too far off are dropped before their place is
worked out, and most of the highlands are told from the plains without noise.
The figures a patch above are from before this and were not measured again.

### How to make the pictures and figures

    cargo run --release -p nova-terrain --example terrain-view -- view Kerbin \
      --lat 1.151 --lon -151.98 --alt 600 --heading 90 --pitch -8 --rough 4 --grain -o cliff.png
    ... bench Kerbin --lat 3 --lon -136.8 --rough 4

`--grain` is a stand-in for ground textures and is no part of the generator;
nor are the viewer's shadows.

### Verdict

Go on no-go 1, on two conditions: finer splitting or normal maps on rough
ground, and more work on volcanoes and, still, on steppes. The generator can afford the
finer splitting on four threads, with a first view of up to 8 s in mountains
unless coarse patches are drawn first. Whether KSP can draw it is not known.
