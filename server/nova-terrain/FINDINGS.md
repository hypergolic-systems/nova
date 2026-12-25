# Nova's own terrain: findings

Nova makes its own ground for every solid body of stock's: one generator, used by the server's
physics and by what KSP draws. It is the default; `NOVA_TERRAIN=ksp` plays on stock's. The owner decided **go** on
2026-12-22, from the first three: Kerbin, the Mun and Duna. The other twelve came after it: Moho, Eve,
Gilly, Minmus, Ike, Dres, Laythe, Vall, Tylo, Bop, Pol and Eeloo. Jool has no ground, only Nova's clouds.

Frame times are of commit `ae5ddc3b`, before the twelve. The ground of the first three is the same to the
bit since; how it is drawn has changed in places (caves, globes, the bed under the sea), and it was not
measured again. **Frame times on the twelve, in the Mohole, at Jool and with the new globes have not been
measured on the bench machine.**

## What was built

| Piece | Where | What it does |
|---|---|---|
| Generator | `server/nova-terrain` | Pure and deterministic, f64, `libm` only. A planet is a Rust function over noise and landforms (`planets/`, one file each, on what `recipe.rs` and `landform.rs` share), not data. Gives height, materials, zone, and `omitted_m`: what the chosen spacing leaves out |
| Patches | `mesh.rs` | A quadtree on a cube sphere; 32 x 32 cells a patch, finest cells 1.2 to 1.9 m |
| Reliefs | `relief.rs` | For drawing only: a patch's slopes and ground types at 3.75 times its mesh's fineness, two textures of 128 x 128 (43.7 KB a patch), laid over it by `Relief.cginc` |
| Caves | `volume.rs` | Two, one mesh each. On the Mun at 5.25 N, 31.5 E a skylight and a tube, 149,000 triangles. On Moho the Mohole (`planets/mohole.rs`): from the bench at the foot of its funnel three bells down to a chamber 780 m under it, with a passage round and a small room; 174,000. The least way down is 70 m wide, and the passages 24 m |
| Edits | `edit.rs` | Crater, mound, flatten; a list on top of the recipe |
| Lava | `lava/` | A flow on an island volcano, Kerbin 16.996 S, 18.253 W. Solid ground with a moving surface drawn on it; it does not spread or do damage |
| Globes | `bake.rs` | The planets from afar, baked from the same samples |
| Jool | `tools/gas-giant`, `GasGiants.cs` | Clouds drawn on its globe, a function of the game's time alone. The server has nothing to do with them |
| C library | `server/nova-terrain-ffi` | `nt_*`: worker threads, skirts, which patches are hidden, globes, lava meshes |
| Server | `made_ground.rs`, `ground_edits.rs` | Makes the finest patches ahead of vessels, on the pool |
| Client | `plugins/Nova.Client/Planet/` | Chooses, uploads and draws patches; sea, lava, globes; switches stock's off |
| Shaders | `tools/terrain-shaders` | Ground, sea and lava, with textures made from scanned surfaces (`external/nova-assets`) or, without them, from noise; Unity bundles for three systems |

How they fit:

- **Neither side sends the other any ground.** Both make it, so both must have the same library.
  Raise `VERSION` (`nova-terrain-ffi`) and `Native.Version` with every change to the interface *or
  to a height*; the client refuses a library of another version, but nothing compares it with the
  server's.
- **The server's patches enter at counted ticks**, not when they happen to be ready, so a flight
  replays to the same bytes on any number of workers. A vessel whose ground is late is held. A job
  that panics leaves its patch bare.
- **`made_ground::depth_under` is the one judge of "under the ground".** A cave's air is not.
  Patches are terrain to the contacts, a cave's walls scenery.
- **Edits are the only ground that is saved, sent or journaled.** The server accepts one, gives it
  an entry tick, and sends the whole list (`TerrainEdits`). The client swaps every patch of an edit
  in one frame. Only the development command `DevTerrainEdit` makes them. It refuses banks that are
  too steep, places changed too often, and less than 4.2 m of roof over a cave.
