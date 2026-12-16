# Server-side Aerodynamics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The server builds each vessel's aerodynamic model from the shapes KSP reports and Nova's definitions, serves the editor's analysis from it, and KSP flies on it with stock's drag and lift off (the design's Phases 1 and 2).

**Architecture:** A pure, deterministic crate `server/nova-aero` voxelises a vessel from its parts' convex pieces, takes the area distribution, and builds per-part coefficients (Mach curves combined with closed-form angle laws), wings from `[wing]`, parachutes from `[parachute]`; it also holds the evaluator and the static stability analysis. `nova-server` adapts its world and craft document to the crate, builds models on the worker pool when a vessel's shape changes, serves the editor's analysis on a topic of its own, and sends models to KSP in `Reconcile`, `Separate` and `SetAeroModel`. KSP measures part shapes once per install, and each physics frame evaluates the model with a C# port of the evaluator and applies the forces, with stock's aerodynamic forces patched off for simulated parts. The scripted client flies on the Rust evaluator.

**Tech Stack:** Rust 2021 (workspace crates, prost), C# .NET Framework 4.8 (Harmony, protobuf-net) for the client, a net8.0 console for checking the C# evaluator, the KSP harness (Rust) for KSP-in-the-loop.

**Spec:** `docs/superpowers/specs/2026-12-16-aero-design.md` (the design; its Phases table is the scope), with `specs/design/aero.md` (rules AERO-1..19), `specs/architecture.md` D27 and §5.8, `specs/part-data.md` §9.2, and the physics reference `docs/superpowers/specs/2026-12-16-aero-far-study.md` (cited below as "study §n"; implement textbook physics, never the defects its §10.2–§10.4 lists).

Run every command from `/home/alx/dev/nova/.worktrees/aero` (branch `aero`).

## Decisions

Each is binding on every task. One line of reason each.

