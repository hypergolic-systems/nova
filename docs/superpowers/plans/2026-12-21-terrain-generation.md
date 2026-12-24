# Terrain Generation PoC Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One generator makes Kerbin, the Mun and Duna; KSP draws them from orbit to the ground and the server collides with the same surface, well enough measured to decide go or no-go.

**Architecture:** `nova-terrain` is a pure crate: recipe + seed + patches in, height, material, zone and meshes out. `nova-terrain-ffi` wraps it as a C library that KSP loads, building meshes on its own worker threads. `nova-server` links the crate and generates the quads it used to ask KSP for.

**Tech Stack:** Rust; C# (.NET Framework 4.8) with Harmony; Unity 2019.4.18f1 shaders through Unity's own CLI, stock shaders as the fallback.

**Spec:** `docs/superpowers/specs/2026-12-21-terrain-generation-design.md`

## Global Constraints

- `nova-terrain` does no IO, reads no clock, and gives the same bits on Linux and Mac and on any thread count. No `std` transcendental functions on `f64`: `libm` only.
- Metres, f64, body-fixed axes: +Z north, prime meridian on +X.
- Height queries and collision use the finest level. The drawn mesh at the finest level has the same vertices.
- Changes to `nova-physics` stay small (`contacts` is in flight).
- Nothing goes into `game-laptop/`. Never mod `~/games/KSP`: use a clone under the worktree's `target/`.
- Pictures go in the worktree's `tmp/`. Findings keep numbers and say how each was measured.
- Unity runs only through its CLI.
- Commit after each task.

## Review Focus

1. A vessel in the cave is inside the planet's nominal surface: it must not be destroyed, held or pushed out. (Task 8)
2. The camera moves faster than meshes are built (a descent, a scene change): a coarser patch is shown, never a hole. (Task 5)
3. The camera or a query is exactly on a pole, a cube edge or a cube corner: finite heights, no crack. (Task 2)
4. A patch arrives while its area is being built, or for a body or place not loaded: both sides end with the same ground. (Task 9)
5. The native library is missing or of another version: KSP says so and refuses, and does not crash. (Task 5)

## File structure

```
server/nova-terrain/src/
  math.rs      noise (gradient, ridged, warped), hashing, smooth steps, over libm
  sphere.rs    PatchKey, cube faces as the server's lattice has them, directions, neighbours
  recipe.rs    Planet, Layer: kerbin(), mun(), duna()
  craters.rs   scattered craters by size class, with age and profile
  sample.rs    Sample and Terrain::sample
  mesh.rs      PatchMesh, Terrain::patch
  volume.rs    density volumes and their meshing (the cave)
  edit.rs      Edit, applied in order
  bake.rs      globes: height, colour and normal maps
server/nova-terrain/src/bin/terrain-view.rs   pictures and measurements
server/nova-terrain-ffi/                      cdylib, C ABI, job queue
plugins/Nova.Client/Planet/                   Native.cs, PlanetView.cs, PatchPool.cs, StockTerrain.cs, Globe.cs
tools/terrain-shaders/                        shader sources and the bundle build script
```

### Task 1: The lattice and the sampler

**Files:** create `math.rs`, `sphere.rs`, `sample.rs`, `recipe.rs`, `lib.rs`; tests in `server/nova-terrain/tests/surface.rs`.

**Interfaces, produced:**
- `struct PatchKey { face: u8, level: u8, x: u32, y: u32 }`, with `children()`, `parent()`, `neighbour(Side) -> PatchKey`
- `struct Terrain`, `Terrain::new(planet: Planet, edits: Vec<Edit>)`
- `struct Sample { height_m: f64, material: [f32; 8], zone: u16 }`
- `Terrain::sample(&self, dir: [f64; 3], spacing_m: f64) -> Sample`; `Terrain::height(&self, dir) -> f64` at the finest spacing
- `Planet { name, radius_m, max_level, sea: bool, seed, layers }`

- [ ] Write tests: `noise_is_continuous`; `sample_is_finite_everywhere` (poles, edges, corners, 10,000 directions); `a_coarse_sample_is_within_its_omitted_amplitude` (the difference between two spacings is at most the summed amplitude of the layers left out); `neighbours_are_mutual_on_every_side_and_face`.
- [ ] Run `cargo test -p nova-terrain`: fails to compile.
- [ ] Implement. A layer fades out as its wavelength nears twice the spacing, so levels agree.
- [ ] Run again: all pass. Commit.