- **A save names the ground it was made on** and is refused over the other. A KSP and a server set
  differently are refused at Welcome.
- **Stock's PQS stays alive**, invisible and without colliders: the space centre and stock's height
  queries hang on it. Nova answers its heights.
- **The sea is drawn only.** To the server it is flat and solid at sea level.
- The space centre stands on level ground at 65 m. Island Airfield, Cove and MahiMahi have islands
  made for them.
- **Stock's models of a fixed height** are moved to Nova's ground: Vall's Vallhenge hung 428 m over it,
  Tylo's cave lay 1.1 km under. Minmus, Bop, Vall and Tylo have level places made for theirs.

## The three no-go criteria

### 1. Interesting terrain within the frame budget: passed

(Judged on the first three planets.) Mountains with ridged peaks, gorges, a lava flow, lakes, islands,
terraced craters, a branched canyon, dune seas and a cave. Weakest: steppes, volcanoes seen close, and
rivers, which are level lines of a noise, not drainage: no tributaries, one width throughout.

The generator runs on worker threads. On a busy 2018 Threadripper a patch takes about 7 to 18 ms of
one thread; over the cave about 11 to 21 ms, 33 at the skylight. The worst second of a flight over
rough ground needs up to 2 threads.

On the server (same machine, the core thread's own time), low passes over fine ground cost a worst
tick of 5.7 ms on the Mun at 560 m/s, 3.5 on Kerbin at 300 and 5.5 on Duna at 800. Before the
contact search was bounded they cost 43 to 516. **Striking the ground above about 900 m/s still
costs a tick of 38 to 147 ms**, a visible hitch in a crash. An edit near the cave takes 35 to 250 ms
to check, in the tick.

### 2. Unity 2019 can draw it: passed, slower than stock beside a craft and from 20 km

Measured on 2026-12-24 on a Mac mini with an Intel UHD 630 (i3-8100B), OpenGL, 1600 x 900, 2x
anti-aliasing, terrain detail High, no ground scatter, no frame limit. Same settings for stock, KSP
without Nova. The UI is hidden and the Sun 35 to 39 degrees up. The clock is paused, but for the
descents: these are the costs of drawing, not of play. KSP was started three times a side, in turn.
A mean is the median of the three starts' means, a 99 % that of the records' 99 % frames. Only the
space centre is the same place in both; the others are places of the same kind, with other craft.

In this table the camera is held where the view asks, a vessel 40 m behind it, but for the first row.
Milliseconds a frame:

| View | Nova mean | Stock mean | Nova 99 % | Stock 99 % |
|---|---|---|---|---|
| Space centre, KSP's own camera, beside the craft on the pad | 49.6 | 55.8 | 52 | 58 |
| Kerbin mountain, 2 m | 45.6 | 70.2 | 49 | 75 |
| Kerbin mountain, 300 m | 44.5 | 57.6 | 49 | 61 |
| Kerbin plain, 2 m | 28.3 | 46.0 | 35 | 52 |
| Kerbin plain, 300 m | 37.0 | 43.0 | 40 | 45 |
| Kerbin open sea, 2 m | 25.1 | 49.3 | 63 | 54 |
| Kerbin open sea, 300 m | 29.0 | 55.0 | 75 | 59 |
| Kerbin's dearest sea (34 S, 45 E), 2 m | 31.9 | none | 37 | none |
| Kerbin's dearest sea (34 S, 45 E), 300 m | 43.3 | none | 96 | none |
| Kerbin lava from the shore, 300 m | 49.5 | none | 56 | none |
| Kerbin lava, 2.7 km | 48.6 | none | 50 | none |
| Mun, 2 m | 41.6 | 45.7 | 44 | 47 |
| Mun, 300 m | 42.4 | 43.9 | 45 | 48 |
| Mun, 3 km | 33.9 | 33.4 | 37 | 36 |
| **Mun, 20 km** | **35.0** | **32.2** | 38 | 84 |
| Mun cave, inside | 37.0 | none | 39 | none |
| Duna mountain, 2 m | 30.1 | 44.6 | 78 | 47 |
| Duna mountain, 300 m | 39.4 | 44.9 | 43 | 51 |
| Duna mountain, 3 km | 36.1 | 40.5 | 41 | 44 |
| **Duna mountain, 20 km** | **37.3** | **35.4** | 41 | 94 |
| Duna, flat place, 2 m | 39.0 | 40.8 | 43 | 45 |
| Kerbin from orbit, 100 km, looking 50 degrees down | 15.0 | 48.6 | 35 | 53 |
| Mun from orbit, 100 km, looking 50 degrees down | 22.5 | 25.0 | 53 | 63 |
| Duna from orbit, 100 km, looking 50 degrees down | 28.4 | 30.6 | 73 | 79 |

Compare means in the light views: frames come in turns there, short and long, which is most of a 99 %
of 63 to 96 ms. A third to a half of Nova's Kerbin mountain view is a lake, stock's is all land.

**With a craft in view**, KSP's own camera, one craft:

| View | Nova mean | Stock mean | Nova 99 % | Stock 99 % |
|---|---|---|---|---|
| **Mun, 15 m from the craft** | **53.8** | **45.8** | 58 | 48 |
| **Duna, flat place, 15 m from the craft** | **54.1** | **45.3** | 61 | 48 |
| **Mun, craft seen from 300 m up** | **56.6** | **52.6** | 60 | 59 |
| Kerbin mountain, craft seen from 300 m up | 56.7 | 58.2 | 61 | 63 |
| Duna mountain, 15 m from the craft (five starts of Nova, four of stock) | 37.7 | 39.3 | not kept | not kept |

**Descents** from 5 km, clock running, six a side. "Falling" is KSP's own camera 30 m from the craft,
without the last 100 to 330 m; "held" is a camera going down at 160 m/s:

| Descent | Nova mean | Stock mean | Nova 99 % | Stock 99 % | Nova worst | Stock worst |
|---|---|---|---|---|---|---|
| **Mun, falling** | **52.4** | **44.8** | **66** | **52** | 92 | 61 |
| Kerbin, falling | 56.4 | 74.5 | 74 | 88 | 91 | 410 |
| Mun, held | 41.2 | 41.5 | 65 | 91 | 89 | 142 |
| Kerbin, held | 47.2 | 58.2 | 61 | 65 | 262 | 72 |

Where Nova does badly:

- **Beside a craft it is slower than stock by 8 ms on the Mun and 9 ms on Duna**, and by 4 ms with the
  craft seen from 300 m up on the Mun. That is where a landed player looks. On Duna's mountain it is 1.6 ms
  faster. Several craft at once were not measured. The reason is below.
- **From 20 km it is slower**, by 2.8 ms on the Mun and 1.9 on Duna. At 3 km over the Mun it is level.
- **A craft falling to the Mun** is worse than stock in the mean and in the 99 %.
- **Over Kerbin's dearest sea at 300 m a frame of about 145 ms comes every 3 to 4 s**, in all six
  records, so a record's 99 % is anything from 46 to 144. "Dearest" is where the waves are laid on from
  three sides. It is a wait in the graphics driver, below.
- **Two of the six held descents over Kerbin had bad frames**: one of 160 ms, very probably the same wait,
  and in the other four of 126 to 262 within 1.1 s, where about 0.4 s was really lost. That is not
  explained, and twelve more descents did not bring it back.

**Why beside a craft.** Measured by switching one thing at a time, 15 m from the craft on the Mun and on
Duna's flat place:

- The gap is the graphics card's work, and it is in the drawing of the ground itself: without shadows
  Nova's ground costs 7.6 ms more than stock's on the Mun and 11.1 on Duna, most of it by the pixel. (The
  split into ground, shadow and the rest is partly worked out, good to about 0.5 ms. Some of Duna's is the
  view: stock's picture there is a fifth sky.)
- It shows only beside a craft because of the Sun's shadow, which Unity works out for the whole screen.
  Stock's ground casts shadows, so stock pays 16 to 18 ms for that in every view. Nova's ground casts
  none and pays 3 to 4 ms, until something near by casts one: a craft in view brings back 12.7 ms. Then
  both pay the same for shadows, and the dearer ground shows.
- The craft's own detail, small lights and the depth pass cost next to nothing there.
- That Duna's mountain is cheaper because its ground is one material, where the flat place blends
  several, is a guess.

**Why the long frames over the sea.** For 96 % of such a frame the main thread waits for the render thread,
and that one for a single call that hands the graphics card its commands. Nothing of Nova's runs in it: no
patch, no upload, no collection of garbage. The frames after it are short, so the five together last as
long as five ordinary ones and the mean does not feel it. In this view it comes only where a frame takes
about 42.5 to 44.5 ms: with the sea hidden, without anti-aliasing or in a smaller window it is gone, and a
larger window brings it to the open sea. Stock has it too, over Duna from 20 km. Why the driver lets its
queue fill just there is not known, nor whether a player would see it, nor whether other cards do it.

The depth pass (ground laid in depth before it is shaded), on against off in one view, saves 3 to 6 ms
on the Mun, on Kerbin's mountain at 300 m and on Duna from 20 km, and 0.2 to 1 elsewhere: at the space
centre, over Kerbin's plain and sea, on Duna at 2 m and 15 m from a craft on the Mun. It costs time in
none of the 12 views tried.

With the terrain off this build costs nothing that can be measured against `main` before the merge
(`19321196`): at the space centre 45.4 ms against 44.9 beside the craft, and 63.1 against 62.8 from
300 m up. Single starts of one build differ by up to 0.9.

On an Apple M4 Pro, KSP under OpenGL at 2048 x 1280, one run of an earlier build (`a011ec01`) had medians
of 7.0 to 12.3 ms at the space centre and 8.3 to 8.5 at a mountain on Kerbin, with single frames of up to
120. Stock was not measured there, so this compares with nothing.

Not measured anywhere: Metal, Direct3D, Windows. Those shaders compile and have never been seen drawn,
Jool's and the glow in caves included.

### 3. Not worse-looking than stock: passed, by the owner's eye

The owner judged inland Kerbin, the last doubt, "good enough for a go". From pictures side by side
in KSP, the Mun, Duna and all three planets from orbit look better than stock's, as do Kerbin's
lakes and most coasts. Stock is still better at mountain faces from 3 km (ours are smooth and grey)
and grass at 2 m (ours is busy). Kerbin's bare inland bowls are plain.

## Learned the hard way

**Writing recipes**

- Gullies are cut by the slope they are given. That slope must be continuous, must come to nothing
  at the middle of anything round, and must not turn about within a gully's width (`bend`).
  Otherwise the ground tears: walls of up to 1.9 km were found, and many "saw teeth" on ridges were
  small tears.
- Anything skipped as "too far to matter" must be past the reach of every use of it, smooth joins
  included. We made this fault twice.
- Random pairs of points never find a tear. `tests/planets.rs` walks in small steps and halves each
  steep one; aim a walk at every new gate.
- `omitted_m` must own up to everything a coarse spacing leaves out. Splitting and hiding rest on
  it.
- A recipe change moves the server's ground. Run the server's ground tests too.

**Hills from afar**

- They looked blurred because their triangles are: a patch's cell is 10 to 22 pixels wide where it is
  drawn whole. The gullies, fans and ledges were in the ground all along. Near the space centre its
  slopes at 50 to 3200 m are 3 to 15 times stock's; only inland plains are smoother than stock's (a
  half to a quarter). Look at the ground worked out finely before adding to a recipe.
- Twice the mesh's fineness hardly helps, four times shows nearly all, eight only when zoomed in.
- A relief costs 3 to 5 times its patch's mesh, on the same threads and after every mesh that waits.
  What is as wide as a hill is worked out at every fourth place (`Planet::surfaces`); without that
  it costs 10 times.
- A share that goes slowly from one ground to another is drawn as a wash of colour. `Frayed` gives
  it an edge. That moves no height, but it does bake the globes again.
- Colour that is finer than the corners' shares must bring its shares with it (`relief_pair`), or
  what works from both counts the difference twice.

**Ground from afar**

- Tiles grow with distance, so a picture of blades is drawn hundreds of metres wide. Blurring it and
  fading its colour hid that, and left smooth gradients from 100 m on. What grows has other pictures
  for wide tiles instead (clumps, crowns, bushes), and nothing fades before the globe takes over.
- What is drawn by a tile of 500 m is drawn 500 times too large for a tile of 1 m: a bush of a
  hundredth of the tile is a dark disc 10 m wide. Keep the largest thing in such a picture small.
- Where one of two grounds shows, take no more of the other's colour out of the tint than is in it.
  A little more is no small fault: a vivid green by the beaches, purple among the rocks.
- Judge a mix of grounds in linear light, and in a picture as fine as a screen.
- KSP's setting for terrain shaders is 0 on every install where nobody has touched it. It does not
  mean that the player wants the plain ground.
- KSP's texture quality (`masterTextureLimit`) does not reach texture arrays, and what it does to the
  reliefs and the globes cannot be seen.
- Patches drawn by the shader on top of grounds that meet by their heights, over a relief, cannot be
  seen either: they are left to the shader for weak cards.
- A hard edge is for near ground. Woods with one from orbit are camouflage.

**Drawing in KSP**

- Off Direct3D 11, KSP draws with two cameras that join at about 400 m. What is transparent is drawn
  twice there unless it guards against it (`once()`).
- Nearly all the cost was shading pixels: hills behind hills, and near ground shaded by both
  cameras. Hiding patches, the depth pass and leaving near ground out of the far camera cut it, though
  not to stock's beside a craft. Arrays indexed by a variable, and noise worked out by hashing, were dear too; the noise is now
  read from a texture.
- KSP forces anisotropic filtering at its upper quality levels, whatever a texture asks. Shorten the
  gradients instead (`_Slant`).
- A patch with a hole in it must never hide another. Judge what is hidden again only when the eye
  has moved 0.1 m: a standing craft's camera trembles.
- Skirts must take their depth from the coarser neighbour's line, not from the patch's own error.
- Lowering stock's `maxLevel` left ocean quads on its list of moving ones, and squares of sea went
  missing. The list is emptied instead.
- Ground and globe share one tint. Stock darkens the Mun's globe by a material colour; ours does
  not, so the darkness has to be in the palette.
- Stock's haze over far ground is in its own terrain shaders: ground drawn with another gets none.
  Its sky is a formula, so ours is the same one stopped at the ground (`Air.cginc`). The sky just
  over a horizon has far more air before it than the ground just under it, so on planets this small
  the far air is drawn thicker than it is and the near air thinner.
- A blend of grass and wood is a wash however good its textures. What reads as land is patches with
  edges (`Cover.cginc`), as many of each as the vertices say, and shares that follow the water
  (`damp` in `planets/kerbin.rs`). In full from high up they are camouflage, so they fade with the pixel.
- macOS under OpenGL has no BC7; globes fall back to DXT5.
- Stock's `PQSCity2` sites lower their legs by rays at layer 15. They get a collider for the length
  of that one call (`StockTerrain.cs`).

**Physics**

- The contacts' reach grows with speed, so their cost grew with its square on fine ground. The
  search now follows the path swept.
- Contact with terrain has no limit of depth. A thin roof over a cave therefore pinches a craft from
  both sides. Two rules keep it safe *together*: a least roof, and ground over a cave being ground
  only to half its rock. Never take one without the other.
- `StageHold` does not hold the picture while a load swaps the ground.

**Testing it**

- `planet_watch` looks only at patches that are meant to be shown. It says nothing of a patch
  wrongly hidden, nor of a gap between two. For hiding, compare pictures with `op=planet_hidden
  drawn=true`.
- A camera held far from the vessel shows holes about 400 m off, from single precision. No player's
  camera does that; the hook refuses beyond 10 km.
- Software rendering draws dotted lines where materials meet; a GPU does not.
- Single long frames on the bench machine happen with stock too: 100 to 250 ms in eleven records, and
  about 410 in the first fall to Kerbin of every start. One proves nothing; one that comes back does.

## Known limits, and what is left

- **After a quickload or revert** craft and ground disagree for 40 to 90 ms, and over a second at
  the cave. `StageHold` would have to be extended.
- **Edits.** A change waits for later ones that share a coarse patch: 7.8 s was seen, and steady
  editing has no bound. Bound this before edits are gameplay. There is no undo. Globes do not show
  edits.
- **Foretold impacts.** Of 35 low Mun orbits that meet a mountain, 9 are foretold late or not at
  all. The check in each tick still ends them at the ground.
- **Buildings.** The server has none at Island Airfield, Cove or MahiMahi (issue #226): a craft
  sinks 17 to 19 m through that runway to the ground.
- **Gaps.** A patch beside one two levels finer can leave a gap, 17.6 m at worst. The cure costs 14
  to 16 % of such a patch; an ignored test holds the case.
- **Torn ground.** The rims of archipelago volcanoes are still torn. Mending them lowers the rims 40
  to 190 m and moves the ground under the lava's route.
- **Camera.** `GroundCamera.cs` keeps KSP's out of Nova's ground, at least 0.6 m over it. In 492 poses
  about a craft on a mountain of Duna (372) and of the Mun (120), and swung round quickly on both, it was
  never under. Where it is lifted it can end up to 31 m farther from the craft than asked. The Mun's
  basins far below the datum, where it was once seen under, were not tried again.
- **Sea.** No buoyancy: craft stand on it and do not bob.
- **Caves.** The Mun's is nearly black away from the skylight, and the Mohole, at the pole, is very dark
  but for its hot cracks. In the Mohole stock's radar altitude is negative: it is measured from the ground
  over the cave (read from the code). Nova takes stock's light off the parts it
  simulates and has none of its own yet, so no craft lights a cave. A Unity spot light with the
  figures of stock's lights the walls, tried on a craft in the Mohole. KSP's Sun has
  shadows of strength 0.75, so a quarter of its light comes through any rock and shows faintly on a
  cave's walls. The ground casts no shadow at all: the Mohole's funnel is lit on one side by a Sun
  that stands 2 degrees up. KSP crashed in the Mun's cave once, with no usable trace; long repeats
  did not.
- **Lava.** From about 9 km the lake shows a little through nearer rock.
- **Frame times** beside a craft and from 20 km: see no-go 2.
- **Memory.** An earlier build used about 1 GB more than stock at the main menu.
- **First start.** A globe is made only as fine as it is seen (`GlobePlan.cs`): 512 pixels round for
  every planet, then 1024, then finer for the one looked at, and the full one made ahead for home and
  the planet flown at. A planet turned to for the first time is coarse for some seconds, and its full
  globe comes 15 to 60 s later; after that it is read from disk. Nearly all of a bake is sampling the
  ground, so its cost goes with the square of the width: a full Kerbin (8192) is 60 coarse globes. The
  main menu's planets stay stock's. As a globe of 8192 pixels arrives (Kerbin, Eve, Laythe, Tylo) one
  frame takes 39 to 51 ms, by the logs of the development machine. Globes are not given back: each
  planet looked at keeps up to 89 MB of video memory, with no bound. Small graphics cards may need one.
- **Reliefs.** Outlines against the sky are still the mesh's. Only Kerbin's grounds meet at frayed
  edges.
- **Windows.** There is no library for it: Nova refuses to run there until the player asks for KSP's
  planets (`NOVA_TERRAIN=ksp`), and says so.
- **Tests.** The KSP scenarios run on Nova's terrain but for those about KSP's (`camera/stock`,
  `fleet/wreck-stock`). The flights (`landing`) are flown over KSP's quads, kept or synthetic: they find
  their landing places in them and cannot yet do so in Nova's ground.
- **The clock after a change of scene.** With Nova's ground `client/scenes` often fails: KSP's clock is
  behind the server's by more than the 0.5 s it allows. In runs taken in turn on a loaded machine it
  failed 6 of 7 before the twelve planets (`51bcedb3`) and 4 of 7 with them; the median lag was 0.4 s
  both times, the largest 0.64 and 0.81. So few runs rule out only a large difference. It is not Nova's
  ground alone: under load it has failed with KSP's ground too, and before any of this was merged. The
  likely cause is that KSP's receiving thread stands still while a scene loads, and the client takes the
  late snapshots for a slow network. Why it stands still is not proven, and a quiet machine was not
  measured.
- **Stock's models have no colliders on the server** away from the launch sites, so a craft should pass
  through Vallhenge, the rock arch of Tylo's cave and the monoliths. Read from the code, not tried. They
  are put on the ground once in a run of KSP and do not follow a later edit of the ground under them.
- **Pol and Gilly** from afar have fewer spikes and boulders than from near by: patches far off are too
  coarse for them.
- **Other bodies**, those of planet packs, keep KSP's ground until they have a recipe
  (`ADDING_A_PLANET.md`).
- **Small and thick-aired bodies.** Whether a patch near by is steep is judged against the up at its
  middle, which is wrong only for the first two or three levels. The sea's bed is seen through water as
  sand of one colour, the planet's own (`SeaLook.Sand`); the haze under water is as thick everywhere.

## Turning it off

It is on unless `NOVA_TERRAIN=ksp` is set for KSP. A server KSP starts itself follows; one started by
hand needs the same variable, or `--terrain ksp`. Unset or empty is Nova's terrain, and so is `nova`.
Saves made on KSP's terrain, and those made before the ground was named in them, open only with
`NOVA_TERRAIN=ksp`. Where the library or a bundle is missing Nova refuses to run, naming it: it never
plays on KSP's terrain unasked.

    tools/terrain-shaders/build.sh      # bundles; needs Unity 2019.4 and an OpenGL display
    just client-install <ksp>           # installs them with the library, and warns if either is missing or old
    just terrain-mac-build              # the library for a Mac's KSP, before `just laptop`
    just laptop-server                  # and for KSP's terrain, on both sides:
    NOVA_TERRAIN=ksp just laptop-server
    open --env NOVA_TERRAIN=ksp KSP.app                 # on the Mac

Tests:

    cargo test --release -p nova-terrain -p nova-terrain-ffi
    cargo test --release -p nova-server --test generated_ground --test cave --test mohole --test terrain_edits --test other_ground
    just viewer-cases
    tools/terrain-shaders/build.sh test                 # and sea-test, lava-test, air-test
    tools/gas-giant/build.sh test                       # Jool's clouds

Pictures without KSP, and frame times in it:

    cargo run --release -p nova-terrain --example terrain-view -- view Kerbin \
      --lat 1.151 --lon -151.98 --alt 600 --heading 90 --pitch -8 --rough 4 --grain -o cliff.png
    cargo run --release -p nova-terrain --example globe-view -- Mun 4096 16 mun.png 8,0,10 8,0,70
    tools/mac-bench/bench.py run nova --out <dir> --places tools/mac-bench/places/nova.txt   # needs MAC_BENCH_HOST
    tools/terrain-bench.sh <data dir>                   # whatever KSP is attached

A change to the ground, for a server with development commands:

    just dbg --data-dir <dir> control '{"dev_terrain_edit": {"body": 2, "latitude": 0.0916, "longitude": 0.5498, "crater": {"radius_m": 30, "depth_m": 8}}}'
