# Findings

## No-go 1: can it make interesting enough terrain, at the speed we need?

**Speed: yes, with room.** Four worker threads keep up with a 200 m/s descent,
300 m/s at 500 m and low orbit on all three planets; the worst second needs
1.0 thread at the client's present drawing distance.

**Interesting: yes for mountain faces, cliffs and dry river valleys; not yet
for steppes, volcanoes seen close, or islands seen from the beach.** At the
client's present drawing distance rock faces look smooth: the detail is in the
generator but too few triangles are drawn to show it. That needs the finer
splitting described below, at about twice the patches.

This is judged from our own viewer's pictures. Nobody has yet compared them
with stock's terrain in the game, nor measured KSP drawing them.

### The owner's landforms

"Close" is from the ground and from 1 km; "far" is from 50 km.

| Landform | Close | Far | Falls short in |
|---|---|---|---|
| Mountain faces | Good: ribs, gullies, tilted ledges, rock showing through snow | Fair | From orbit ridges are soft and snow lies in patches |
| Rock cliffs | Good: 500 to 1 000 m gorge walls with flutes, ledges, buttresses and scree | Good | No overhangs. The ground beyond the brink is plain. Odd pinnacles stand on some brinks |
| Archipelagos | Fair: a steep green island and a curved beach | Good | From the beach, little but slope and water. Few small islands or stacks; some seas read as lakes in a green sheet |
| Real volcanoes | Fair: rugged high slopes, summit crater | Good: a dark cone with a snow cap | Close up they could be any mountain: no lava flows with edges, no fresh vents |
| Steppes | **Poor**: the open steppe is a gently rolling plain. The pictures owe their interest to a river gorge | Fair | Needs its own forms: dry channels, low scarps, scattered rock |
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
dune seas and a cracked northern plain. The finest beds in the canyon wall are
still rather even, and its shield volcanoes look like flat discs from orbit.

### Drawing distance decides how rock looks

The client splits a patch when it is nearer than 1.7 times its side. A face
2 km away then has a vertex about every 37 m, and nothing under about 100 m
across can be drawn. The viewer's `--rough 4` splits out to 4 sides, but only
where a patch says it leaves out more than 1.2 % of its distance (`omitted_m`).
The same cliff then shows its flutes and ledges. Flat ground costs no more.

| Flight at 300 m/s, 500 m up | Patches drawn, 1.7 | `--rough 4` | Threads in the worst second |
|---|---|---|---|
| Kerbin, plain (10, 40) | 721 | 829 | 0.5, 0.5 |
| Kerbin, gorge (5.4, -147.6) | 577 | 1 333 | 0.5, 1.1 |
| Kerbin, mountains (3, -136.8) | 793 | 1 897 | 0.7, 1.2 |
| Duna, canyon (-8, -80) | 298 | 565 | 0.1, 0.4 |

A patch is 2 048 triangles, so the mountains are 3.9 million. The generator
affords that; whether KSP's renderer does is a question for no-go 2. The cheaper
way is a normal map per patch, finer than its mesh. **I recommend one of the
two; without either, cliffs look like putty at 1 to 5 km.**

### Cost

AMD Threadripper 2970WX (2018), plain x86-64, one thread, 1 089 vertices a
patch. The machine was busy (load 49 to 91 on 42 cores), so these are high
rather than low: one noise call took 31 to 94 ns between runs. Sixty patches a
level spread over the planet, the best of three runs of each.

| | Mean a patch, by level | Worst patch |
|---|---|---|
| Kerbin | 7 to 11 ms | 24 ms |
| Mun | 4 to 17 ms | 39 ms |
| Duna | 8 to 21 ms | 66 ms |

The aim of 15 ms everywhere is met on Kerbin, and missed by the finest patches
of the Mun and by Duna from level 6 down. The recipes this replaced took 14 to
22, 12 to 37 and 24 to 39 ms at a lighter load (about 27).

| Worst of the flights | First view, 4 threads | Threads in the worst second |
|---|---|---|
| Falling at 200 m/s from 6 km | 0.8 to 1.5 s | 1.0 |
| 300 m/s, 500 m up | 1.0 to 2.3 s | 0.7 |
| Orbit at 15 km | 0.7 to 1.1 s | 0.3 |
| Orbit at 75 km | 0.5 to 0.6 s | 0.1 |
| Falling, `--rough 4` | 1.4 to 3.0 s | 1.5 |
| 300 m/s, `--rough 4` | 2.0 to 7.4 s | 1.2 |

The first view is all patches round the eye, not only those in sight. It is a
wait on entering a scene; drawing coarse patches first would hide most of it.
"Threads" is the most new patches in any one second times the slowest level's
mean. It does not count sending a mesh to KSP.

Not done: about a fifth of a patch goes on sampling its parent again for the
blend between levels, which keeping the parent's heights would save.

### How to make the pictures and figures

    cargo run --release -p nova-terrain --example terrain-view -- view Kerbin \
      --lat 1.151 --lon -151.98 --alt 600 --heading 90 --pitch -8 --rough 4 --grain -o cliff.png
    ... bench Kerbin --lat 3 --lon -136.8 --rough 4

`--grain` is a stand-in for ground textures and is no part of the generator;
nor are the viewer's shadows.

### Verdict

Go on no-go 1, on two conditions: finer splitting or normal maps on rough
ground, and more work on steppes and volcanoes. Neither looks blocked by cost.