### Task 2: Patch meshes

**Files:** create `mesh.rs`; tests in `tests/mesh.rs`.

**Interfaces, produced:**
- `const CELLS: usize = 32`; `Terrain::patch(&self, key: PatchKey) -> PatchMesh`
- `struct PatchMesh { centre: [f64; 3], positions: Vec<[f32; 3]>, normals: Vec<[f32; 3]>, material: Vec<[f32; 8]>, morph: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>, bounds_m: f32, error_m: f32 }`. `morph` is each vertex where its parent has it.
- Finest spacing at most 2.5 m on every planet.

- [ ] Write tests: `shared_edges_are_the_same_points` (every pair of neighbours, all faces, corners included); `morph_lies_on_the_parent`; `a_patch_is_the_same_on_any_thread`; `finest_vertices_are_the_height_query`.
- [ ] Implement, run, commit.

### Task 3: Dramatic terrain, and what it costs (checkpoint 1)

**Files:** create `craters.rs`, `bin/terrain-view.rs`; extend `recipe.rs`.

**Interfaces, produced:** `terrain-view globe|view|bench <planet> [--lat --lon --alt --heading] -o <png>`

- [ ] Write a recipe with a cliff, a volcano, an archipelago, a steppe and a river valley.
- [ ] Render each from 2 m, 1 km and 50 km. Look at the pictures.
- [ ] `bench`: milliseconds a patch, single thread, by level and planet; patches a second needed for a descent at 200 m/s and for low orbit.
- [ ] Record against no-go 1 in `FINDINGS.md`: passes if four worker threads keep up with both. If not, optimise before going on, and record what was tried.
- [ ] Commit.

### Task 4: The server's own ground

**Files:** modify `server/nova-server/src/physics.rs`, `ground.rs`, `core.rs`; test `server/nova-server/tests/generated_ground.rs`.

**Interfaces:** consumes `Terrain::patch`, `Terrain::height`. Produces `Physics::set_terrain(body: u32, terrain: Arc<Terrain>)`: for such a body `sync` generates what is lacking in the tick, and never sends `TerrainWanted`.

- [ ] Write tests: `a_vessel_comes_to_rest_on_generated_ground` (its lowest point within 0.05 m of `Terrain::height`); `no_terrain_is_asked_of_ksp`; `the_same_flight_twice_is_the_same_bytes`.
- [ ] Implement; `BelowTerrain` is ignored for a body with a generator. Rails impact uses the highest ground, not the radius.
- [ ] Run `just server-test`: passes. Commit.

### Task 5: Drawing the Mun in KSP (checkpoint 2)

**Files:** create `server/nova-terrain-ffi/`, `plugins/Nova.Client/Planet/*.cs` except `Globe.cs`; modify `Patches.cs`, `justfile` (`client-install` copies the library).

**Interfaces, produced (C ABI):** `nt_version() -> u32`; `nt_open(planet: *const c_char) -> *mut Handle`; `nt_request(h, key, priority) -> bool`; `nt_poll(h, out: *mut MeshView) -> bool`; `nt_release(h, mesh_id)`; `nt_height(h, dir: *const f64) -> f64`; `nt_edit(h, bytes, len) -> i32`; `nt_close(h)`. No panic crosses the boundary.

- [ ] Rust tests: `every_request_is_answered_once`; `closing_with_work_in_flight_is_clean`; `a_bad_argument_is_refused`.
- [ ] `StockTerrain.cs`: stock's PQS stays alive with its quads neither drawn nor collidable; `PQS.GetSurfaceHeight` answers from `nt_height`.
- [ ] `PlanetView.cs`: split by distance against `error_m`; a parent is drawn until all four children are ready; skirts hide cracks, and morphing is used where our shader is. At most 2 ms a frame is spent uploading.
- [ ] Refuse with a message if the library is missing or `nt_version` differs.
- [ ] In a running KSP on display `:1`: pictures of the Mun from 200 km, 20 km, 1 km and the ground; 100 places compared, drawn against the server's, within 0.05 m.
- [ ] Record against no-go 2: main-thread milliseconds a frame, triangles, memory. Commit.