1. **Crate layout.** `server/nova-aero` (lib, no dependencies outside `std`; modules `geometry`, `voxel`, `sections`, `body`, `wing`, `model`, `eval`, `stability`, `cases`). The server's adapter is `server/nova-server/src/aero.rs`. The client's C# is `plugins/Nova.Client/Aero/` (`AeroEval.cs` pure C# with no Unity or protobuf types; `AeroProto.cs` converts from protobuf; `PartShapes.cs` measures; `AeroForces.cs` applies). *Reason:* the evaluator is shared by the server, the scripted client and (ported) KSP, so it lives in a crate with nothing the C# port cannot mirror.
2. **Part shapes on the wire are convex pieces given by support points.** Per part and shape state: a list of pieces, one per collider (or per renderer mesh where FAR's rule rejects the colliders, study §1.1.3), each the vertices of that mesh that are extreme along any of 162 fixed directions (icosphere, subdivision 2), at most 162 points, as packed `float` triples in the part's axes. The server turns each piece into a 162-plane k-DOP (`n_k·x ≤ h_k`). *Reason:* KSP's own colliders are convex pieces (PhysX requires convex mesh colliders on non-kinematic rigid bodies), so their union is the shape KSP's physics already uses; support points need no hull or decimation algorithm on either side, bound each piece to ~2 KB, and a k-DOP voxelises by intersecting half-space intervals along a line. A concave renderer mesh (an engine bell's inside) becomes its hull: accepted.
3. **Voxel budget and grid.** FAR's: 250,000 cells for a vessel with a command part, 20,000 otherwise and for each part's "alone" build. Cubic cells, edge `cbrt(bounding-box volume / budget)`, grid padded by one empty cell on every side, aligned with the vessel frame (the root part's rest axes). A cell's fill is its volume fraction: each piece is scanned along the grid axis in which it is thinnest, on a 4×4 lattice of lines per cell, exact along the line. *Reason:* FAR's figures are the design's starting point (open question 2); scanning along the thin axis keeps thin panels (wings) from vanishing between sample lines.
4. **Table resolution.** Mach curves at 25 fixed knots, `MACH_KNOTS = [0, 0.3, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.2, 1.35, 1.5, 1.75, 2, 2.5, 3, 4, 5, 7, 10, 15, 25]`, interpolated linearly, held at the end values outside. α and β are **not** tabulated: each term's dependence on the flow direction is its closed-form law (slender-body `sin 2α cos(α/2)`, crossflow `sin²α`, axial `cos²α`, wing `sin α cos α` with stall), evaluated over the whole sphere. Reynolds is a separate factor (the skin-friction law at the frame's Reynolds number). *Reason:* the build's integrals depend on Mach (wave drag from oblique cuts), the angle laws are analytic, and a 2-D angle table per part would cost megabytes per vessel and lose accuracy near α = 0. This departs from the design doc's "tables against Mach, α, β" in form only; the evaluator stays a look-up and a sum.
5. **α beyond the table** does not arise: every flow direction on the sphere is evaluated by the angle laws; Mach above 25 holds the last knot; flow slower than 0.1 m/s or air with density 0 gives no force.
6. **Stock's aerodynamics off, per part.** Harmony prefixes on `FlightIntegrator.ApplyAeroDrag(Part, Rigidbody, ForceMode)` and `FlightIntegrator.ApplyAeroLift(Part, Rigidbody, ForceMode)` that skip the original for a part whose `NovaPartModule` holds a model; postfixes on `FlightIntegrator.CalculateAreaExposed(Part)` and `FlightIntegrator.CalculateAreaRadiative(Part)` that return the model's areas for such a part; a postfix on `FlightIntegrator.UpdateAerodynamics(Part)` that sets `part.rb.angularDrag = 0` and `part.ShieldedFromAirstream` from the model. *Reason:* `PhysicsGlobals.ApplyDrag` is global and would also stop drag on parts Nova does not simulate; skipping only the two `Apply*` calls leaves stock computing `dynamicPressurekPa`, `mach` and the rest that its thermal model reads (`~/dev/ksp-src/Assembly-CSharp/FlightIntegrator.cs` lines 5899, 5938, 5981, 6547, 6607).
7. **Frames.** Every vector in a model is in the part's own axes as KSP has them (as `AttachNode.position`). Rotation-induced velocity is `v + ω × p`, componentwise as Unity's `Vector3.Cross`. Forces are newtons in Rust and in the model; the client divides by 1000 for KSP's kN.
8. **Body force on a part** acts at three points (axial, potential, crossflow), each the weighted centroid of the slices the part has a share of; a slice's share goes to the parts with exposed faces in it, by exposed face area (study §2.3); a slice with no exposed face shares by fill.
9. **Wings.** Planform from `[wing]`: the panel lies in the part's X–Y plane, span along the part's −X (times −1 when the prefab's surface node points along −X, study §5.A.2), leading edge toward +Y, normal +Z rotated about the span by the incidence, root mid-chord at `root_offset_m` (default the origin). Panels joined in the part tree whose normals are parallel (|n·n′| ≥ 0.98) form one half-wing; its aspect ratio is `2b²/S` (reflected across the body), clamped to [0.25, 30]. *Reason:* the part tree is the server's (design: "not by raycasts"); a half-wing reflected in the body is the image-plane model, and it gives a lone fin its proper aspect ratio too.
10. **Wing interaction (AERO-11).** Downwash is a per-wing factor fixed at build: for each other half-wing U whose aerodynamic centre is ahead of W's by more than 0.1 m along the vessel axis, `dε/dα += 2·CLα_U(0)/(π·AR_U) · o / (1 + (2h/b_U)²)` (o: the share of W's span inside U's, projected on U's span line; h: distance of W's AC from U's plane); `downwash_factor = clamp(1 − Σ dε/dα, 0, 1)`. Shielding: a wing's lift is scaled by `exposure = clamp(exposed wetted area / alone wetted area, 0, 1)`.
11. **Rebuilds.** A vessel's model is rebuilt when its *aero key* (structure revision, and each deployable part's settled shape state) changes, at most once per 1.6 s of UT (FAR's 80 ticks); `Separate` and `Reconcile` build their vessels at once, unthrottled. Between a client-reported break-up and the new model, a part whose vessel is not the model's flies on its `alone` coefficients.
12. **Variants and states.** Shapes are measured for the base variant only (Nova does not choose variants yet). A part with a deploy animation is measured at both ends (`FOLDED`, `EXTENDED`); the model uses the state the part last settled in; interpolation while moving is not built (a porting issue, Task 20).
13. **Editor analysis** is a topic of its own, `EDITOR_AERO` (payload `EditorAero`), with a topic command `SetAeroCondition`; recomputed when the document's revision or the condition changes, never per frame. Default condition Mach 0.5, altitude 1,000 m, α 5°, over the launch site's body.
14. **Parachutes** are a term of the model (`Canopy`), not a shape. Server state: stowed, armed (its stage fired), semi-deployed (air at `min_pressure_atm` or more), fully deployed (below `deploy_altitude_m`, opening over `deploy_s`), cut (torn above `max_deploy_q_pa`). `PartOutput.chute` carries the drag share as a `Ramp`. The client draws the canopy by posing animations the definition names (`semi_animation`, `full_animation`, `canopy_transform`), as `deploy_animation` already is for panels.
15. **Checking the C# port.** `cargo test -p nova-aero` writes and checks `server/nova-aero/tests/cases.txt` (models, flows, expected forces); `plugins/Nova.AeroCases` (net8.0 console compiling `plugins/Nova.Client/Aero/AeroEval.cs`) reads it and must agree to 1e-9 relative; `just aero-cases` runs it and CI runs it in the plugins job.
16. **Test-only parts.** The server's fixtures gain a nose cone, a fin and a parachute (hand-written shapes in a fixture shapes file). The KSP harness flies a stand-in definition for stock's `parachuteSingle` kept in `tools/ksp-harness/fixtures/aero/` with `stand_in = true`, never in `data/`. No definition for a stock wing, fin or parachute is added to `data/` (that is the owner's design; Task 20 files it).
17. **Stability's eigenvalues** come from the characteristic polynomial (Faddeev–LeVerrier) and a fixed-iteration Durand–Kerner root finder: no linear-algebra crate, deterministic.

## Global Constraints

From `CLAUDE.md`, binding on every task:

- The server core is synchronous and deterministic: no IO, no wall clock; the same inputs give the same outputs, the same bytes on any number of worker threads. Nothing a peer sends may make it panic.
- Work fanned out goes through `pool.rs` (`Pool::map`), results merged in id order; a task gets `&mut` to its own item only.
- Each fact has one source: shapes, attach nodes, bounds and the atmosphere are KSP's (reported, or extracted from a KSP earlier); everything simulated is Nova's TOML. Never derive Nova data from stock `MODULE` nodes or work it out in C#.
- Definitions: TOML, units in key names (`_m`, `_m2`, `_deg`, `_pa`, `_atm`, `_s`, `_n`), read strictly; the format is documented once in `server/nova-server/src/defs.rs`. An attribute the server does not act on yet is listed in `defs::UNUSED_ATTRIBUTES`; teaching it means taking it off the list.
- Edit `.proto` files, never generated code. Bump `PROTOCOL_VERSION_CURRENT` in `nova_control.proto` (now 18) or `nova_topics.proto` (now 26) in the same commit as any change to that file; run `just ui-proto` after `nova_topics.proto` changes and `just client-build` after `nova_control.proto` changes.
- No PAW controls, no `[KSPField(isPersistant)]`; part modules render from current server state and hold no gameplay state.
- No migration or fallback code for old saves, crafts or protocol versions.
- Specs state intent only, present tense; a change to player-visible behaviour updates its spec in the same commit; gaps go to GitHub issues labelled `porting` (Task 20 only, since `aero` is not merged).
- Tests cite rule ids (`AERO-n`) in their names or doc comments; numbers come from the design (textbook laws, the rules' examples), never from fixtures.
- Text a player may read names parts by title, never by id.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

The inputs no task's main tests exercise that are most likely to bite. Each has a test in the task named.

1. **A part with no shape** (KSP did not report one, nothing was extracted): it is left out of the voxels, makes no body force, keeps its wing/canopy terms, and the editor names it in `unshaped_parts`; nothing panics (Task 4 `a_part_with_no_shape_makes_no_body_force`, Task 13 `editor_aero_names_parts_without_a_shape`).
2. **Still air and vacuum:** zero velocity, density 0, temperature 0 give exactly zero force and no NaN (Task 6 `still_air_and_vacuum_give_zero_force_and_no_nan`; C# the same cases in Task 16).
3. **Flow exactly along or across the axis** (α = 0°, 90°, 180°, and β = ±90°): finite, continuous forces (Task 6 `forces_are_continuous_through_alpha_0_90_180`).
4. **Hostile shapes from a peer:** NaN or huge coordinates, a million points, thousands of pieces, a flat or one-point piece: refused with a message naming the part, or (degenerate) thickened, never a panic (Task 1 `degenerate_pieces_are_thickened_not_dropped`, Task 9 `report_part_geometry_refuses_bad_shapes`).
5. **A separation inside the rebuild window:** both resulting vessels get models in the `Separate` itself, whatever the rate limit (Task 14 `separate_carries_both_models_inside_the_rebuild_window`).

---

## Phase 1: shapes, the body model and the editor's analysis (flight unchanged)

### Task 1: `nova-aero` crate, geometry and flow laws

**Files:**
- Create: `server/nova-aero/Cargo.toml`, `server/nova-aero/src/lib.rs`, `server/nova-aero/src/geometry.rs`, `server/nova-aero/src/flow.rs`, `server/nova-aero/src/curve.rs`
- Test: unit tests in each file

**Interfaces:**
- Produces (in `geometry`):
  - `pub type V3 = [f64; 3];` and small helpers `add, sub, scale, dot, cross, norm, unit` (cross componentwise as Unity's `Vector3.Cross`).
  - `pub fn directions() -> &'static [V3]` — 162 unit vectors, the vertices of an icosahedron subdivided twice, normalised, in a fixed generated order.
  - `pub struct Pose { pub position: V3, pub rotation: [f64; 4] }` (quaternion x, y, z, w; KSP's `orgRot` convention) with `fn apply(&self, p: V3) -> V3`, `fn rotate(&self, v: V3) -> V3`, `fn inverse(&self) -> Pose`, `fn then(&self, child: &Pose) -> Pose`.
  - `pub struct Piece { pub points: Vec<V3>, pub normals: Vec<V3>, pub offsets: Vec<f64> }` — half-spaces `normals[k]·x ≤ offsets[k]`, `points` the support points (bounds come from them).
  - `impl Piece { pub fn from_points(points: &[V3]) -> Option<Piece>; pub fn transformed(&self, pose: &Pose) -> Piece; pub fn bounds(&self) -> (V3, V3); pub fn line_interval(&self, origin: V3, axis: usize) -> Option<(f64, f64)> }` — `line_interval` intersects the half-spaces along the grid axis `axis` (0, 1, 2) through `origin`.
  - `pub const MIN_THICKNESS_M: f64 = 0.01;` `pub const MAX_POINTS: usize = 512; pub const MAX_PIECES: usize = 64; pub const MAX_COORD_M: f64 = 1000.0;`
  - `pub struct PartShape { pub pieces: Vec<Piece> }`
  - `pub mod test_shapes` (public, used by later tasks' tests): `sphere(r) -> Vec<V3>`, `cylinder(r, length, segments) -> Vec<V3>` (axis +Y, centred), `cuboid(half: V3) -> Vec<V3>`, `frustum(r_bottom, r_top, y_bottom, y_top, segments) -> Vec<V3>`, `plate(span, chord, thickness) -> Vec<V3>`, `sears_haack(length, r_max, slices) -> Vec<Vec<V3>>` (one frustum per slice along +Y, nose at +Y).
- Produces (in `flow`): `pub fn viscosity_pa_s(temperature_k: f64) -> f64` (Sutherland: μ₀ = 1.716e-5 Pa·s at 273.15 K, S = 110.4 K); `pub fn skin_friction(reynolds: f64, mach: f64) -> f64` (laminar Blasius `1.328/√Re` below Re 5×10⁵, Prandtl–Schlichting `0.455/(log₁₀Re)^2.58 − 1700/Re` above, turbulent part times `(1 + 0.144 M²)^-0.65`, Re floored at 1, result capped at 0.075, the rarefied limit); `pub fn smoothstep(x0: f64, x1: f64, x: f64) -> f64` (cubic, 0 below x0, 1 above x1, zero slope at both ends).
- Produces (in `curve`): `pub const MACH_KNOTS: [f64; 25]` (Decision 4); `#[derive(Clone, Debug, PartialEq)] pub struct MachCurve(pub [f64; 25]);` with `fn at(&self, mach: f64) -> f64` (linear, held outside), `fn from_fn(f: impl Fn(f64) -> f64) -> MachCurve`, `fn zero()`, `fn add_scaled(&mut self, other: &MachCurve, k: f64)`.

- [ ] **Step 1: Write the failing tests.** In `geometry.rs`: `directions_are_162_distinct_unit_vectors_and_cover_the_sphere` (every |d| = 1 to 1e-12; min pairwise angle > 5°; for 1000 fixed pseudo-random unit vectors u, `max_k d_k·u > 0.97`). `a_kdop_holds_its_points_and_little_more` (a cube of half 1 from `cuboid`: every point inside; the point (1.05, 0, 0) outside; bounds exactly ±1). `line_interval_through_a_sphere_is_its_chord` (sphere r 1 of 2562 points, line along axis 1 at x = 0.6, z = 0: interval ≈ ±0.8 within 2 %). `poses_compose_and_invert` (random poses: `p.then(&q).apply(x) == p.apply(q.apply(x))`, `p.inverse().apply(p.apply(x)) == x` to 1e-12). `degenerate_pieces_are_thickened_not_dropped` (a flat square of points gives a piece whose thinnest extent is `MIN_THICKNESS_M`; a single point gives a cube of that edge; NaN or |coord| > `MAX_COORD_M` or more than `MAX_POINTS` points gives `None`). In `flow.rs`: `skin_friction_follows_blasius_below_transition_and_schlichting_above_it` (AERO-5: equals `1.328/sqrt(1e5)` at Re 1e5, M 0; equals `0.455/7f64.powf(2.58) - 1700/1e7` at Re 1e7, M 0; strictly decreasing over Re 1e3..1e9 sampled each decade except across the transition; at M 2 the turbulent value is `(1+0.144*4)^-0.65` times the M 0 one). `sutherland_matches_the_reference_viscosity` (μ(273.15) = 1.716e-5 exactly; μ(300) ≈ 1.846e-5 within 0.5 %). In `curve.rs`: `mach_curves_interpolate_linearly_and_hold_outside`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p nova-aero` → does not compile (crate missing).
- [ ] **Step 3: Implement.** `Cargo.toml` with `version.workspace = true` etc. as `server/nova-server/Cargo.toml` and no dependencies. `from_points` computes `offsets[k] = max_i d_k·p_i`; thickening: for any direction pair ±d_k with `offsets[k] + offsets[opposite] < MIN_THICKNESS_M`, push both outward equally. `transformed` rotates normals and points and adds `n'·t` to offsets.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS. `just test` → PASS.
- [ ] **Step 5: Commit.** `git add server/nova-aero && git commit -m "feat(aero): nova-aero crate: convex pieces, poses, flow laws, Mach curves"` (message ending with the co-author line).

### Task 2: Voxeliser

**Files:**
- Create: `server/nova-aero/src/voxel.rs`
- Modify: `server/nova-aero/src/lib.rs`

**Interfaces:**
- Consumes: Task 1 (`Piece`, `PartShape`, `Pose`, `V3`).
- Produces:
  - `pub struct VoxelPart<'a> { pub index: usize, pub pose: Pose, pub shape: &'a PartShape }` (pose: rest pose in the vessel frame).
  - `pub struct Grid { pub cell_m: f64, pub origin: V3, pub dims: [usize; 3], pub fill: Vec<f32>, pub owner: Vec<u32>, pub exterior: Vec<bool> }` — `owner` is `u32::MAX` for empty; index `i + dims[0]*(j + dims[1]*k)`.
  - `pub fn voxelise(parts: &[VoxelPart], budget: u32) -> Grid` — Decision 3. Fill of a cell is the sum over pieces of their volume fraction in it, clamped to 1. Owner: the part with the largest fill in the cell, ties to the lower `index`. `exterior`: a 6-connected flood from the padding over cells with fill < 0.5.
  - `pub struct Exposure { pub faces_m2: [f64; 6], pub wetted_m2: f64 }` (faces in vessel axes +x, −x, +y, −y, +z, −z).
  - `pub fn exposure(grid: &Grid, parts: usize) -> Vec<Exposure>` — a face is exposed where a cell with fill ≥ 0.5 meets an exterior cell; it counts to the cell's owner. Wetted area: each surface cell's exposed face area divided by `|n_x| + |n_y| + |n_z|` of its unit normal, the normal from the central-difference gradient of `fill` over its 3×3×3 neighbourhood (faces counted per unit true area equal the normal's 1-norm).
  - `impl Grid { pub fn solid(&self, cell: usize) -> f64 }` — `fill` for non-exterior cells with fill ≥ 0.5 or enclosed (not exterior) empty cells count 1.0 (a cavity inside the shape is part of the cross-section, so a part inside a fairing changes no area).

- [ ] **Step 1: Write the failing tests** (in `voxel.rs`, each building pieces with `test_shapes`): `a_sphere_voxelises_to_its_volume_and_area` (r 1: Σ solid × cell³ = 4π/3 within 2 %; wetted 4π within 5 %). `a_cylinder_and_a_box_have_their_wetted_areas` (cylinder r 0.625, length 4 (with ends): `2πrL + 2πr²` within 5 %; box 1×2×3: 22 within 5 %; both also rotated 30° about two axes, still within 5 %). `a_thin_plate_does_not_vanish` (a plate 4 × 1 × 0.03 m: Σ fill × cell³ = 0.12 within 10 %; wetted ≈ 8 within 10 %). `a_part_inside_another_is_shielded` (AERO-2: a cylinder r 0.5 inside a cylinder r 1: the inner part's exposure is all zero; the grid's `solid` sum is the outer cylinder's alone, bit for bit, and so is the outer part's exposure). `parts_that_touch_present_no_faces_to_each_other` (AERO-2: two cylinders stacked end to end: total wetted = one cylinder of twice the length within 3 %). `voxelising_is_deterministic` (the same input twice gives equal `Grid`s, compared with `==` on every field). `the_budget_bounds_the_cells` (cells ≤ budget × 1.3 including padding for both budgets).
- [ ] **Step 2: Run.** `cargo test -p nova-aero voxel` → FAIL (module missing).
- [ ] **Step 3: Implement** `voxelise` and `exposure` per the Interfaces. Per piece: choose the grid axis of its smallest AABB extent; for each cell column on the 4×4 sub-lattice of the other two axes inside the piece's AABB, `line_interval` gives `[t0, t1]`; add `(overlap with each cell along the line) / cell_m / 16` to each cell's fill.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): voxelise a vessel from convex pieces; exposure and wetted area`.

### Task 3: Sections, area distribution and wave drag

**Files:**
- Create: `server/nova-aero/src/sections.rs`
- Modify: `server/nova-aero/src/lib.rs`

**Interfaces:**
- Consumes: Task 2 (`Grid`, `exposure`), Task 1 (`MachCurve`, `MACH_KNOTS`, `smoothstep`).
- Produces:
  - `pub struct Sections { pub axis: usize, pub forward: bool, pub dx: f64, pub x0: f64, pub area: Vec<f64>, pub smoothed: Vec<f64>, pub d1: Vec<f64>, pub d2: Vec<f64>, pub centroid: Vec<V3>, pub flatness: Vec<f64>, pub flat_normal: Vec<V3>, pub share: Vec<Vec<(u32, f64)>>, pub length_m: f64, pub max_area_m2: f64 }` — slice 0 at the nose (the +axis end), `share[i]` the parts' weights in slice i (Decision 8, summing to 1).
  - `pub fn sections(grid: &Grid, parts: &[Exposure]) -> Sections` — main axis: the vessel-frame axis of the solid's longest extent, ties to Y, then X, then Z; the nose is the +axis end. Area per slice from `Grid::solid`. Flatness `F = sqrt(λ_max / λ_min)` of the slice's second moments of area about its centroid (study §10.5: no fourth root), `flat_normal` along the λ_max principal direction (the direction the section is widest in); F = 1 for a round or empty slice. Smoothing: Gaussian σ = 0.015 L, kernel half-width ⌈3σ/dx⌉, two passes on the area, one on `d2`; derivatives by central differences.
  - `pub fn wave_drag_m2(grid: &Grid, s: &Sections, mach: f64, forward: bool) -> (f64, Vec<f64>)` — the slender-body (von Kármán) wave drag `D/q` at `mach ≥ 1` and each slice's contribution (summing to it). At Mach 1 the slices are normal cuts; above, the area distributions of oblique Mach-plane cuts at 8 roll angles θ = kπ/4 (each solid cell binned by `x − β(y cos θ + z sin θ)`, β = √(M²−1), x measured nose-to-tail, y, z lateral about the solid's centroid line; bin volume / dx is the projected cut area), each smoothed as above, `D = mean over θ`. Discrete integral: `D/q = −(dx²/2π) Σ_i Σ_j A″_i A″_j K(|i−j|)`, `K(j) = ln dx + ½[(j+1)² ln(j+1) − 2j² ln j + (j−1)² ln|j−1|] − 3/2` (cell-averaged `ln|x−ξ|`; `0·ln 0 = 0`). The area behind the last slice is held at its value for as many slices again (the wake). `forward = false` reverses the distribution.
  - `pub fn critical_mach(s: &Sections) -> f64` — study §3.6 (FAR's fineness table and roughness factor), stated there in full.
  - `pub fn wave_curve(grid: &Grid, s: &Sections, forward: bool) -> (MachCurve, Vec<MachCurve>)` — total and per-slice: 0 below `critical_mach`, `D(1)·smoothstep(M_crit, 1, M)` between, the oblique-cut value at each knot ≥ 1 up to 3, then blended linearly toward the Newtonian drag `Σ newtonian_m2` (below) by `w = clamp((M − 3)/7, 0, 1)`; per slice the same blend of its wave contribution and its Newtonian `H`.
  - `pub fn newtonian_m2(s: &Sections, forward: bool) -> Vec<f64>` — per slice, study §3.3 `H` (positive drag area, zero where the area does not grow toward the flow).

- [ ] **Step 1: Write the failing tests.** `a_cylinder_has_area_pi_r_squared_along_its_length` (r 0.625, length 6 along Y: every slice between 1 m from each end within 2 % of π r²; axis = 1). `a_sears_haack_body_has_its_closed_form_wave_drag` (AERO-7: length 10, r_max 0.5, 200 frustum slices, budget 250,000: `wave_drag_m2(M=1)` within 5 % of `9π A_max² / (2 L²)`, A_max = π r_max²; forward and backward agree within 2 %). `equal_area_distributions_have_equal_wave_drag` (AERO-7 area rule: a cylinder r and a square box of side r√π, same length, same ogive nose built from frustums: D(1) within 1 %, D(1.2) within 3 %). `a_waisted_body_has_less_wave_drag_than_a_straight_one_with_the_same_wings` (AERO-7's example: a cylinder with a pair of plate wings added at mid-length, against the same with the body's radius reduced under the wings so `A(x)` stays that of the bare cylinder: D(1) of the waisted one is lower). `the_drag_rise_begins_earlier_and_peaks_higher_for_an_abrupt_body` (AERO-7: a blunt cylinder against a Sears–Haack body of the same length and volume: `critical_mach` lower and `wave_curve` at Mach 1 higher). `flatness_is_the_ratio_of_the_section_widths` (a box 2 × 1 cross-section: F within 5 % of 2, flat normal along the 2 m side). `shares_sum_to_one`.
- [ ] **Step 2: Run.** `cargo test -p nova-aero sections` → FAIL.
- [ ] **Step 3: Implement** per the Interfaces.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): area distribution, oblique cuts and slender-body wave drag`.

### Task 4: The body model

**Files:**
- Create: `server/nova-aero/src/body.rs`, `server/nova-aero/src/model.rs`
- Modify: `server/nova-aero/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces (in `model`, the types every later task uses):
  - `pub struct WingPlanform { pub span_m: f64, pub root_chord_m: f64, pub tip_chord_m: f64, pub sweep_deg: f64, pub incidence_deg: f64, pub thickness_ratio: f64, pub root_offset_m: V3, pub mirrored: bool }` (`mirrored`: the prefab's surface node points along −X; Decision 9).
  - `pub struct Canopy { pub area_m2: f64, pub drag_coefficient: f64, pub point: V3 }`
  - `pub struct AeroPart { pub id: u32, pub parent: u32, pub pose: Pose, pub shape: Option<Arc<PartShape>>, pub wing: Option<WingPlanform>, pub canopy: Option<Canopy> }` (`parent` 0 for the root; `pose` the rest pose relative to the root).
  - `pub struct VesselShape { pub parts: Vec<AeroPart>, pub controlled: bool }`; `pub const BUDGET_CONTROLLED: u32 = 250_000; pub const BUDGET_DEBRIS: u32 = 20_000;`
  - `#[derive(Clone, Debug, PartialEq)] pub struct BodyCoeffs { pub axis: V3, pub flat_normal: V3, pub flatness: f64, pub reference_length_m: f64, pub skin_m2: f64, pub form_factor: f64, pub axial_forward_m2: MachCurve, pub axial_backward_m2: MachCurve, pub base_m2: MachCurve, pub axial_point: V3, pub potential_forward_m2: f64, pub potential_forward_point: V3, pub potential_backward_m2: f64, pub potential_backward_point: V3, pub crossflow_m2: f64, pub crossflow_point: V3 }` — all in the part's axes; `BodyCoeffs::none()` for a part with no share.
  - `#[derive(Clone, Debug, PartialEq)] pub struct PartModel { pub id: u32, pub body: BodyCoeffs, pub alone: BodyCoeffs, pub wing: Option<WingCoeffs>, pub canopy: Option<Canopy>, pub exposed_faces_m2: [f64; 6], pub wetted_m2: f64, pub shielded: bool }` (`WingCoeffs` is declared in Task 5; until then `wing` is always `None` — declare `pub struct WingCoeffs;` as a placeholder here and replace it in Task 5).
  - `#[derive(Clone, Debug, PartialEq)] pub struct Model { pub reference_length_m: f64, pub axis: V3, pub parts: Vec<PartModel>, pub area: Vec<(f64, f64)>, pub unshaped: Vec<u32> }` (`parts` in input order; `area`: (distance from the nose, smoothed area) per slice; `unshaped`: ids of parts with no shape).
  - `pub fn build(vessel: &VesselShape) -> Model` — voxelise (budget by `controlled`), sections, per-part body coefficients; each part's `alone` from `build` of that part by itself at `BUDGET_DEBRIS` (its axis then its own longest).
- Produces (in `body`): `pub fn body_coeffs(grid, sections, exposures) -> Vec<BodyCoeffs>` (vessel axes; `build` rotates into part axes). Per slice i, for part p with weight w = share:
  - skin: `skin_m2 += w · S_wet,i` with `S_wet,i` the slice's exposed wetted area (no division by the slice count: study §10.2 item 1); `form_factor = 1 + 60/FR³ + 0.0025·FR` (FR = L / equivalent diameter of A_max), one value per vessel.
  - axial forward pressure (positive drag area): subsonic `0.325·H_i·φ_i·λ` (φ = sin⁸θ of the slice's cone angle, λ = 1/(1 + FR/2); study §3.3, §3.5) held to `M_crit`, the per-slice wave contribution from `wave_curve` on top; backward the same with the distribution reversed.
  - base (forward flow only): `B_i = 0.21·|ΔA_c|` on slices where the area shrinks toward the tail (study §3.5, without FAR's clamps), as a curve: 0.2 B below `M_crit`, linear to B at Mach 1, `B/M²` above.
  - potential (AERO-8): `potential_forward_m2 += w · max(0, A_i − A_{i−1})` (area growing toward the tail as the flow meets it nose-first), point the w·ΔA-weighted centroid; backward with growth toward the nose.
  - crossflow: `crossflow_m2 += w · 2 r_i dx` (r_i = √(A_i/π)), point the weighted centroid.
  - flatness and flat normal: the w·A-weighted means.

- [ ] **Step 1: Write the failing tests** (in `model.rs`; a helper `eval_axial(model, mach)` may sum `axial_forward_m2.at(mach) + skin·Cf·FF` across parts for the assertions, using `flow::skin_friction` at Re 1e7): `three_tanks_have_the_drag_of_one_long_tank` (AERO-2's example: three cylinders r 0.625 × 1.875 m stacked vs one of 5.625 m: Σ axial forward at Mach 0.5, 1.0 and 2.0 within 2 %; Σ skin_m2 within 2 %; Σ crossflow within 2 %). `a_part_inside_a_fairing_changes_nothing` (AERO-2: a long cylinder r 1 and a small cylinder inside it, against the long cylinder alone: every coefficient of the long cylinder equal (`==`); the inner part's `body == BodyCoeffs::none()` and `shielded`). `a_symmetric_vessel_has_its_normal_force_points_on_its_plane_of_symmetry` (a cylinder with four box fins at 90°: Σ crossflow point and potential points have |x|, |z| < 1e-9 in the vessel frame). `a_slender_body_has_more_normal_force_per_frontal_area_than_a_stubby_one` (AERO-8: L/D 10 against L/D 2, same diameter: (potential + crossflow)/A_max larger). `a_part_with_no_shape_makes_no_body_force` (Review Focus 1: a vessel of a cylinder and a part with `shape: None`: that part's `body` and `alone` are `none()`, its id is in `unshaped`; the cylinder's coefficients equal those of the cylinder alone). `the_build_is_deterministic` (`build` twice: `==`). `alone_is_the_part_by_itself` (a two-part stack: part 2's `alone` equals part 2's `body` in a vessel of part 2 only).
- [ ] **Step 2: Run.** `cargo test -p nova-aero model` → FAIL.
- [ ] **Step 3: Implement** per the Interfaces.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): body model: skin friction, pressure, base and wave drag, body lift per part`.

### Task 5: Wings

**Files:**
- Create: `server/nova-aero/src/wing.rs`
- Modify: `server/nova-aero/src/model.rs` (replace the `WingCoeffs` placeholder; `build` fills `wing`)

**Interfaces:**
- Consumes: `WingPlanform`, `AeroPart`, `Model`, `build` (Task 4).
- Produces:
  - `#[derive(Clone, Debug, PartialEq)] pub struct WingCoeffs { pub normal: V3, pub chord: V3, pub span: V3, pub area_m2: f64, pub mac_m: f64, pub aspect_ratio: f64, pub downwash_factor: f64, pub exposure: f64, pub lift_slope_per_rad: MachCurve, pub stall_angle_rad: MachCurve, pub wave_drag: MachCurve, pub induced_factor: MachCurve, pub ac_subsonic: V3, pub ac_supersonic: V3 }` (vectors in part axes; `chord` points forward toward the leading edge).
  - `pub fn half_wings(parts: &[AeroPart]) -> Vec<Vec<usize>>` — Decision 9 grouping (indices into `parts`, sorted; groups sorted by first index).
  - `pub fn wing_coeffs(vessel: &VesselShape, model_axis: V3, exposures: &[Exposure], alone_wetted: &[f64]) -> Vec<Option<WingCoeffs>>`. Per wing: area `S = span·(root+tip)/2`, `MAC = (2/3)·root·(1+λ+λ²)/(1+λ)`, AR per Decision 9; lift slope subsonic Helmbold/DATCOM `2πA / (2 + √(A²(β² + tan²Λ_½) + 4))` with `β² = 1 − M²` frozen at its Mach-0.9 value above 0.9 (study §5.B.2; Λ_½ from the quarter-chord sweep and taper by planform geometry with the textbook factor, not FAR's doubled one, study §5.A.3), supersonic Ackeret `4/√(M²−1)·(1 − 1/(2Aβ))` floored at 0 and evaluated with β floored at √0.44, blended by `smoothstep(0.8, 1.4, M)` (the correct sign, study §10.4); stall angle `1.6/CLα` below Mach 0.8, 60° above 1.4, linear between (study §5.C.1, lower for higher AR, AERO-10); wave drag `wave_drag` per study §5.D.2 (DATCOM 4.1.5.1: zero below `M_dd = 0.8/√cos Λ_LE`, smoothstep to `0.025·cos^2.5 Λ_LE·(τ/0.048)²` at `M_pk = 1.1/√cos Λ_LE`, blended from `min(M_pk, 1.2)` to 1.4 into the linear supersonic value `4τ²/β`, or `4τ²/tan Λ_LE` for a subsonic leading edge; τ = `thickness_ratio`, not FAR's fixed 4.8 %) — the skin-friction part of the profile drag is the evaluator's (`2.2·Cf` on the MAC's Reynolds number, Task 6); induced factor `1/(π A e)` subsonic, `β/(π A e)` above 1.4, blended as study §5.D.3, with Oswald `e` from Nita–Scholz (study §5.D.3 steps 1–5, with `Cd0 = 2.2·Cf(Re 10⁷, M 0)`, the profile drag at a typical flight Reynolds number); AC at the quarter MAC subsonic and half MAC supersonic at the MAC's spanwise station; downwash per Decision 10; exposure per Decision 10.

- [ ] **Step 1: Write the failing tests.** `an_unswept_wing_has_the_lifting_line_slope` (AERO-9: half-wings of AR 6, 8, 12 (unswept, taper 1), Mach 0: `lift_slope.at(0)` within 5 % of `2πA/(A+2)`). `lift_slope_rises_toward_mach_1_and_falls_beyond` (AERO-9: at(0.8) > at(0) and at(2) < at(1.4)). `sweep_lowers_the_lift_slope` (AERO-9: 35° against 0° at Mach 0). `higher_aspect_ratio_stalls_earlier` (AERO-10: stall angle at Mach 0 of AR 10 < AR 3). `a_tail_behind_a_wing_gets_downwash_and_one_far_above_does_not` (AERO-11: tail in the wing's plane 5 m behind: factor < 0.8; the same tail 50 m above: > 0.99; a lone wing 1.0). `a_wing_inside_a_fairing_has_no_exposure` (AERO-2 with AERO-9: 0.0). `panels_joined_in_the_tree_make_one_half_wing` (two 2 m panels, one the other's child, coplanar: one group, AR = 2·4²/S; the same two at 90°: two groups). `oswald_factor_is_near_one_for_a_tapered_unswept_wing` (taper 0.45, AR 8, sweep 0: e_theo ≥ 0.98).
- [ ] **Step 2: Run.** `cargo test -p nova-aero wing` → FAIL.
- [ ] **Step 3: Implement.** Wings are voxelised like any part (their shapes give skin friction and volume wave drag; study §10.2 item 12 is intended); `wing_coeffs` adds lift on top.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): wings from planforms: lift slope, stall, induced drag, downwash`.

### Task 6: The evaluator and the shared cases

**Files:**
- Create: `server/nova-aero/src/eval.rs`, `server/nova-aero/src/cases.rs`, `server/nova-aero/tests/cases.txt` (generated, checked in), `server/nova-aero/tests/cases.rs`

**Interfaces:**
- Consumes: `Model`, `PartModel`, `BodyCoeffs`, `WingCoeffs`, `Canopy`.
- Produces:
  - `pub struct Air { pub density_kg_m3: f64, pub speed_of_sound_m_s: f64, pub temperature_k: f64 }`
  - `pub struct PartFlow { pub velocity: V3, pub angular_velocity: V3, pub exhaust: f64, pub chute: f64, pub alone: bool }` — velocity of the part through the air at its origin and its angular velocity, part axes; `exhaust` the part's engine thrust fraction (AERO-6), `chute` the canopy's drag share (Decision 14), `alone` use `alone` coefficients (Decision 11).
  - `#[derive(Clone, Debug, Default, PartialEq)] pub struct WingState { pub stall: f64 }` (hysteresis, study §5.C.2).
  - `pub struct AppliedForce { pub point: V3, pub force: V3 }` (N, part axes).
  - `pub fn evaluate_part(part: &PartModel, air: &Air, flow: &PartFlow, reynolds_length_m: f64, wing_state: &mut WingState, steady: bool) -> Vec<AppliedForce>` — the velocity at each force point is `velocity + ω × point`; `q = ½ρ|v|²`, Mach `|v|/a`, Re `ρ|v|L/μ(T)`. Body (study §4.1 without its defects): with `c = v̂·axis`, `s = √(1−c²)`, lateral unit `n̂ = −(v̂ − c·axis)/s` (zero when s < 1e-9): axial `−q·P(M)·c²·sign(c)·axis` with P the forward or backward curve, plus base `−q·base(M)·(1 − exhaust)·c²·axis` when c > 0; skin `−q·Cf·skin_m2·FF(M)·v̂` with `FF(M) = form_factor` to Mach 1, linear to 1 at Mach 2; potential `q·A_pot·2s|c|·cos(acos|c|/2)·f_N·n̂` at its point; crossflow `q·crossflow_m2·s²·Cdc(M·s)·f_N·n̂` at its point, `Cdc` FAR's crossflow Mach curve (study §4.1 item 3, Mach curve only), `f_N = (1−k²)/F + k²F`, `k = n̂·flat_normal`. Wing: `α = asin(clamp(−v̂·normal))`, lift direction `unit(normal − (normal·v̂)v̂)`, `CL = CLα(M)·sinα·cosα·downwash·exposure·(1 − 0.769·stall)`, drag `(2.2·Cf(Re on mac_m, M) + wave_drag(M) + k_i(M)·CL²)·(1 + 3·stall)` floored by the flat-plate `Cd_max(M)·sin²α` (study §5.C.3, made continuous at Mach 1 by linear interpolation between 2.5 at 0.95 and its value at 1.05), at the AC blended by `smoothstep(0.8, 1.4, M)`; stall updates hysteresis (`steady`: the no-history rule of study §5.C.2). Canopy: `−q·Cd·area·chute·v̂` at its point. Zero force when `|v| < 0.1` or `ρ ≤ 0` (Decision 5).
  - `pub fn evaluate(model: &Model, air: &Air, velocity: V3, angular_velocity: V3, com: V3, exhaust: &BTreeMap<u32, f64>, chutes: &BTreeMap<u32, f64>, states: &mut BTreeMap<u32, WingState>, steady: bool) -> (V3, V3)` — rigid vessel in the vessel frame (root axes): each part's flow from the vessel's motion and its pose; returns total force and moment about `com`, in the vessel frame. Used by the editor, the scripted client and stability.
  - `PartModel::to_flat(&self) -> Vec<f64>` and `PartModel::from_flat(&[f64]) -> Option<PartModel>` — the order: id; for `body` then `alone`: axis(3), flat_normal(3), flatness, reference_length, skin, form_factor, axial_forward(25), axial_backward(25), base(25), axial_point(3), potential_forward, its point(3), potential_backward, its point(3), crossflow, its point(3); a flag 0/1 then the wing (normal 3, chord 3, span 3, area, mac, aspect_ratio, downwash, exposure, four curves of 25 (lift slope, stall angle, wave drag, induced factor), ac_subsonic 3, ac_supersonic 3); a flag then the canopy (area, cd, point 3); exposed_faces(6), wetted, shielded 0/1.
  - `cases::write() -> String` and the file format, one case per line: `case <name> <flat part…> | <ρ a T> | <v 3> <ω 3> <exhaust> <chute> <alone> <L> <stall_before> <steady> | <n> (<point 3> <force 3>)×n <stall_after>`, all numbers in Rust's shortest round-trip `{:?}` form. Cases: a cylinder, a cylinder with a base, a fin at α −10..100° in 10° steps, a stalled fin coming back, a canopy, still air, vacuum, at Mach 0.3, 0.95, 1.0, 1.05, 2, 8, 30; about 60 cases.
- Test file `tests/cases.rs`: `the_checked_in_cases_are_current` (fails, printing the command to regenerate, if `cases::write()` differs from the file; regenerate with `NOVA_AERO_WRITE_CASES=1 cargo test -p nova-aero --test cases`).

- [ ] **Step 1: Write the failing tests** (in `eval.rs`): `lift_is_proportional_to_dynamic_pressure` (AERO-9's example: a wing of 10 m² at 4°: lift at q 10 kPa is twice that at 5 kPa, same Mach and Re, to 1e-12). `still_air_and_vacuum_give_zero_force_and_no_nan` (Review Focus 2). `forces_are_continuous_through_alpha_0_90_180` (Review Focus 3: a cylinder and a fin, α stepped by 0.01° across 0°, 90°, 180°, and β ±90°: every component finite, no jump larger than 1 % of the force's magnitude at 1° away). `coefficients_are_continuous_across_mach_1` (step 0.001 across Mach 1: relative change < 1 %). `stall_is_continuous_on_entry_and_recovers_only_below_by_a_margin` (AERO-10: rising α: CL continuous across α_stall to 1e-3 of CL_max; falling α: still stalled at α_stall − 1°, recovered at α_stall − 2.4°). `a_symmetric_vessel_makes_no_side_force_or_roll_at_zero_sideslip` (cylinder with four fins, any α in 0..60°: side force and rolling moment < 1e-9 of |F|). `a_firing_engine_halves_nothing_but_lowers_base_drag` (AERO-6: drag with exhaust 1 < with exhaust 0; the difference equals the base term). `canopy_drag_is_q_times_area_times_cd_times_share` (AERO-15: exact). `a_part_flown_alone_uses_its_alone_coefficients`. `flat_round_trips` (`from_flat(to_flat(p)) == p` for every case's part).
- [ ] **Step 2: Run.** `cargo test -p nova-aero` → FAIL.
- [ ] **Step 3: Implement** `eval.rs` and `cases.rs`; generate `tests/cases.txt` with the env var.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS (including `the_checked_in_cases_are_current`).
- [ ] **Step 5: Commit.** `feat(aero): the evaluator, wing stall hysteresis, and the shared cases`.

### Task 7: Static stability analysis

**Files:**
- Create: `server/nova-aero/src/stability.rs`

**Interfaces:**
- Consumes: `Model`, `evaluate`, `Air`.
- Produces:
  - `pub struct Condition { pub mach: f64, pub alpha_deg: f64, pub air: Air, pub gravity_m_s2: f64 }`
  - `pub struct MassPoint { pub part: u32, pub mass_kg: f64, pub position: V3 }` (vessel frame)
  - `pub struct StageMasses { pub stage: u32, pub start: Vec<MassPoint>, pub end: Vec<MassPoint> }`
  - `pub struct Reference { pub area_m2: f64, pub chord_m: f64, pub span_m: f64 }` — Σ wing areas, their area-weighted MAC, twice the largest half-wing span; with no wings the largest section area, the length, the length.
  - `pub struct Derivatives` with one `pub f64` field each: `cl_alpha, cd_alpha, cm_alpha, cy_beta, croll_beta, cn_beta, cm_q, croll_p, cn_r` (per radian; rates non-dimensional `q̂ = qc/2V`, `p̂ = pb/2V`, `r̂ = rb/2V`; central differences of ±1° and ±0.01 rad in the non-dimensional rate).
  - `pub struct StageMargin { pub stage: u32, pub com_start_m: f64, pub com_end_m: f64, pub cop_m: f64, pub margin_start: f64, pub margin_end: f64 }` (distances from the nose along the axis; margin = (cop − com)/L, positive is stable, AERO-13).
  - `pub struct Mode { pub name: &'static str, pub real: f64, pub imag: f64 }`
  - `pub struct Analysis { pub lift_n: f64, pub drag_n: f64, pub lift_over_drag: f64, pub drag_area_vs_mach: Vec<(f64, f64)>, pub area: Vec<(f64, f64)>, pub stall_angle_deg: Option<f64>, pub margins: Vec<StageMargin>, pub derivatives: Derivatives, pub modes: Vec<Mode>, pub reference: Reference }`
  - `pub fn analyse(model: &Model, stages: &[StageMasses], condition: &Condition) -> Analysis` — lift and drag at the condition with the first stage's start masses' CoM, steady stall; drag area at α 0 for each `MACH_KNOTS` entry; CoP at the condition's Mach as `x_cop = −(dM/dα)/(dN/dα)` about the nose at α = 0 (±1°); stall angle: the α of greatest lift on a sweep 0..90° by 0.5° (None if lift still rises at 90°); modes from the linear longitudinal `[w, u, q, θ]` and lateral `[v, p, r, φ]` matrices built textbook-style from the derivatives, point-mass inertia from the first stage's start masses, `u0 = M·a`; eigenvalues per Decision 17; names "short period", "phugoid" (the two complex pairs of the longitudinal set, faster first), "dutch roll" (the lateral complex pair), "roll" and "spiral" (the lateral reals, larger magnitude first); otherwise "longitudinal"/"lateral".

- [ ] **Step 1: Write the failing tests.** `fins_at_the_tail_are_stable_and_at_the_nose_unstable` (AERO-13: a cylinder 6 m with four fins at its tail: every margin > 0 and `cm_alpha < 0`; the fins at its nose: margins < 0). `the_margin_moves_with_the_centre_of_mass` (AERO-13: a stage whose end CoM is further back than its start: `margin_end < margin_start`). `stall_angle_is_lower_for_a_higher_aspect_ratio_wing` (AERO-10 with AERO-18). `eigenvalues_of_known_matrices` (a diagonal 4×4 and a rotation-like block with ±2i: found to 1e-9). `a_stable_rocket_has_damped_modes` (the tail-finned cylinder: every mode's real part < 0). `analysis_is_deterministic`.
- [ ] **Step 2: Run.** `cargo test -p nova-aero stability` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS; `just test` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): static stability analysis: centre of pressure, margins, derivatives, modes`.

### Task 8: `[wing]`, `[parachute]` and `[aero]` in the definitions

**Files:**
- Modify: `server/nova-server/src/defs.rs` (the format's documentation at the top, the reader, `UNUSED_ATTRIBUTES`), `server/nova-server/src/catalog.rs` (`PartDef` fields, fixture file lists), `specs/part-data.md` (§9.1 gains the three tables; §9.2 loses them)
- Create: fixture parts `fixtureNoseCone`, `fixtureFin`, `fixtureChute`: PART configs `server/nova-server/fixtures/GameData/NovaFixture/Parts/<name>.cfg` (copy the shape of an existing fixture cfg) and definitions `server/nova-server/fixtures/GameData/Nova/Data/Parts/<name>.toml`
- Test: `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Produces (in `catalog.rs`):
  - `pub struct WingDef { pub span_m: f64, pub root_chord_m: f64, pub tip_chord_m: f64, pub sweep_deg: f64, pub incidence_deg: f64, pub thickness_ratio: f64, pub root_offset_m: [f64; 3] }`
  - `pub struct ParachuteDef { pub min_pressure_atm: f64, pub deploy_altitude_m: f64, pub canopy_area_m2: f64, pub drag_coefficient: f64, pub semi_deployed_fraction: f64, pub deploy_s: f64, pub max_deploy_q_pa: Option<f64>, pub semi_animation: String, pub full_animation: String, pub canopy_transform: String }`
  - `PartDef.wing: Option<WingDef>`, `PartDef.parachute: Option<ParachuteDef>`.
- The format (document in `defs.rs` exactly so):
  ```toml
  [wing]                      # a lifting panel (specs/design/aero.md AERO-9..11)
  span_m = 4                  # root to tip, along the part's -X
  root_chord_m = 2
  tip_chord_m = 1
  sweep_deg = 25              # of the quarter-chord line
  incidence_deg = 0           # optional
  thickness_ratio = 0.08
  root_offset_m = [0, 0, 0]   # optional: the root chord's middle, part axes
  max_load_pa = 20000         # unused: load per area it breaks at (AERO-16)
  [wing.control]              # unused: a control surface (AERO-12)
  chord_fraction = 0.3
  range_deg = 15
  flap_positions_deg = []
  spoiler = false

  [parachute]                 # AERO-15
  min_pressure_atm = 0.04
  deploy_altitude_m = 1000
  canopy_area_m2 = 50
  drag_coefficient = 0.8
  semi_deployed_fraction = 0.02
  deploy_s = 2                # semi to full
  max_deploy_q_pa = 5000      # unused until it tears (Task 15)
  semi_animation = "semiDeploySmall"     # optional, drawing only
  full_animation = "fullyDeploySmall"    # optional, drawing only
  canopy_transform = "canopy"            # optional, drawing only

  [aero]                      # unused: any part's strength (AERO-16)
  max_force_n = 200000
  ```
  Checks: every length, area and coefficient finite and > 0 (incidence and sweep may be 0 or negative; sweep in (−80, 80)); `thickness_ratio ≤ 0.5`; `semi_deployed_fraction` in (0, 1]; unknown keys refused with file, line and column like every other table. `UNUSED_ATTRIBUTES` gains `"wing.max_load_pa"`, `"wing.control"`, `"parachute.max_deploy_q_pa"`, `"aero.max_force_n"`.
- Fixture values (test data, not design): `fixtureNoseCone` (`dry_mass_kg = 50`), `fixtureFin` (`dry_mass_kg = 20`, `[wing] span_m = 1, root_chord_m = 1, tip_chord_m = 0.5, sweep_deg = 30, thickness_ratio = 0.06`), `fixtureChute` (`dry_mass_kg = 100`, the `[parachute]` above without the animations).

- [ ] **Step 1: Write the failing tests** in `tests/definitions.rs`: `wing_parachute_and_aero_tables_read_strictly` (the example above reads into the typed fields; each of: a negative `span_m`, `thickness_ratio = 0.6`, `semi_deployed_fraction = 0`, an unknown key `wingspan_m`, is refused naming file, line and column). `unused_aero_attributes_are_kept` (`max_load_pa`, `[wing.control]`, `max_deploy_q_pa`, `max_force_n` appear in `PartDef::unused` by path). `the_fixture_catalogue_has_the_aero_fixture_parts`.
- [ ] **Step 2: Run.** `cargo test -p nova-server --test definitions` → FAIL.
- [ ] **Step 3: Implement**, add the fixture parts to the lists in `catalog.rs`, update `specs/part-data.md` (move `[wing]`, `[parachute]`, `[aero]` into §9.1 as above; remove them from §9.2's proposal; §11 question 17 stays answered).
- [ ] **Step 4: Run.** `just server-test` → PASS. Fix tests that count fixture parts only where they hard-code a number (they should count dynamically since `db3eebc`).
- [ ] **Step 5: Commit.** `feat(defs): [wing], [parachute] and [aero] tables; aero fixture parts`.

### Task 9: Part shapes: protocol, definition files, catalogue

**Files:**
- Modify: `proto/nova_control.proto` (bump `PROTOCOL_VERSION_CURRENT` to 19), `server/nova-server/src/defs.rs` (`[[part_shape]]` file kind: reader and `write_part_shapes`), `server/nova-server/src/catalog.rs` (shapes per part), `server/nova-server/src/core.rs` (`op_report_install` asks for shapes; `op_report_part_geometry` takes them), `server/nova-server/src/shape.rs` (`aero_pieces` for procedural parts)
- Create: `server/nova-server/fixtures/GameData/Nova/Data/shapes.toml` (hand-written shapes of the fixture parts: boxes and frusta matching their attach nodes; header comment saying they are test data, not measured), `server/nova-server/Cargo.toml` gains `nova-aero = { path = "../nova-aero" }`
- Test: `server/nova-server/tests/definitions.rs`, `server/nova-server/tests/core.rs`

**Interfaces:**
- Proto (control channel):
  ```proto
  enum ShapeState { SHAPE_STATE_UNSPECIFIED = 0; SHAPE_STATE_FIXED = 1; SHAPE_STATE_FOLDED = 2; SHAPE_STATE_EXTENDED = 3; }
  message ShapeRequest {
    // Measure the part's shape (PartShape). If set, at both ends of this
    // animation (FOLDED at its start, EXTENDED at its end); else FIXED.
    string deploy_animation = 1;
  }
  // SimulatedPart gains:  ShapeRequest shape = 6;
  message ConvexPiece { repeated float points = 1; }  // x,y,z triples, part axes, metres
  message PartShape {
    string name = 1;      // AvailablePart.name
    string variant = 2;   // the base variant's name; empty for none
    ShapeState state = 3;
    repeated ConvexPiece pieces = 4;
  }
  // ReportPartGeometry gains: repeated PartShape shapes = 2;
  ```
  Document in the proto: shapes may come in several `ReportPartGeometry` messages (each replaces what was said before for the part and state it names); limits `MAX_PIECES`, `MAX_POINTS`, `MAX_COORD_M` from `nova_aero::geometry`.
- Definition file kind (document in `defs.rs`):
  ```toml
  [[part_shape]]
  part = "fuelTank"
  state = "fixed"          # fixed | folded | extended
  pieces = [
    [[0.0, 0.9, 0.625], ...],   # one list of points per convex piece, part axes, metres
  ]
  ```
  `pub fn write_part_shapes(header: &str, shapes: &BTreeMap<String, BTreeMap<ShapeKey, Vec<Vec<[f64; 3]>>>>) -> String` and `ReadDefinitions.part_shapes` of the same type, where `pub enum ShapeKey { Fixed, Folded, Extended }` (in `defs.rs`, `Ord`).
- Catalogue: `PartDef.shapes: BTreeMap<ShapeKey, Arc<nova_aero::PartShape>>`; precedence as attach nodes (reported > extracted/definition files); `pub fn set_part_shape(&mut self, name: &str, key: ShapeKey, shape: nova_aero::PartShape) -> bool` (as `set_solar_geometry`). The `ShapeRequest` sent for a part with `solar`, `antenna` or `radiator` deploy animation names that animation; every other simulated part gets an empty request.
- `shape::aero_pieces(...) -> Vec<Vec<[f64; 3]>>`, taking the shape definition and the part's configured dimensions as `shape::nodes` takes them — the payload's cylinder and tapers as frusta, the adapter's ring as a short cylinder.

- [ ] **Step 1: Write the failing tests.** In `tests/definitions.rs`: `part_shapes_read_and_write_back` (`read(write_part_shapes(x)) == x`). `a_shape_for_a_part_ksp_did_not_load_is_a_warning` (as attach nodes). In `tests/core.rs`: `install_check_asks_for_every_simulated_part_s_shape` (each `SimulatedPart` has `shape`; the solar fixture's names its deploy animation). `reported_shapes_replace_extracted_ones`. `report_part_geometry_refuses_bad_shapes` (Review Focus 4: NaN, a coordinate of 1e6, 600 points in a piece, 100 pieces: status `INVALID_ARGUMENT`, message naming the part's title; the catalogue unchanged; no panic).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.** `catalog.rs` lists `shapes.toml` among the compiled-in fixture files.
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS (the client ignores the new fields until Task 10).
- [ ] **Step 5: Commit.** `feat(protocol): part shapes reported by KSP, read from definition files, kept in the catalogue`.

### Task 10: KSP measures part shapes; extracted shapes for runs with no KSP

**Files:**
- Create: `plugins/Nova.Client/Aero/PartShapes.cs`
- Modify: `plugins/Nova.Client/Install.cs` (measure in `TakeOver`, before modules come off), `plugins/Nova.Client/NovaClient.cs` (send shapes in `ReportPartGeometry` chunks under 8 MiB each), `plugins/Nova.Client/TestHooks.cs` (op `part_shapes`: the shapes as reported, for the harness), `tools/ksp-harness/src/nova.rs` (scenario `nova-extract-shapes`; a staleness check in `nova-launch` beside the attach nodes'), `justfile` (recipe `extract-part-shapes`, as `extract-attach-nodes`)
- Create (generated): `server/nova-server/fixtures/extracted/part-shapes.toml`

**Interfaces:**
- Consumes: Task 9's proto and `defs::write_part_shapes`.
- `PartShapes.Measure(Part prefab, string deployAnimation) -> List<P.PartShape>` — per study §1.1.3: take the prefab's enabled, non-trigger colliders (Box: 8 corners; Sphere: the 162 support points of the sphere; Capsule: two spheres' support points; Mesh: the collider mesh's vertices), each into the part's axes (`prefab.transform.InverseTransformPoint` of the world position); if the colliders' combined bounds differ from the renderers' bounds by more than 10 % of the renderers' extent on any axis, use each active `MeshFilter`/`SkinnedMeshRenderer` mesh instead. Inactive objects and jettisoned shrouds (already deactivated by `TakeOver`) are left out. Each piece is reduced to its support points along the 162 icosphere directions (C# generates the same subdivision; the directions need not match the server's bit for bit, Decision 2), deduplicated. With `deployAnimation`: sample the clip at normalized time 0 (`FOLDED`) and 1 (`EXTENDED`), measure each, and restore time 0.
- `just extract-part-shapes parts="simulated" out=...` boots the harness clone and writes `server/nova-server/fixtures/extracted/part-shapes.toml` through `defs::write_part_shapes` with the header "GENERATED by `just extract-part-shapes`. Do not edit: run that again."; the file must read back equal (as the attach nodes' extraction checks).

- [ ] **Step 1: Write the failing check.** In `nova-launch` (tools/ksp-harness/src/nova.rs), beside "the attach nodes checked in … are the ones this KSP reported": `the part shapes checked in are the ones this KSP reported` (the hook's shapes equal the file's for every simulated part, points compared to 1e-5 m).
- [ ] **Step 2: Implement** `PartShapes.cs`, the install changes, the hook, the scenario and the recipe.
- [ ] **Step 3: Build and extract.** `just client-build` → PASS. `just extract-part-shapes` → writes the file (seven slice parts). Inspect it: each of the seven parts has at least one piece; `fuelTank`'s points span about ±0.625 m in x and z.
- [ ] **Step 4: Run.** `just harness-nova nova-launch` → PASS (the new check included). `just server-test` → PASS (`just server-dev-stock` reads the new file through `--definitions server/nova-server/fixtures/extracted`).
- [ ] **Step 5: Commit.** `feat(client): measure part shapes from colliders; extracted shapes for servers with no KSP` (include the generated file).

### Task 11: The atmosphere in the body table

**Files:**
- Modify: `proto/nova_control.proto` (`BodyDef`; bump to 20), `plugins/Nova.Client/Install.cs` (`Bodies`), `server/nova-sim/src/atmosphere.rs` (molar mass, adiabatic index, density and speed of sound), `server/nova-sim/src/fixtures.rs` (Kerbin's), `server/nova-server/src/catalog.rs` (`bodies_from_proto`)
- Test: `server/nova-sim/src/atmosphere.rs` unit tests, `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Proto: `BodyDef` gains `repeated CurveKey pressure_curve_atm = 13; repeated CurveKey temperature_curve_k = 14; double molar_mass_kg_mol = 15; double adiabatic_index = 16;` with `message CurveKey { double time = 1; double value = 2; double in_tangent = 3; double out_tangent = 4; }`. The client reports `body.atmospherePressureCurve` (KSP's curve is in kPa against altitude: convert values and tangents to atm by dividing by 101.325), `body.atmosphereTemperatureCurve`, `body.atmosphereMolarMass`, `body.atmosphereAdiabaticIndex`, for bodies with `atmosphere`.
- `nova_sim::Atmosphere` gains `pub molar_mass_kg_mol: f64, pub adiabatic_index: f64` and `pub fn density_kg_m3(&self, altitude_m: f64) -> f64` (`p·M/(R·T)`, R = 8.31446261815324), `pub fn speed_of_sound_m_s(&self, altitude_m: f64) -> f64` (`√(γRT/M)`); Kerbin's fixture: 0.0289644 kg/mol, 1.4.
- `bodies_from_proto` refuses curves that are not finite or not in increasing time, and a molar mass or index ≤ 0 where there is an atmosphere.

- [ ] **Step 1: Write the failing tests.** `density_at_sea_level_follows_the_gas_law` (Kerbin fixture: ρ(0) = 101325·0.0289644/(8.31446…·288) to 1e-12; a(0) = √(1.4·8.31446…·288/0.0289644)). `bodies_from_proto_reads_the_atmosphere` and `…_refuses_a_curve_out_of_order`.
- [ ] **Step 2: Run.** `just server-test` and `cargo test -p nova-sim` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just test` → PASS; `just client-build` → PASS; `just harness-nova nova-connect` → PASS.
- [ ] **Step 5: Commit.** `feat(protocol): bodies carry their atmosphere's curves, molar mass and adiabatic index`.

### Task 12: Building models on the server

**Files:**
- Create: `server/nova-server/src/aero.rs`
- Modify: `server/nova-server/src/lib.rs`, `server/nova-server/src/core.rs` (holds `AeroModels`; marks and builds in the frame step)
- Test: `server/nova-server/tests/aero.rs`, `server/nova-server/tests/threads.rs`

**Interfaces:**
- Consumes: `nova_aero::{VesselShape, AeroPart, WingPlanform, Canopy, build, Model}`; `PartDef.shapes`, `.wing`, `.parachute`, `.surface_node`.
- Produces:
  - `pub fn vessel_shape(vessel: &world::Vessel) -> nova_aero::VesselShape` — poses from each part's `placement` (`org_pos`, `org_rot`) taken relative to the first part (as `PartStructure` says); each part's shape by `ShapeKey`: `Fixed`, or for a part with `deploy`, `Extended` if it last settled extended else `Folded` (Decision 12); `WingPlanform` from `WingDef` with `mirrored` from `surface_node.orientation[0] < 0`; `Canopy` from `ParachuteDef` at the part's origin; `controlled = vessel.controllable()`.
  - `pub fn doc_shape(doc: &craft::CraftDoc) -> nova_aero::VesselShape` — the same from the document's craft parts (loose parts left out); a procedural part's shape from `shape::aero_pieces`. **AERO-14: `vessel_shape` of a vessel launched from a document and `doc_shape` of that document give `build` results that are equal.**
  - `#[derive(Clone, Debug, PartialEq, Eq, Hash)] pub struct AeroKey { pub revision: u64, pub states: Vec<(PartId, ShapeKey)> }`; `pub fn aero_key(v: &Vessel) -> AeroKey`.
  - `pub struct AeroModels { built: BTreeMap<VesselId, Built> }` with `struct Built { key: AeroKey, ut: f64, serial: u64, model: Arc<nova_aero::Model> }`; `pub const REBUILD_INTERVAL_S: f64 = 1.6;` `pub fn due(&self, world: &World, materialised: &BTreeSet<VesselId>, ut: f64) -> Vec<VesselId>` (materialised vessels whose key differs and whose last build is ≥ the interval ago, or never built; ascending id); `pub fn build_now(&mut self, pool: &Pool, world: &World, vessels: &[VesselId], ut: f64) -> Vec<VesselId>` (builds on the pool with `Pool::map` over the shapes, merges in id order, returns those built); `pub fn get(&self, v: VesselId) -> Option<(&Arc<Model>, u64)>` (the model and its serial, a counter increasing with every build in this server process); `pub fn forget(&mut self, gone: impl Iterator<Item = VesselId>)`.
  - `pub fn model_to_proto(v: VesselId, serial: u64, model: &nova_aero::Model) -> cp::AeroModel` and `pub fn model_from_proto(p: &cp::AeroModel) -> Option<nova_aero::Model>` are added in Task 14 (the proto messages do not exist yet).
- In `core.rs`: after a frame's events are applied, `due` then `build_now`; the newly built set is kept in `pending` for Task 14 to send. Not saved: models are derived.

- [ ] **Step 1: Write the failing tests** in `tests/aero.rs` (the core in-process with the stock-shaped slice definitions and the extracted shapes, as `tests/common::slice_definitions`): `a_launched_vessel_gets_a_model_and_the_editor_the_same_one` (AERO-14: `build(doc_shape)` == `build(vessel_shape)` for the slice). `staging_rebuilds_both_vessels` (AERO-3). `a_panel_that_ends_unfolding_is_rebuilt_once_the_interval_has_passed` (AERO-3, Decision 11: no rebuild inside 1.6 s of UT, one after). `nothing_is_built_for_ghosts`. In `tests/threads.rs`: `aero_models_are_the_same_bytes_on_any_number_of_workers` (eight vessels placed with `DevPlace`, built on `Pool::new(1)` and `Pool::new(4)`: `format!("{:?}")` of every model equal).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS.
- [ ] **Step 5: Commit.** `feat(server): build each materialised vessel's aerodynamic model on the worker pool`.

### Task 13: The editor's analysis on `EDITOR_AERO`

**Files:**
- Modify: `proto/nova_topics.proto` (bump to 27), `server/nova-server/src/preview.rs` (`stage_masses`), `server/nova-server/src/aero.rs` (`editor_analysis`), `server/nova-server/src/core.rs` (the topic, the command, recompute on revision or condition), `server/nova-server/src/topics.rs`, `specs/topic-protocol.md` (new §5.13), `ui/packages/topic-client` mock only if its tests enumerate topic kinds
- Test: `server/nova-server/tests/editor.rs`

**Interfaces:**
- Proto (topics):
  ```proto
  TOPIC_KIND_EDITOR_AERO = 9;  // payload: EditorAero
  message AeroCondition { double mach = 1; double altitude_m = 2; double alpha_deg = 3; }
  message EditorAero {
    uint64 revision = 1;              // the document revision it is of
    AeroCondition condition = 2;
    double lift_n = 3; double drag_n = 4; double lift_over_drag = 5;
    repeated MachPoint drag_area = 6; // CdA against Mach, α 0
    repeated AreaPoint area = 7;      // the area distribution, nose first
    double stall_angle_deg = 8; bool stalls = 9;
    repeated StageMargin margins = 10;
    AeroDerivatives derivatives = 11;
    repeated AeroMode modes = 12;
    AeroReference reference = 13;
    string problem = 14;              // why there are no figures (no parts with a shape)
    repeated uint32 unshaped_parts = 15;
  }
  message MachPoint { double mach = 1; double drag_area_m2 = 2; }
  message AreaPoint { double x_m = 1; double area_m2 = 2; }
  message StageMargin { uint32 stage = 1; double com_start_m = 2; double com_end_m = 3; double cop_m = 4; double margin_start = 5; double margin_end = 6; }
  message AeroDerivatives { double cl_alpha = 1; double cd_alpha = 2; double cm_alpha = 3; double cy_beta = 4; double croll_beta = 5; double cn_beta = 6; double cm_q = 7; double croll_p = 8; double cn_r = 9; }
  message AeroMode { string name = 1; double real = 2; double imag = 3; }
  message AeroReference { double area_m2 = 1; double chord_m = 2; double span_m = 3; }
  // Op oneof gains: SetAeroCondition set_aero_condition = <next free>;
  message SetAeroCondition { AeroCondition condition = 1; }
  ```
- `preview::stage_masses(doc: &CraftDoc, catalog: &Catalog) -> Result<Vec<nova_aero::stability::StageMasses>, String>` — the same scratch launch and stage loop as `Preview::of`'s burn (`fire_and_burn`), recording each remaining part's mass and rest position at each stage's start and end (one rule for burning; do not write a second).
- `aero::editor_analysis(doc, catalog, bodies, site_body, condition) -> tp::EditorAero` — air from the launch site's body's atmosphere at `altitude_m`; gravity there; `stability::analyse`.
- The condition is the core's, per session (not saved), default Mach 0.5, 1,000 m, 5° (Decision 13); `SetAeroCondition` refuses (`INVALID_ARGUMENT`, a message a player can read) a Mach outside [0, 25], an altitude outside [0, the atmosphere's depth], an α outside [−90, 90].

- [ ] **Step 1: Write the failing tests** in `tests/editor.rs`: `editor_aero_follows_the_document_revision` (subscribe; a structure change gives a new frame with the new revision; a frame is never sent for the same revision and condition twice). `set_aero_condition_recomputes_and_refuses_nonsense` (Mach 30 refused; Mach 0.9 accepted, `condition.mach == 0.9`). `editor_aero_names_parts_without_a_shape` (Review Focus 1: a document with a fixture part whose shape is removed from the catalogue: its id in `unshaped_parts`, figures for the rest). `a_finned_rocket_is_stable_in_the_editor` (AERO-13, AERO-18: fixture nose cone, tank, fins at the tail: every `margin_start > 0`). `the_editor_and_flight_see_the_same_aerodynamics` (AERO-14: `lift_n`/`drag_n` from the analysis equal `nova_aero::evaluate` of the launched vessel's model at the same condition and CoM, to 1e-9 relative).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement**; write `specs/topic-protocol.md` §5.13 "The editor's aerodynamics: `EDITOR_AERO`" in the style of §5.4 (what each field is; the command; when it is recomputed; the default condition).
- [ ] **Step 4: Run.** `just server-test` → PASS; `just ui-proto && just ui-typecheck && just ui-test` → PASS.
- [ ] **Step 5: Commit.** `feat(editor): the craft's aerodynamic analysis on EDITOR_AERO (AERO-18)`.

Phase 1 ends here: models are built and the editor's analysis is served; KSP still flies on stock's aerodynamics.

---

## Phase 2: wings and parachutes in flight, stock's aerodynamics off

### Task 14: Models on the control channel

**Files:**
- Modify: `proto/nova_control.proto` (bump to 21), `server/nova-server/src/aero.rs` (`model_to_proto`, `model_from_proto`), `server/nova-server/src/core.rs` (attach to `Reconcile` and `Separate`; `SetAeroModel` for other rebuilds)
- Test: `server/nova-server/tests/structure.rs`, `server/nova-server/tests/aero.rs`

**Interfaces:**
- Proto:
  ```proto
  message AeroModel {
    uint32 vessel = 1;
    uint64 serial = 2;               // increases with every model this server builds
    double reference_length_m = 3;
    repeated PartAero parts = 4;
  }
  message PartAero {
    uint32 part = 1;
    BodyAero body = 2;               // in this vessel
    BodyAero alone = 3;              // alone in the airflow
    WingAero wing = 4;               // unset: not a wing
    Canopy canopy = 5;               // unset: no parachute
    repeated double exposed_faces_m2 = 6;  // +x,-x,+y,-y,+z,-z, part axes
    double wetted_m2 = 7;
    bool shielded = 8;
  }
  message BodyAero {
    Vec3d axis = 1; Vec3d flat_normal = 2; double flatness = 3; double reference_length_m = 4;
    double skin_m2 = 5; double form_factor = 6;
    repeated double axial_forward_m2 = 7;   // at the 25 Mach knots (nova_aero::curve::MACH_KNOTS, listed here)
    repeated double axial_backward_m2 = 8;
    repeated double base_m2 = 9;
    Vec3d axial_point = 10;
    double potential_forward_m2 = 11; Vec3d potential_forward_point = 12;
    double potential_backward_m2 = 13; Vec3d potential_backward_point = 14;
    double crossflow_m2 = 15; Vec3d crossflow_point = 16;
  }
  message WingAero {
    Vec3d normal = 1; Vec3d chord = 2; Vec3d span = 3;
    double area_m2 = 4; double mac_m = 5; double aspect_ratio = 6; double downwash_factor = 7; double exposure = 8;
    repeated double lift_slope_per_rad = 9; repeated double stall_angle_rad = 10;
    repeated double wave_drag = 11; repeated double induced_factor = 12;
    Vec3d ac_subsonic = 13; Vec3d ac_supersonic = 14;
  }
  message Canopy { double area_m2 = 1; double drag_coefficient = 2; Vec3d point = 3; }
  // DesiredVessel gains: AeroModel aero = 9;
  // Separate gains:      repeated AeroModel aero = 6;   // `vessel`'s, then the new one's
  message SetAeroModel { AeroModel model = 1; }  // ServerToClient: set_aero_model = 24
  ```
  Document the evaluation (a pointer to `server/nova-aero/src/eval.rs` as the normative definition) and the rule of Decision 11 in the proto comments.
- `model_from_proto(model_to_proto(m)) == m` for every model (curves of the wrong length or non-finite numbers give `None`).

- [ ] **Step 1: Write the failing tests.** `tests/aero.rs`: `models_round_trip_through_the_protocol`. `reconcile_carries_a_model_for_every_materialised_vessel`. `a_rebuild_is_sent_as_set_aero_model_with_a_higher_serial`. `tests/structure.rs`: `separate_carries_both_models_inside_the_rebuild_window` (Review Focus 5: stage the slice 0.1 s of UT after a rebuild: the `Separate` has two models, for `vessel` and the new one, both built for the separated structures).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS (models received and not yet used).
- [ ] **Step 5: Commit.** `feat(protocol): aerodynamic models in Reconcile, Separate and SetAeroModel`.

### Task 15: Parachutes on the server

**Files:**
- Modify: `server/nova-server/src/world.rs` (`Part.chute`), `server/nova-server/src/core.rs` (state per frame), `server/nova-server/src/craft.rs` (`stageable` includes a parachute), `server/nova-server/src/save.rs` and `proto/nova.proto` (the state is saved), `proto/nova_control.proto` (`PartOutput.chute`, `chute_state`; `SimulatedPart.parachute`; bump to 22), `server/nova-server/src/defs.rs` (`parachute.max_deploy_q_pa` off `UNUSED_ATTRIBUTES`), `specs/design/aero.md` only if AERO-15 needs a word on arming by staging (state it as intent: "armed when its stage fires")
- Test: `server/nova-server/tests/aero.rs`

**Interfaces:**
- `pub enum ChuteState { Stowed, Armed, Semi { since: f64 }, Full { since: f64 }, Cut }` and `Part.chute: Option<ChuteState>` (`Some(Stowed)` for a part with a `[parachute]`).
- Transitions, evaluated by the core each frame for each materialised vessel, from its `VesselInput` (`static_pressure_kpa`, kinematics): firing its stage → `Armed`; `Armed` and pressure ≥ `min_pressure_atm` → `Semi`; `Semi` and altitude above the body's radius ≤ `deploy_altitude_m` → `Full`; `Semi` or `Full` and q > `max_deploy_q_pa` → `Cut` (q = ½ρ|v_air|², ρ from the body's atmosphere at the vessel's altitude, v_air the velocity relative to the turning surface).
- `PartOutput`: `Ramp chute = 9;` (drag share: 0 stowed/armed/cut, `semi_deployed_fraction` semi, rising linearly to 1 over `deploy_s` from `Full.since`) and `ChuteState chute_state = 10;` (`enum ChuteState { CHUTE_STATE_UNSPECIFIED = 0; CHUTE_STATE_STOWED = 1; CHUTE_STATE_ARMED = 2; CHUTE_STATE_SEMI = 3; CHUTE_STATE_FULL = 4; CHUTE_STATE_CUT = 5; }`). `SimulatedPart.parachute = 7;` a `ParachuteDrawing { string semi_animation = 1; string full_animation = 2; string canopy_transform = 3; }`.

- [ ] **Step 1: Write the failing tests** (core in-process, a fixture craft of a probe core and `fixtureChute`, frames fed by hand): `a_staged_chute_semi_deploys_in_dense_air_and_opens_fully_below_its_altitude` (AERO-15). `an_unstaged_chute_never_opens`. `a_chute_opened_too_fast_is_cut` (AERO-16's parachute clause). `the_chute_state_survives_a_save_and_load`. `chute_drag_share_ramps_from_semi_to_full_over_deploy_s` (AERO-15: `semi_deployed_fraction` at `Full.since`, 1 at `since + deploy_s`).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS.
- [ ] **Step 5: Commit.** `feat(server): parachutes armed by staging, deployed by the air, torn by dynamic pressure (AERO-15)`.

### Task 16: The C# evaluator, checked against the shared cases

**Files:**
- Create: `plugins/Nova.Client/Aero/AeroEval.cs` (namespace `Nova.Client.Aero`; no `UnityEngine`, no protobuf), `plugins/Nova.Client/Aero/AeroProto.cs` (from `P.AeroModel` to `AeroEval`'s types), `plugins/Nova.AeroCases/Nova.AeroCases.csproj` (net8.0 console; `<Compile Include="../Nova.Client/Aero/AeroEval.cs" />`), `plugins/Nova.AeroCases/Program.cs`
- Modify: `plugins/Nova.Client/Nova.Client.csproj` (include `Aero/*.cs`), `justfile` (`aero-cases: dotnet run --project plugins/Nova.AeroCases -- server/nova-aero/tests/cases.txt`), `.github/workflows/ci.yml` (run `just aero-cases` in the job that builds the plugins)

**Interfaces:**
- Consumes: Task 6's `cases.txt` format and `to_flat` order; Task 14's proto.
- `AeroEval`: `class Vec3d { double X, Y, Z }` (or a struct), `class MachCurve`, `class BodyCoeffs`, `class WingCoeffs`, `class Canopy`, `class PartModel { static PartModel FromFlat(double[]) }`, `struct Air`, `struct PartFlow`, `class WingState { double Stall; }`, `struct AppliedForce { Vec3d Point, Force; }`, `static List<AppliedForce> EvaluatePart(PartModel part, Air air, PartFlow flow, double reynoldsLengthM, WingState state, bool steady)` — a line-by-line port of `eval::evaluate_part` and the `flow` laws, same operation order (so results agree to 1e-9).
- `Program.cs`: reads every case, evaluates, prints `ok N cases` or the first disagreement (case name, expected, got) and exits 1.

- [ ] **Step 1: Write the check** (`Program.cs`) and run `just aero-cases` → FAIL (`AeroEval.cs` missing).
- [ ] **Step 2: Implement** `AeroEval.cs` and `AeroProto.cs`.
- [ ] **Step 3: Run.** `just aero-cases` → `ok` and exit 0; `just client-build` → PASS.
- [ ] **Step 4: Commit.** `feat(client): C# port of the aerodynamic evaluator, checked against the Rust cases`.

### Task 17: KSP flies on the model

**Files:**
- Create: `plugins/Nova.Client/Aero/AeroForces.cs`
- Modify: `plugins/Nova.Client/NovaPartModule.cs` (holds its part's `PartModel`, wing state; applies forces in `FixedUpdate`; poses the canopy), `plugins/Nova.Client/Reconciler.cs` and `FrameExchange.cs` (take models from `Reconcile`, `Separate`, `SetAeroModel`; keep them by vessel; drop on teardown), `plugins/Nova.Client/Patches.cs` (Decision 6), `plugins/Nova.Client/Install.cs` (`SimulatedPart.parachute` into the module's fields), `plugins/Nova.Client/TestHooks.cs` (op `aero`: per simulated part of the active vessel, the last frame's applied force and point, world frame, and the flow it used), `tools/ksp-harness/src/nova_editor.rs` (`nova-editor-preview`'s delta-v check, if its flight measurement includes drag: measure delta-v from the mass ratio and the reported Isp, or subtract the integrated aero impulse from the `aero` hook; keep its 1 % tolerance)

**Interfaces:**
- Consumes: Task 16's `AeroEval`, Task 14's proto, Task 15's `PartOutput.chute`.
- Per physics frame, for each loaded, unpacked part with a model (skip packed vessels: AERO-4): flow = `(part.rb.velocity + Krakensbane.GetFrameVelocity())` at the part origin in part axes (`part.transform.InverseTransformDirection`), ω = `part.rb.angularVelocity` in part axes; air: `part.atmDensity`, `part.vessel.speedOfSound`, `part.vessel.atmosphericTemperature`; `exhaust` from the part's `PartOutput.thrust_fraction`, `chute` from `PartOutput.chute` evaluated at the current UT; `alone` when the part's current server vessel differs from the model's vessel (Decision 11); `reynoldsLengthM` = the model's `reference_length_m` (or the alone coefficients' own); apply each force with `part.AddForceAtPosition(world force / 1000, world point)`.
- Patches (Decision 6), each with its reason in a comment as `Patches.cs` does for every patch. The parts' `ModuleLiftingSurface`, `ModuleControlSurface`, `ModuleDragModifier` are already stripped with every other module by `Install.TakeOver`.
- Canopy drawing: `NovaPartModule` samples `semi_animation` at its end while `SEMI`, `full_animation` at the chute ramp's fraction while `FULL`, shows `canopy_transform` only in `SEMI` and `FULL`.

- [ ] **Step 1: Build.** `just client-build` → PASS.
- [ ] **Step 2: Run the existing scenarios** for regressions: `just harness-nova` and `just harness-nova-editor nova-editor-preview nova-editor-loadout` → PASS (adapt only what drag legitimately changes, as above, and say why in the scenario's comment).
- [ ] **Step 3: Commit.** `feat(client): fly on the server's aerodynamic model; stock's drag and lift off for simulated parts`.

### Task 18: The scripted client flies on the model

**Files:**
- Modify: `tools/scripted-client/src/physics.rs` (an aerodynamic acceleration term), `tools/scripted-client/src/client.rs` (keep models from `Reconcile`/`Separate`/`SetAeroModel`; air from the body's `nova_sim::Atmosphere`; `PartOutput.chute` and `thrust_fraction`), `tools/scripted-client/src/main.rs` (`--no-aero`)
- Test: `server/nova-server/tests/flight.rs`

**Interfaces:**
- Consumes: `aero::model_from_proto`, `nova_aero::evaluate` (rigid vessel, steady stall off: keep `WingState`s across steps), `Atmosphere::{density_kg_m3, speed_of_sound_m_s, temperature_k}`.
- `ScriptedClient` option `aero: bool` (default true). The point mass's attitude is its current rotation; air velocity is the velocity relative to the turning surface (`Body::surface_velocity`); only the force is used (no rotation dynamics); no aerodynamics while on rails (AERO-4).
- Flight tests that assert vacuum figures (ideal delta-v and the like) set `aero: false` with a comment naming why; no expected number is changed to make a test pass.

- [ ] **Step 1: Write the failing tests** in `tests/flight.rs`: `a_coasting_vessel_decelerates_by_its_model` (AERO-1: during a coast below 30 km, acceleration − gravity equals the model's force / mass, evaluated independently in the test from the received model, to 1e-6 relative). `drag_lowers_the_apoapsis` (the slice with `aero: true` reaches a lower apoapsis than with `aero: false`). `a_chute_brings_a_falling_probe_to_its_terminal_speed` (AERO-15: the fixture chute craft dropped from 10 km: below 500 m its speed is within 2 % of `√(2mg/(ρ·Cd·A))` with ρ at its altitude, plus the body's drag; compute the expectation from the model, not a constant). `no_drag_on_rails` (AERO-4).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `just ui-test-server` → PASS.
- [ ] **Step 5: Commit.** `feat(scripted-client): aerodynamics from the server's model`.

### Task 19: KSP-in-the-loop: `nova-aero`

**Files:**
- Create: `tools/ksp-harness/src/nova_aero.rs` (scenarios `nova-aero-drag`, `nova-aero-chute`), `tools/ksp-harness/fixtures/aero/parachuteSingle.toml` (stand-in definition, Decision 16: `stand_in = true`, `dry_mass_kg = 100`, the `[parachute]` of Task 8's example with stock's animation names `semiDeploySmall`, `fullyDeploySmall`, `canopy`)
- Modify: `tools/ksp-harness/src/main.rs` or scenario registry, `server/nova-server/src/crafts.rs` (fixture craft `drop`: `probeCoreOcto.v2` with `parachuteSingle` on top, stacked from attach nodes), `justfile` (`harness-nova-aero`: a clone with `nova_parts` plus `parachuteSingle`, the seven definitions plus the stand-in, run both scenarios). Do not add `parachuteSingle` to the extracted files: `nova-launch` requires them to hold exactly the slice's parts, and `drop` is only flown where KSP reports its nodes (`crafts::stack` gives `None`, and the craft is left out, where it cannot be stacked)

**Interfaces:**
- Consumes: the `aero` and `vessels` test hooks, `nova_aero::evaluate_part`, `aero::model_from_proto` (the harness links `nova-server`; fetch the model through `nova op=aero` returning it as base64 protobuf, or through the debug channel's `inspect vessel`).

- [ ] **Step 1: Write the scenarios.** `nova-aero-drag`: the slice launched, burnt to 250 m/s, throttle cut; over the next 5 s at 5 frames: (a) for every part, the force the client applied equals the Rust evaluator on the flow the client reports, to 1e-6 relative (the C# port in situ); (b) the vessel's measured acceleration minus gravity equals Σ applied aero force / mass within 5 % (stock's drag is off: with it on the deceleration would be about twice the model's); (c) no warning or error in the server's log. `nova-aero-chute`: `drop` placed with `DevPlace` on a suborbital trajectory descending through 8 km at 200 m/s, made active; stage it; checks: `chute_state` `SEMI` above 1,000 m, `FULL` below; the descent speed at 300 m within 5 % of the model's terminal speed at that altitude; the canopy transform active.
- [ ] **Step 2: Run.** `just harness-nova-aero` → PASS (both).
- [ ] **Step 3: Run the rest once.** `just harness-nova` → PASS.
- [ ] **Step 4: Commit.** `test(harness): KSP flies on the server's aerodynamics; a parachute brings a probe down`.

### Task 20: Documentation and porting issues

**Files:**
- Modify: `CLAUDE.md` (a working rule "Aerodynamics is the server's" in the style of the others: the crate, the adapter, Decisions 2, 4, 6, 11, 14 in a sentence each; the fixtures count (seventeen parts); the new recipes `aero-cases`, `extract-part-shapes`, `harness-nova-aero`; layout lines for `server/nova-aero`, `plugins/Nova.Client/Aero`, `plugins/Nova.AeroCases`), `specs/architecture.md` §5.8 only where it now says something the code does differently (state intent; do not record status)

- [ ] **Step 1: Update `CLAUDE.md`.**
- [ ] **Step 2: File the porting issues** with `gh issue create --label porting --title "<RULE>: <gap>" --body-file <file>`, each body in the form:
  ```
  Rule **AERO-n** in [specs/design/aero.md](../blob/main/specs/design/aero.md).

  ### Where the code stands
  <one paragraph: what exists on branch `aero` (not yet merged), with file paths>

  ### To close
  <what would close it>
  ```
  (for architecture items, link `specs/architecture.md` and name the section). One issue each for:
  - **AERO-12** control surfaces, flaps and spoilers (`[wing.control]` is read and unused; no deflection in `PartOutput`; attitude allocation absent).
  - **AERO-16** aerodynamic loads breaking parts (`[aero] max_force_n`, `[wing] max_load_pa` unused; the client does not compare loads).
  - **AERO-19** flight figures (no vessel topic serves q, Mach, α, β, L/D, margin, loads).
  - **AERO-17** heating from the server's flow (stock's thermal model is fed the model's areas only).
  - **AERO-3** a part between two shapes flies on its folded or extended model, not interpolated (architecture §5.8 "Until a new model arrives"); shapes for cargo bays and fairings (no such part has a definition).
  - **AERO-3** shapes are measured for the base variant only (architecture §5.8 "under each variant").
  - **AERO-18** presentation: `EDITOR_AERO` has no view in the UI (`specs/ui-design.md` has none; design open question 5).
  - **AERO-9** and **AERO-15**: no part in `data/` has a `[wing]` or `[parachute]` definition (the stock wings, fins, nose cones and parachutes of `tools/stock-census/README.md`'s Aero and Utility rows are the owner's to design).
  - The design's FAR oracle comparison (CdA against Mach, CLα, margin, area distribution on a harness install with FAR), titled "AERO-7: no comparison against FAR".
  Before filing, `gh issue list --label porting --search AERO` and update an existing issue instead of duplicating.
- [ ] **Step 3: Verify.** `just test` → PASS; `just server-test` → PASS; `just aero-cases` → ok; `just client-build` → PASS; `python3 tools/check-specs.py` if it checks spec links → PASS.
- [ ] **Step 4: Commit.** `docs(aero): CLAUDE.md for the server's aerodynamics` (the issues are on GitHub, not in the commit).

---

## Phase 3 follow-ups (not in this plan; each a plan of its own)

- **Control surfaces (AERO-12):** `[wing.control]` taught; deflections from the server's attitude allocation in `PartOutput`; the model carries deflection derivatives per surface; the client rotates the surface's transform for the picture only; flaps and spoilers as topic commands; `Derivatives` gains control derivatives and the editor's analysis shows control authority.
- **Loads (AERO-16):** each part's load from the evaluated forces against `[aero] max_force_n` or `[wing] max_load_pa`, compared by the client, a break-up reported as any other.
- **Flight figures (AERO-19):** a `VESSEL_AERO` topic from the frame's kinematics and the model.
- **Heating (AERO-17)**, once decided.
- **Interpolation between shape states** and per-variant shapes (Task 20's issues).
