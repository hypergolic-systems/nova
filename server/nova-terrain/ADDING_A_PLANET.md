# Adding a planet

Read "Learned the hard way" in `FINDINGS.md` first. Until your planet is registered KSP keeps its own
ground there.

## Files to add

| File | What |
|---|---|
| `server/nova-terrain/src/planets/<name>.rs` | The recipe: `pub fn <name>() -> Planet`. `mun.rs` is the model for an airless body, `duna.rs` for sand and ice, `kerbin.rs` for a sea |
| `plugins/Nova.Client/Planet/Looks/<Name>.cs` | How it is drawn: a texture layer for each of the eight materials, beds, patches, air, sea. Nothing else in the client goes by a planet's name |
| `tools/terrain-shaders/views/<name>.sh` | Optional: its views through the real shader, in the form of `views.sh` |
| `tools/terrain-shaders/layers/<layer>.py` | Only for a new texture layer |

## Lines to touch

One in `src/planets/mod.rs` (`<name>,`), one in `Looks/Looks.cs` (`<Name>(),`), and one in
`Looks/GroundLayer.cs` for each new layer. Those three lists merge by keeping both sides
(`.gitattributes`). Leave the library's `VERSION`, `recipe.rs`'s existing functions, `landform.rs` and
`math.rs` alone: what they give is every planet's ground. Put a helper only you need in your own file.

## The figures

`max_level` is the one whose cells are 1.2 to 3 m wide (`2 r / 2^level / 32`). The radii below are
stock's from memory: check them in KSP (`just dbg ... ksp 'FlightGlobals.GetBodyByName("Gilly").Radius'`),
since a body of another radius keeps KSP's ground.

| Body | km | level | Body | km | level | Body | km | level |
|---|---|---|---|---|---|---|---|---|
| Gilly | 13 | 9 | Ike | 130 | 12 | Vall | 300 | 13 |
| Pol | 44 | 11 | Dres | 138 | 12 | Laythe | 500 | 14 |
| Minmus | 60 | 11 | Eeloo | 210 | 13 | Tylo | 600 | 14 |
| Bop | 65 | 11 | Moho | 250 | 13 | Eve | 700 | 14 |

`max_relief_m` bounds heights both ways and must be under 0.6 of the radius. `name` is KSP's `bodyName`.
Material 4 is what steep ground shows; material 7 is dark rock only where `dark_rock` says so.

**A sea** lies at height 0 and only on a body KSP gives an ocean (Eve, Laythe). Its colours are in two
places that must agree: `Sea` in the recipe, linear, for the globe; `SeaLook`, the same as seen (gamma).
**Air**: in KSP the haze follows stock's own sky by itself; `NearAir` in the look thickens it near by.
`SkyWave` and `SkyTop` are for Unity's pictures, and `Air` in the recipe for `terrain-view`'s, only.

## Texture layers

A texture is only light and dark about a grey; the recipe's palette gives the colour. So first tint one
there is: `Snow` for ice, `RedDust` or `Sand` for coloured dust and sulphur, `Regolith` and `Mare` for
airless ground. For another, add its name to the end of `GroundLayer.cs` and
`layers/<layer>.py`, which defines `<layer>()` and `SHOWN["<layer>"]` as `make_textures.py` does its
own (its functions are at hand there). Names are `CamelCase` in C#, `snake_case` in Python. Never write
a number: they follow from the list. A layer costs about 2.7 MB of video memory on every planet.

## A cave

A height has no overhangs; a cave is a volume: a `Site` in `SITES` (`volume.rs`), which says where it is, the box its
air is within, how wide its opening is and its `Shape`. That is `rock` (how far a place is inside the rock, below zero
in its air) and `column` (where to look for air at all). `planets/mohole.rs` is the larger example.

- `rock` must never say more than twice the distance to the nearest wall, below or above zero: the mesh, the physics
  and the foretold impacts step by it. `volume.rs` tests that of a deep volume. A wall that is left out ("too far to
  matter") is the usual way to break it.
- Below `lower` the cells are twice as wide. Keep what is narrow above it.
- `heat` says where the rock is hot; the client draws cracks and their light there, and nothing else lights a cave.
- Everything in `tests/volume.rs` that loops over `CAVES` is asked of yours too: add it there, with a way through
  as wide as you say it is.

## Looking at it

```
export CARGO_BUILD_BUILD_DIR=$PWD/target/build
cargo build --release -p nova-terrain --examples
target/release/examples/terrain-view look Gilly -o tmp/gilly    # 5 to 30 s: globes, maps, and near, middle and far views
target/release/examples/terrain-view view Gilly --lat .. --lon .. --alt .. -o tmp/x.png   # look prints the views it took
target/release/examples/terrain-view find|bench Gilly          # rugged places; milliseconds a patch
tools/terrain-shaders/build.sh draw <views>                     # the real shader, in Unity; under flock /tmp/nova-gfx-ksp.lock (sea-draw for a sea, under a sky that is always blue)
```

## What it must pass

```
NOVA_PLANET=Gilly cargo test --release -p nova-terrain -p nova-terrain-ffi   # yours alone, about 2 minutes; then without it
cargo test --release -p nova-server --test generated_ground --test cave --test terrain_edits --test other_ground
just client-build
```

They ask of every planet that the ground is whole (no tears), that heights stay in bounds, that
`omitted_m` owns up, that every zone exists, that relief and mesh are one ground and that the same bits
come out everywhere. Add to `tests/planets.rs` only what is true of yours by design, and a walk over each new
gate or join. No test states today's heights or counts.

## Time budgets

A patch takes 7 to 18 ms of one thread on the planets there are; stay under that (`bench`). A relief is 3 to 5 meshes:
use `land!` and `surfaces`, which work the wide part out at every fourth place.

## Traps

- The slope given to `erode` must be continuous, come to nothing in the middle of anything round, and not turn within
  a gully's width. Otherwise the ground tears, and only walks find it.
- A gate ("too far to matter") must lie past the reach of everything behind it, smooth joins included.
- What is laid out like spokes (cracks, rays, lobes, each of its own length) is torn between one and the next where only
  the nearest is asked: take the greater of the two nearest. Walks through the middle never cross that line; add walks
  round it (`round_about` in `tests/planets.rs`).
- How far a place is from a line of legs is written four times (`path.rs`, `strokes.rs`, `pol.rs`, `eeloo.rs`): use
  `Path` or `Strokes`, not a fifth.
- Everything a coarse spacing leaves out goes into `omitted_m`; patches are split and hidden by it.
- Shares that change slowly are a wash of colour: give them an edge (`Frayed`).
- Ground broken into pieces (rafts, blocks, polygons, columns) is `landform::piece`'s to look up. A search of the 27
  cells about a place misses the nearest middle now and then, and leaves a cliff there. Boulders are `landform::boulders`.
- Lengths copied from a large planet do not fit a small one: scale landforms with the radius. On Gilly a
  crater of 5 km is a third of the body. Mask wavelengths near the radius make its shape.
- A height is measured outward from the centre, so there are no overhangs, and a steep small body
  stretches what lies on its slopes.
- Editing `recipe.rs`, `landform.rs`, `math.rs` bakes every planet's globe again; editing your own file only yours.