### Task 6: Three planets

**Files:** `recipe.rs`, `craters.rs`; tests in `tests/planets.rs`.

- [ ] Write tests: `ksc_ground_is_flat_and_at_its_height`; `mun_crater_counts_follow_their_size_law` (counts fall as a power of diameter, fewer on maria than on highlands); `crater_depth_follows_diameter` (simple craters about a fifth as deep as wide, complex ones shallower); `every_zone_is_found_on_its_planet`.
- [ ] Mun: highlands, maria in old basins, simple and complex craters, rays round young ones, rilles.
- [ ] Duna: shield volcanoes, a canyon system, dune fields, polar caps, old cratered highlands and young lowlands.
- [ ] Kerbin: continents, mountain belts, rivers, archipelagos, steppe, desert, ice, and the KSC's site and coast.
- [ ] Render globes and ground views, look at them, revise until each planet reads as itself. Commit.

### Task 7: Texturing and globes (checkpoint 3)

**Files:** `bake.rs`, `Planet/Globe.cs`, `tools/terrain-shaders/`.

**Interfaces, produced:** `Terrain::bake(width: u32) -> GlobeMaps { colour, normal, height }`

- [ ] Shader: triplanar texture arrays blended by the eight material weights, large-scale colour from the generator, slope to rock, morphing. Without a Unity build, the closest stock terrain shader with generated textures.
- [ ] Textures: stock's where they suit, else generated by a checked-in script.
- [ ] Globes replace the scaled-space meshes and maps of the three bodies; fades follow stock's altitudes.
- [ ] Test: `a_globe_pixel_is_the_colour_the_ground_has`.
- [ ] Pictures beside stock's at the same places and Sun, in the tracking station, orbit and on the ground. Record against no-go 3. Commit.

### Task 8: The cave

**Files:** `volume.rs`, `mesh.rs`, `physics.rs`; tests in `tests/volume.rs`.

**Interfaces, produced:** `struct Volume { centre: [f64; 3], half_m: f64, cell_m: f64 }`; `Terrain::volume_mesh(&self, i: usize) -> PatchMesh`. A patch the volume meets leaves out the cells inside the opening.

- [ ] Write tests: `the_rim_has_no_gap` (every boundary edge of the opening is shared); `the_cave_is_reached_from_outside` (a path of free space from the sky to the chamber); server test `a_vessel_stands_in_the_cave`.
- [ ] Implement a lava tube with a collapsed skylight on a mare. On the server the volume is scenery (`add_scenery`), since its ceiling faces the planet's centre.
- [ ] Pictures from outside and in. Commit.

### Task 9: Patching the terrain

**Files:** `edit.rs`, `proto/nova_control.proto` (`TerrainEdit` directive, `DevTerrainEdit` command, version bumped), `core.rs`, `Planet/PlanetView.cs`.

**Interfaces, produced:** `struct Edit { id: u64, dir: [f64; 3], shape: EditShape }`; `enum EditShape { Crater { radius_m, depth_m }, Flatten { radius_m, height_m }, Mound { radius_m, height_m } }`; `Terrain::with_edit(&self, Edit) -> (Terrain, Vec<PatchKey>)`

- [ ] Write tests: `an_edit_changes_nothing_beyond_its_reach`; `edits_apply_in_id_order_whatever_order_they_came_in`; server test `a_vessel_over_a_new_crater_falls_into_it`.
- [ ] A client that connects is sent every edit. A mesh finished against older edits is dropped and built again. The old mesh is drawn until the new one is ready.
- [ ] In KSP: a crater made beside a landed vessel, pictured before and after, with the milliseconds from command to drawn. Commit.

### Task 10: Findings

**Files:** `server/nova-terrain/FINDINGS.md`

- [ ] For each no-go: the answer, the measurement, and what was not measured. Frame rate on real graphics is the owner's to test: give the steps.
- [ ] For each goal: done, partly or not, with pictures. Known faults. What a real build would do differently.
- [ ] A fresh reviewer reads the whole branch; fix what is important, list the rest.
- [ ] `just test` and `just viewer-cases` pass, or their failures are listed. Commit.
