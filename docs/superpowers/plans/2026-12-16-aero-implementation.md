# Server-side Aerodynamics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The server builds each vessel's aerodynamic model from its parts' meshes (KSP's own `.mu` model files, assembled as KSP reports) and Nova's definitions, serves the editor's analysis from it, and KSP flies on it with stock's drag and lift off (the design's Phases 1 and 2).

**Architecture:** A crate `server/ksp-mu` reads KSP's `.mu` model files (std only). A pure, deterministic crate `server/nova-aero` voxelises a vessel from its parts' triangle meshes (a conservative surface shell and a flood of the outside air, as FAR does), takes the area distribution, and builds per-part coefficients (Mach curves combined with closed-form angle laws), wings from `[wing]`, parachutes from `[parachute]`; it also holds the evaluator and the static stability analysis. `nova-server` assembles each part's mesh from what KSP reports (which meshes, from which files, where in the part; with no KSP, from the `PART` config's `MODEL` nodes), adapts its world and craft document to the crate, builds models on the worker pool when a vessel's shape changes, serves the editor's analysis on a topic of its own, and sends models to KSP in `Reconcile`, `Separate` and `SetAeroModel`. KSP reports each simulated part's mesh assembly once per install, and each physics frame evaluates the model with a C# port of the evaluator and applies the forces, with stock's aerodynamic forces patched off for simulated parts. The air is the server's: each body's atmosphere is in Nova's data (`data/Bodies`), sent to the clients once (`SetAtmospheres`) and evaluated at each part's altitude by KSP and the scripted client alike. The scripted client flies on the Rust evaluator.

**Tech Stack:** Rust 2021 (workspace crates, prost; `nalgebra` 0.35 for the stability analysis's eigenvalues; `parry3d-f64` 0.31 as a test oracle only), C# .NET Framework 4.8 (Harmony, protobuf-net) for the client, Python (`parts/nova_parts/mu.py`, through `uv`) to write the test fixtures' `.mu` files, a net8.0 console for checking the C# evaluator, the KSP harness (Rust) for KSP-in-the-loop.

**Amended 2026-12-16** (owner's decision, after Tasks 1–2 were built): the server reads KSP's `.mu` meshes itself instead of KSP sending convex pieces. Decisions 1, 2, 3, 12, 16, 17 and 18–20 below state the new approach; Tasks 3a and 3b are new, Tasks 9, 10 and 10a replace the old 9 and 10; Tasks 12, 13, 19 and 20 are adjusted. Tasks 1 and 2 as written above describe what was built first; Task 3b rewrites part of it.

**Amended again 2026-12-16** (owner's decision, after Task 10a was built): the server is the authority on each body's atmosphere (Decision 21). Task 11 is rewritten (atmospheres in Nova's data, KSP reports no air), Task 11a is new (the air sent to the clients and evaluated in C#), and Tasks 12, 13, 13a, 14, 15, 16, 17, 18, 19 and 20 are adjusted where they name the air's source or a protocol version.

**Spec:** `docs/superpowers/specs/2026-12-16-aero-design.md` (the design; its Phases table is the scope), with `specs/design/aero.md` (rules AERO-1..20), `specs/architecture.md` D28, D29 and §5.8, `specs/part-data.md` §9.2, and the physics reference `docs/superpowers/specs/2026-12-16-aero-far-study.md` (cited below as "study §n"). FAR's tuning is the gameplay reference (Decision 0): where FAR's arithmetic shapes what a player feels, implement FAR's, as the study states it; depart only for clear bugs with no gameplay purpose (the audit after the Decisions lists every departure and its verdict).

Run every command from `/home/alx/dev/nova/.worktrees/aero` (branch `aero`).

## Decisions

Each is binding on every task. One line of reason each.

0. **FAR's tuning is the gameplay reference (owner, 2026-12-16).** KSP's parts are made to look good, not to satisfy the area rule, and the editor has no way to smooth a joint: craft are built like LEGO. The air treats a craft as if it were well faired (AERO-1): joints, steps between parts of similar size, wing roots and small protrusions cost little; what the player can fix with the game's tools (a blunt nose, a payload wider than its stack with no fairing, a bare base) costs much. FAR's magnitudes are tuned for that feel, so wherever FAR's arithmetic shapes what a player feels, Nova keeps it, even where a textbook would differ. Nova departs from FAR only for clear bugs with no gameplay purpose: a discontinuity, a jump, a NaN, a sign that makes physics push the wrong way, a result that depends on evaluation order or voxel axis. The audit below records each departure and its verdict; "open" items are settled by the FAR comparison (Task 13a), by the owner, never by tuning a number to match. **The goal is realistic-feeling aerodynamics, not FAR's tune copied exactly (owner, 2026-12-16):** where a better or cheaper method gives the same feel and stays true to AERO-1, Nova may use it; FAR's magnitudes on stock craft (Task 13a) are the check. Anything that makes a result depend on the voxel resolution is a fix, not tuning.
1. **Crate layout and dependencies.** `server/ksp-mu` (lib, std only: KSP's `.mu` format, read with `from_le_bytes`; no crate for the format exists). `server/nova-aero` (lib; modules `geometry`, `voxel`, `sections`, `body`, `wing`, `model`, `eval`, `stability`, `cases`). Inside `nova-aero` the **evaluator side** (`eval`, `flow`, `curve`, `model`) uses `std` and those four modules only, because Task 16 ports it line by line to C#; a test (`the_evaluator_uses_only_std`, Task 6) reads their sources with `include_str!` and fails on any `use` of a crate other than `std`, `core`, `crate`, `super`. The **build side** (`geometry`, `voxel`, `sections`, `body`, `wing`, `stability`) may use crates: `nalgebra` (Decision 17) in `stability` only. `parry3d-f64` is a dev-dependency (Decision 18). No `rayon` (it is in `Cargo.lock` through another crate): fan-out stays on `pool.rs`. The aerodynamics itself (DATCOM, slender-body, Ackeret, the FloatCurve Hermite evaluation in `nova_sim::atmosphere`, Task 11) is Nova's own code: no maintained crate covers it. The server's adapter is `server/nova-server/src/aero.rs`, its mesh assembly `server/nova-server/src/meshes.rs`. The client's C# is `plugins/Nova.Client/Aero/` (`AeroEval.cs` and `Air.cs` pure C# with no Unity or protobuf types; `AeroProto.cs` and `Atmospheres.cs` convert from protobuf; `PartMeshes.cs` reports the mesh assembly; `AeroForces.cs` applies). *Reason:* the evaluator is shared by the server, the scripted client and (ported) KSP, so its surface stays what C# can mirror; the build runs only on the server and may use what helps there.
2. **The server reads KSP's meshes; KSP reports only how they are assembled.** A part's shape is triangles from KSP's own `.mu` files in GameData, read by `ksp-mu`. Which meshes make the part and where each sits is KSP's report, per simulated part and per shape state (`FIXED`; `FOLDED` and `EXTENDED` for a deploy animation): for each mesh, the model file's GameData URL (as `GameDatabase` names it, without `.mu`), the path to its object inside that model (child indices from the model's root object, file order), which component (a renderer's mesh, a skinned renderer's, a mesh, box, sphere or capsule collider, and its index among components of that kind on the object), and the 3×4 affine map from the mesh's own space to the part's axes (so `rescaleFactor`, a `MODEL` node's position, rotation, scale and `parent`, ModuleManager's edits to them, the base variant's `GAMEOBJECTS` and the deploy animation's pose are all KSP's, as loaded). A mesh with no file (made at run time by a mod, or a skinned mesh, which KSP bakes in the state's pose) is sent as triangles in the part's axes, in the same message. With no KSP the server assembles the same list itself from the `PART` config (Task 9: `MODEL` nodes, or the first model in the config's directory; `rescaleFactor`; base variant; `ModuleJettison` shrouds off; `FIXED` only). *Reason:* the meshes are KSP's files, so sending them is waste; the assembly is what only KSP knows once ModuleManager, variants and animations have had their say; the report is a few hundred bytes a part, and the server keeps full meshes (no decimation, no hulls), so thin and concave shapes (wings, engine bells, cargo bays) keep their area.
   - **Colliders or renderers: FAR's rule (study §1.1.3), decided by the server.** KSP reports every active mesh, colliders and renderers alike, each with its kind; the server (`meshes::choose`) computes both bounds in the part's axes and uses the colliders when the renderers' footprint `Rx·Rz < 1.6·Cx·Cz`, height `Ry < 1.2·Cy` and centres `|R_c − C_c| < 0.3 m`, else the renderers. Renderer bounds: every `MeshFilter` mesh with a `MeshRenderer`, every skinned mesh, every mesh collider's mesh, objects on layer 1 (TransparentFX) left out; collider bounds: mesh, box, sphere and capsule colliders that are not triggers. Collider geometry: a mesh collider's own mesh (what PhysX collides with: KSP's loader forces every mesh collider convex, `PartReader.cs` 437–493), a box as its 12 triangles, a sphere and a capsule tessellated (icosphere level 2; the capsule as two hemispheres and a 32-segment tube). *Reason the server decides:* one rule in one place for both paths (with no KSP the server has only the files), applied to exact triangles; the client reports facts and decides nothing. *Departures from FAR:* sphere and capsule colliders count (FAR ignores them; they are what KSP's physics uses); a mesh collider is its own mesh, not the renderer mesh on the same transform (FAR's reason, that Unity's collider mesh lacks triangles, does not hold for the file). Per-part overrides (FAR's `forceUseMeshes`) and the fairing and drill special cases are not built (Task 20 files it).
3. **Voxel budget and grid.** FAR's: 250,000 cells for a vessel with a command part, 20,000 otherwise and for each part's "alone" build. Cubic cells, edge `cbrt(bounding-box volume / budget)` grown by 1 % steps until the padded grid fits, grid padded by one empty cell on every side, aligned with the vessel frame (the root part's rest axes). Voxelisation is FAR's shell and flood on a triangle soup (study §1.3; Task 3b): every triangle is clipped exactly into the cells it crosses (the *shell*: conservative, so an opening narrower than a cell never lets the air through); the outside air is a 6-connected flood from the padding over cells that are not shell; *solid* is everything the air does not reach. Interior cells have fill 1; a shell cell that touches no exterior cell has fill 1 (the air cannot reach it, so a part inside a fairing changes nothing); a shell cell next to the exterior has its volume fraction from a 4×4 lattice of lines per cell along each axis (inside by crossing parity, re-anchored at every non-shell cell), the mean of the three axes. Exposed surface is measured from the triangles themselves: a triangle's piece in a shell cell counts its exact area when the air is found within three cells along its normal's dominant axis. *Reason:* FAR's figures are the design's starting point (open question 2); a shell and flood is robust to render meshes that are not watertight, and measuring area from the triangles keeps a wing thinner than a cell at its whole area by construction.
4. **Table resolution.** Mach curves at 25 fixed knots, `MACH_KNOTS = [0, 0.3, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.2, 1.35, 1.5, 1.75, 2, 2.5, 3, 4, 5, 7, 10, 15, 25]`, interpolated linearly, held at the end values outside. α and β are **not** tabulated: each term's dependence on the flow direction is its closed-form law (slender-body `sin 2α cos(α/2)`, crossflow `sin²α`, axial `cos²α`, wing `sin α cos α` with stall), evaluated over the whole sphere. Reynolds is a separate factor (the skin-friction law at the frame's Reynolds number). *Reason:* the build's integrals depend on Mach (wave drag from oblique cuts), the angle laws are analytic, and a 2-D angle table per part would cost megabytes per vessel and lose accuracy near α = 0. This departs from the design doc's "tables against Mach, α, β" in form only; the evaluator stays a look-up and a sum.
5. **α beyond the table** does not arise: every flow direction on the sphere is evaluated by the angle laws; Mach above 25 holds the last knot; flow slower than 0.1 m/s or air with density 0 gives no force.
6. **Stock's aerodynamics off, per part.** Harmony prefixes on `FlightIntegrator.ApplyAeroDrag(Part, Rigidbody, ForceMode)` and `FlightIntegrator.ApplyAeroLift(Part, Rigidbody, ForceMode)` that skip the original for a part whose `NovaPartModule` holds a model; postfixes on `FlightIntegrator.CalculateAreaExposed(Part)` and `FlightIntegrator.CalculateAreaRadiative(Part)` that return the model's areas for such a part; a postfix on `FlightIntegrator.UpdateAerodynamics(Part)` that sets `part.rb.angularDrag = 0` and `part.ShieldedFromAirstream` from the model. *Reason:* `PhysicsGlobals.ApplyDrag` is global and would also stop drag on parts Nova does not simulate; skipping only the two `Apply*` calls leaves stock computing `dynamicPressurekPa`, `mach` and the rest that its thermal model reads (`~/dev/ksp-src/Assembly-CSharp/FlightIntegrator.cs` lines 5899, 5938, 5981, 6547, 6607).
7. **Frames.** Every vector in a model is in the part's own axes as KSP has them (as `AttachNode.position`). Rotation-induced velocity is `v + ω × p`, componentwise as Unity's `Vector3.Cross`. Forces are newtons in Rust and in the model; the client divides by 1000 for KSP's kN.
8. **Body force on a part** acts at three points (axial, potential, crossflow), each the weighted centroid of the slices the part has a share of; a slice's share goes to the parts with exposed faces in it, by exposed face area (study §2.3); a slice with no exposed face shares by fill.
9. **Wings.** Planform from `[wing]`: the panel lies in the part's X–Y plane, span along the part's −X (times −1 when the prefab's surface node points along −X, study §5.A.2), leading edge toward +Y, normal +Z rotated about the span by the incidence, root mid-chord at `root_offset_m` (default the origin). Panels joined in the part tree whose normals are parallel (|n·n′| ≥ 0.98) form one half-wing; its aspect ratio is `2b²/S` (reflected across the body), clamped to [0.25, 30]. *Reason:* the part tree is the server's (design: "not by raycasts"); a half-wing reflected in the body is the image-plane model, and it gives a lone fin its proper aspect ratio too.
10. **Wing interaction (AERO-12).** Downwash is a per-wing factor fixed at build: for each other half-wing U whose aerodynamic centre is ahead of W's by more than 0.1 m along the vessel axis, `dε/dα += 2·CLα_U(0)/(π·AR_U) · o / (1 + (2h/b_U)²)` (o: the share of W's span inside U's, projected on U's span line; h: distance of W's AC from U's plane); `downwash_factor = clamp(1 − Σ dε/dα, 0, 1)`. Shielding: a wing's lift is scaled by `exposure = clamp(exposed wetted area / alone wetted area, 0, 1)`.
11. **Rebuilds.** A vessel's model is rebuilt when its *aero key* (structure revision, and each deployable part's settled shape state) changes, at most once per 1.6 s of UT (FAR's 80 ticks); `Separate` and `Reconcile` build their vessels at once, unthrottled. Between a client-reported break-up and the new model, a part whose vessel is not the model's flies on its `alone` coefficients.
12. **Variants and states.** Assemblies are reported for the base variant only (Nova does not choose variants yet). A part with a deploy animation is reported at both ends (`FOLDED` at normalized time 0, `EXTENDED` at 1); the model uses the state the part last settled in; interpolation while moving is not built (a porting issue, Task 20). With no KSP the server has the model's rest pose only, as `FIXED`, and uses it for any state with no report.
13. **Editor analysis** is a topic of its own, `EDITOR_AERO` (payload `EditorAero`), with a topic command `SetAeroCondition`; recomputed when the document's revision or the condition changes, never per frame. Default condition Mach 0.5, altitude 1,000 m, α 5°, over the launch site's body.
14. **Parachutes** are a term of the model (`Canopy`), not a shape: the canopy's mesh is left out of the part's shape (hidden on KSP's prefab before the mesh report; left out of the server's own assembly by `canopy_transform`). Server state: stowed, armed (its stage fired), semi-deployed (air at `min_pressure_atm` or more), fully deployed (below `deploy_altitude_m`, opening over `deploy_s`). `PartOutput.chute` carries the drag share as a `Ramp`. A chute whose canopy is out in dynamic pressure above `max_deploy_q_pa` breaks off (AERO-17): the strength travels in the model's `Canopy`, KSP (and the scripted client) compares and breaks the part off, and the break-up is reported as any other (`specs/architecture.md` §5.5, §5.8; *revised 2026-12-17*: the plan had a server-side `cut` state, which the spec does not). The client draws the canopy by posing animations the definition names (`semi_animation`, `full_animation`, `canopy_transform`), as `deploy_animation` already is for panels.
15. **Checking the C# port.** `cargo test -p nova-aero` writes and checks `server/nova-aero/tests/cases.txt` (models, flows, expected forces); `plugins/Nova.AeroCases` (net8.0 console compiling `plugins/Nova.Client/Aero/AeroEval.cs`) reads it and must agree to 1e-9 relative; `just aero-cases` runs it and CI runs it in the plugins job.
16. **Test-only parts.** The server's fixtures gain a nose cone, a fin and a parachute; every fixture part gets a small `.mu` model (boxes, cylinders, frusta and a thin fin matching its attach nodes), written by a checked-in script with Nova's own `.mu` writer (`parts/nova_parts/mu.py`), named by a `MODEL` node in its `PART` config, and compiled into the server with the configs (Task 9). The KSP harness flies a stand-in definition for stock's `parachuteSingle` kept in `tools/ksp-harness/fixtures/aero/` with `stand_in = true`, never in `data/`. No definition for a stock wing, fin or parachute is added to `data/` (that is the owner's design; Task 20 files it).
17. **Stability's eigenvalues** come from `nalgebra` 0.35 (`nalgebra = { version = "0.35", default-features = false, features = ["std"] }` in `nova-aero`, used in `stability.rs` only): `nalgebra::Schur::try_new(m: Matrix4<f64>, f64::EPSILON, 1000)` then `.complex_eigenvalues()` (a `Vector4<nalgebra::Complex<f64>>`; both checked in nalgebra 0.35.0's `src/linalg/schur.rs`, and run: a matrix of NaN gives `None`, no panic, no hang). A matrix with a non-finite entry, or `try_new` giving `None`, gives no modes (`Analysis.modes` empty). *Reason:* the QR iteration is sequential f64 arithmetic with a fixed iteration bound, so the same matrix gives the same bits on any number of workers; it is better conditioned than a characteristic polynomial. (`parry3d-f64` 0.31 is built on `glam`, not `nalgebra`: nalgebra is a dependency of its own here, checked with `cargo tree`.)
18. **`parry3d-f64` is a test oracle, not part of the build.** `parry3d-f64 = { version = "0.31", features = ["enhanced-determinism"] }` is a dev-dependency of `nova-aero`. Task 3b's tests check the voxeliser against `parry3d_f64::transformation::voxelization::VoxelizedVolume::with_voxel_size(points, indices, cell, FillMode::FloodFill { detect_cavities: false }, false)` (voxel `(i, j, k)` centred at `min(points) + cell·(i, j, k)`, `voxel(i, j, k) -> VoxelValue`) and its shell against `parry3d_f64::query::details::intersection_test_aabb_triangle(&Aabb, &Triangle)` (all checked in 0.31.1's source and run). *Reason it is not used in the build:* its `VoxelizedVolume` has no per-part owner, no partial fill, no areas, no padding, no budget and a private origin, so the voxeliser is Nova's either way; exact clipping of a triangle into cells (needed for areas) already decides which cells it crosses, so the SAT test would be a second rule; its convex hull has `unwrap`s inside and nothing needs a hull now (mesh colliders are used as they are, Decision 2); and a std-only build keeps the determinism argument to Nova's own loops. Not used either: `meshopt` (the server reads whole meshes; voxelising costs per triangle and stock meshes are small, so a per-part cap, Decision 19, replaces simplification).
19. **Limits on meshes.** Per part and state: at most `MAX_TRIANGLES_PER_PART` triangles (start at 262,144; Task 3a's stock test prints the largest stock part's count, and the constant must be at least twice that), at most `MAX_MESHES_PER_PART = 256` placements, every vertex finite with `|coord| ≤ MAX_COORD_M = 1000` in the part's axes after its placement, every index in range, every matrix entry finite with a determinant of magnitude in [1e-9, 1e9]. Over a limit is refused with a message naming the part's title (from KSP) or a warning naming the file and part (from files); never a panic. Triangles of zero area are dropped. Per vessel: the build sums parts' triangles and a vessel over `MAX_TRIANGLES_PER_VESSEL = 8,388,608` is built from the parts that fit, in part order, and the rest are named in `Model.unshaped`. `ksp-mu` bounds every count it reads by the bytes left in the file and nests objects at most 256 deep.
20. **I/O stays outside the core.** `.mu` files are read by `meshes::MeshLibrary` (a cache of parsed models by URL), at startup in `Catalog::from_dirs` (which already reads GameData) and in `net.rs` when a `ReportPartGeometry` arrives, before the core sees it (as `KspLog` is handled there): each file reference is replaced by the triangles it names, in the part's axes; a reference the library cannot read stays a reference, and the core asks KSP for those meshes' triangles with a `SendMeshes` directive. The core only ever holds triangles. With no `--gamedata` the library is the compiled-in fixture models.
21. **The air is the server's (owner, 2026-12-16; `specs/architecture.md` D29).** Each body's atmosphere (pressure and temperature against altitude as FloatCurve keys with tangents, the depth, the gas's molar mass and ratio of specific heats) is a body file in Nova's data (`data/Bodies/<body>.toml`, format in `defs.rs`), stock's transcribed once by hand from a running KSP (Task 11). KSP reports no air: `BodyDef.atmosphere_depth` and `VesselInput.static_pressure_kpa` go. The server sends every body's tables once, after `Welcome` and after each accepted `ReportInstall` (`SetAtmospheres`, Task 11a); KSP and the scripted client evaluate them at each part's altitude with a port of `nova_sim::atmosphere`, checked against cases the Rust writes. *Reason for tables, not per-frame figures:* a part's air depends on where it is in the physics frame KSP is computing, which the server sees a frame or more later (three or four on the laptop); evaluating in KSP keeps the frame loop local, as the forces themselves are. The air varies with altitude only: KSP's day, latitude and season temperature offsets are not part of it. Everything of stock's that reads KSP's own atmosphere stays stock's (the part-thermal model, heating being AERO-18 and open; effects; stock's readouts); since Nova's data is stock's curves, the two differ only by those temperature offsets.

## FAR departures, audited

Every place this plan or the study (§1.10, §5.L, §10.2–§10.5) has Nova differ from FAR, with its verdict. **Keep FAR's** means the task implements FAR's arithmetic as the study states it (with the study's section), even if it looks wrong; **fix** means Nova does what the text says instead.

| # | What | FAR does | Verdict | Task |
|---|---|---|---|---|
| 1 | Body skin friction below Mach 1 (study §3.2, §10.2 item 1) | `Cf·FF·S_wet/N` (N the slice count) at Mach 0 and 1, `Cf·S_wet` at Mach 2 | **FAR's magnitude, made independent of resolution (owner, 2026-12-16)**: players know FAR's slippery subsonic bodies, but a drag that changes with the slice count is a bug. Nova divides by a fixed `SUBSONIC_SKIN_DIVISOR` instead of N (start at 100, a typical FAR slice count for stock craft; Task 13a sets the final value against FAR on the slice and a spaceplane, and records it). | 3c, 4, 6 |
| 2 | Skin-friction law (study §3.2, §5.D.1) | `0.074 Re^-0.2` less the laminar-run correction above 5×10⁵, Blasius below, both ×1.08; rarefied blend toward 0.075 by `M/Re`; Re on Eckert's reference temperature | **Keep FAR's** (replaces Task 1's Prandtl–Schlichting with `(1+0.144M²)^-0.65`; at Mach 2 FAR's is about 1.4× it). Sutherland's law stays Nova's reference (1.716e-5 Pa·s at 273.15 K): FAR's per-body references change Cf by a few per cent, not felt. | 3c, 6 |
| 3 | Wetted area counted as voxel faces (study §3.2: about 4/π too much on a cylinder) | faces | **Fix**: an artifact of resolution with no purpose; Nova measures the triangles (Decision 3). | 3b |
| 4 | Flatness ratio (study §1.10 item 4, §10.5) | `F = (λ₁/λ₂)^¼`, clamped to ≤ 10, NaN → 1 | **Keep FAR's** fourth root and clamp: it sets how much a flat body lifts. | 3, 3c |
| 5 | Axis-aligned flat sections report F = 1; accumulators not reset off the Y axis; flat normal built in the wrong plane (study §1.10 items 1–3) | — | **Fix**: they depend on how the craft lies in the grid. `flat_normal` is the section's true normal (the λ_min axis, the direction it is thinnest in). | 3 |
| 6 | Smoothing of the area distribution (study §2) | Gaussian σ = 0.015 L, two passes on A, one on A″ | **Keep FAR's**, with no floor in cells: it is what makes joints cheap. | 3 |
| 7 | Wave drag (study §3.1, §3.4, §10.2 items 2–6) | FAR: the sonic value per slice from the near-field Cp at Mach 1.2 and `D_s`, falling as `1/β` toward Newtonian above Mach 1 | **Nova's own, with FAR's smoothing (owner, 2026-12-16: realistic feel, not FAR's tune copied)**: Task 3's slender-body (von Kármán) integral on normal cuts at Mach 1 and oblique Mach-plane cuts above it, on FAR's σ = 0.015 L smoothing (two passes on the area, one on A″), which is the forgiveness for joints (AERO-1), blended toward Newtonian `H` above Mach 3. It keeps the area rule (AERO-8) by construction. Its magnitudes are checked against FAR's in Task 13a; if they differ by more than the tolerance there, the finding goes to the owner, not a retune. | 3, 3c |
| 8 | Critical Mach (study §3.6) | fineness table × roughness factor | Keep FAR's (already). | 3 |
| 9 | Subsonic pressure drag (study §3.5) | `0.325·H·φ·λ` | Keep FAR's (already). | 4 |
| 10 | Base drag (study §3.5) | `B = 0.21·ΔA_c`, scaled by `|ΔA_c/ΔA_max|` below `ΔA_max = min(0.1·min(A_{i±1}), 0.01 L)`, ÷F² (×F² if F < 1); 0.2 B at `M_crit`, B at Mach 1, then inside `D_s`'s `1/β` schedule | **Keep FAR's**, clamps included: they make small steps cheap (AERO-1). Replaces the plan's `B/M²`. | 4 |
| 11 | Potential normal force (study §4.1) | from `ΔA_c` clamped to `±min(0.1·min(A_{i±1}), 0.01 L)`, negative values zeroed | **Keep FAR's**, clamp included (the plan had only the zeroing). | 4 |
| 12 | Crossflow drag coefficient (study §4.1 item 3) | Mach curve × Reynolds (drag-crisis) curve on the crossflow Reynolds number, Reynolds faded out between `M_c` 0.4 and 0.5 | **Keep FAR's**, both curves (the plan kept the Mach curve only). Nova lumps slices per part, so `Re_c` is on the part's crossflow-weighted mean diameter. | 6 |
| 13 | Rotation velocity (study §4.1 item 1, §10.2 item 8) | `v + r × ω`, about the part origin | **Fix**: `v + ω × p` at each force point; the reversed sign drives rotation instead of damping it. | 6 |
| 14 | Section pitching moment and damping (study §4.2, §10.2 item 7) | `m = cos α sin α·m_f/f_N` with `m_f` the Newtonian moment blend; pitch/yaw damping `−0.1·|4 cos α sin α m_f|·ω_⊥`; roll damping `R = Cf·curve(M)·0.5·(2r)(0.75 + 0.25F)`, quadratic in rate | **Keep FAR's**: it is how FAR rockets handle. (The design's "textbook non-dimensional damping" is not built.) | 4, 6 |
| 15 | Rarefied split (study §3.2) | a share `Kn* = M/(Re + M)` of the friction turned to act against the velocity | **Keep FAR's** (the plan had none). | 6 |
| 16 | Wings counted also as bodies (study §10.2 item 12) | both | Keep FAR's (already, Task 5 step 3). | 5 |
| 17 | Lift slope (study §5.B.2) | Helmbold, β² frozen at 0.19 from Mach 0.9 | Keep FAR's (already). | 5 |
| 18 | Leading-edge sweep from half-chord sweep (study §5.A.3, §10.4) | the taper term with `2/AR_t`, twice the textbook | **Keep FAR's**: it sets swept wings' wave drag, Oswald factor and supersonic lift as players know them. | 5 |
| 19 | Wing thickness (study §5.B.4, §5.D.2) | fixed 4.8 % for the supersonic diamond and wave drag | **Keep FAR's**: a thicker wing in a definition would otherwise cost `(τ/0.048)²` more wave drag. `[wing] thickness_ratio` stays in the format and is *unused* (`UNUSED_ATTRIBUTES`). | 5, 8 |
| 20 | Supersonic lift (study §5.B.3–§5.B.4) | shock-expansion on the 4.8 % diamond × the leading-edge factor `K_LE`, `M_s = max(M, 1.2)` in the transonic blend | **Keep FAR's** (replaces the plan's Ackeret formula). | 5 |
| 21 | Transonic blend of wing lift and induced drag (study §5.B.3, §5.D.3) | FAR's cubic `s(M)` from 0.8 to 1.4 | Keep FAR's (the plan's `smoothstep(0.8, 1.4, M)` is the same cubic). | 5 |
| 22 | Flat-plate `Cd_max` (study §5.C.3) | 2.5 against 2.78 at Mach 1 | **Fix** the jump only: linear between its values at 0.95 and 1.05. | 6 |
| 23 | Stall angle from the previous evaluation's slope (study §5.C.1) | order quirk | **Fix**: the current slope. | 6 |
| 24 | Stall constants and hysteresis (study §5.C.2–§5.C.3) | 1.6, 10 and 25 per rad, 0.769, ×(1 + 3s) | Keep FAR's (already). | 6 |
| 25 | Oswald factor (study §5.D.3) | Nita–Scholz with `k_F = 0.974008` and `Cd0` including the wing's wave drag | **Keep FAR's**: `e` tabulated against Mach with `Cd0 = wave(M) + 2.2·Cf(Re 10⁷)` (the only departure: Reynolds at a typical flight value so `e` stays a table). | 5 |
| 26 | Upstream interaction and downwash (study §5.F.2, Decision 10) | a rear panel's slope, stall, sweep and wave drag blended with upstream panels' by raycast weights (a tail keeps its slope when the slopes match); order dependent | **Open**: Nova keeps Decision 10's downwash and exposure until Task 13a compares a simple spaceplane's CLα and margin with FAR's; the order dependence is a bug Nova does not have either way. | 5, 13a |
| 27 | Effective span and chord under sideslip (study §5.A.4) | per frame | **Open**: Task 13a compares `cn_beta` with FAR's; adopt FAR's if outside tolerance. | 6, 13a |
| 28 | Whole-wing aspect ratio (study §5.F.4) | raycasts and mesh heuristics | Nova's half-wings from the part tree (Decision 9): structure, not tuning; checked in Task 13a. | 5, 13a |
| 29 | Rate derivatives' units, products of inertia 1000× small (study §5.L, §6) | — | **Fix**: textbook non-dimensional rates, inertia in kg·m². | 7 |
| 30 | Editor skin friction fixed at 0.005 (study §3.2) | editor only | **Fix**: the editor evaluates at the chosen condition's real Reynolds number (AERO-15: editor and flight the same). | 13 |
| 31 | Voxeliser bugs (study §1.10 items 5–14) | — | **Fix** (Task 3b's voxeliser has none of them). | 3b |
| 32 | Flap increment × `|sin α|`; rear panel's stall angle doubled (study §5.L) | — | Control surfaces are Phase 3; the plan that builds them decides, under Decision 0. | — |

## Global Constraints

From `CLAUDE.md`, binding on every task:

- FAR's tuning is the gameplay reference (Decision 0, AERO-1): a craft is treated as if it were well faired; keep FAR's magnitudes wherever players feel them, depart only for clear bugs (discontinuities, jumps, NaN, wrong-way physics, order or axis dependence). A test never states a textbook figure FAR does not reproduce; it states FAR's, or an invariant.
- The server core is synchronous and deterministic: no IO, no wall clock; the same inputs give the same outputs, the same bytes on any number of worker threads. Nothing a peer sends may make it panic.
- Work fanned out goes through `pool.rs` (`Pool::map`), results merged in id order; a task gets `&mut` to its own item only.
- Each fact has one source: a part's meshes are KSP's `.mu` files; which meshes make it and where they sit, attach nodes and bounds are KSP's report (offline: the `PART` config for the assembly, a file extracted from KSP for attach nodes); everything simulated is Nova's TOML, and so is each body's atmosphere (`data/Bodies`, Decision 21): never read KSP's air (`part.atmDensity`, `vessel.speedOfSound`, `staticPressurekPa`, `CelestialBody.GetDensity`) for anything Nova computes. Never derive Nova data from stock `MODULE` nodes or work it out in C#. (Reading `ModulePartVariants` and `ModuleJettison` in Task 9 mirrors how KSP and `Install.TakeOver` assemble the model; it is not Nova data.)
- Definitions: TOML, units in key names (`_m`, `_m2`, `_deg`, `_pa`, `_atm`, `_s`, `_n`), read strictly; the format is documented once in `server/nova-server/src/defs.rs`. An attribute the server does not act on yet is listed in `defs::UNUSED_ATTRIBUTES`; teaching it means taking it off the list.
- Edit `.proto` files, never generated code. Bump `PROTOCOL_VERSION_CURRENT` in `nova_control.proto` (now 22, after the merge of `main` on 2026-12-17) or `nova_topics.proto` (now 32) in the same commit as any change to that file; run `just ui-proto` after `nova_topics.proto` changes and `just client-build` after `nova_control.proto` changes.
- No PAW controls, no `[KSPField(isPersistant)]`; part modules render from current server state and hold no gameplay state.
- No migration or fallback code for old saves, crafts or protocol versions.
- Specs state intent only, present tense; a change to player-visible behaviour updates its spec in the same commit; gaps go to GitHub issues labelled `porting` (Task 20 only, since `aero` is not merged).
- Tests cite rule ids (`AERO-n`) in their names or doc comments; numbers come from the design (FAR's arithmetic as the study states it, textbook laws where FAR's are the textbook's, the rules' examples), never from fixtures.
- Text a player may read names parts by title, never by id.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

The inputs no task's main tests exercise that are most likely to bite. Each has a test in the task named.

1. **A part with no shape** (KSP reported no mesh, the files could not be read and KSP did not send the triangles, or the vessel's triangle limit was reached): it is left out of the voxels, makes no body force, keeps its wing/canopy terms, and the editor names it in `unshaped_parts`; nothing panics (Task 4 `a_part_with_no_shape_makes_no_body_force`, Task 13 `editor_aero_names_parts_without_a_shape`).
2. **Still air and vacuum:** zero velocity, density 0, temperature 0 give exactly zero force and no NaN (Task 6 `still_air_and_vacuum_give_zero_force_and_no_nan`; C# the same cases in Task 16). The air itself at the top of the atmosphere, above it, at a NaN altitude, for a body with no table, and before any `SetAtmospheres` has arrived: zeros, never NaN or a throw, in Rust and C# alike (Task 11 `there_is_no_air_above_the_top_with_no_gas_or_at_no_altitude`, Task 11a's cases).
3. **Flow exactly along or across the axis** (α = 0°, 90°, 180°, and β = ±90°): finite, continuous forces (Task 6 `forces_are_continuous_through_alpha_0_90_180`).
4. **Hostile meshes:** from a peer, NaN or huge coordinates or matrix entries, a singular matrix, indices out of range, millions of triangles, thousands of placements, a file URL with `..` or an absolute path, a model path that names no object; from disk, a truncated or corrupt `.mu`, counts larger than the file, objects nested a million deep: refused or bounded with a message naming the part or file, never a panic, never a read outside GameData (Task 3a `corrupt_files_are_errors_not_panics`, Task 3b `hostile_meshes_are_refused_or_bounded`, Task 10 `report_part_geometry_refuses_bad_meshes`). Degenerate geometry (a flat sheet, a single triangle, all triangles of zero area) is voxelised as it is or makes the part unshaped, never a panic (Task 3b `an_open_sheet_is_voxelised_and_counts_its_area_once`).
5. **A separation inside the rebuild window:** both resulting vessels get models in the `Separate` itself, whatever the rate limit (Task 14 `separate_carries_both_models_inside_the_rebuild_window`).

---

## Phase 1: shapes, the body model and the editor's analysis (flight unchanged)

### Task 1: `nova-aero` crate, geometry and flow laws

> Built (`780f306..277c8e6`). Its convex pieces (`Piece`, `directions`, support points, `MIN_THICKNESS_M`, `MAX_POINTS`, `MAX_PIECES`) are replaced by triangle meshes in Task 3b; `V3`, `Pose`, `flow` and `curve` stay.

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

- [ ] **Step 1: Write the failing tests.** In `geometry.rs`: `directions_are_162_distinct_unit_vectors_and_cover_the_sphere` (every |d| = 1 to 1e-12; min pairwise angle > 5°; for 1000 fixed pseudo-random unit vectors u, `max_k d_k·u > 0.97`). `a_kdop_holds_its_points_and_little_more` (a cube of half 1 from `cuboid`: every point inside; the point (1.05, 0, 0) outside; bounds exactly ±1). `line_interval_through_a_sphere_is_its_chord` (sphere r 1 of 2562 points, line along axis 1 at x = 0.6, z = 0: interval ≈ ±0.8 within 2 %). `poses_compose_and_invert` (random poses: `p.then(&q).apply(x) == p.apply(q.apply(x))`, `p.inverse().apply(p.apply(x)) == x` to 1e-12). `degenerate_pieces_are_thickened_not_dropped` (a flat square of points gives a piece whose thinnest extent is `MIN_THICKNESS_M`; a single point gives a cube of that edge; NaN or |coord| > `MAX_COORD_M` or more than `MAX_POINTS` points gives `None`). In `flow.rs`: `skin_friction_follows_blasius_below_transition_and_schlichting_above_it` (AERO-6: equals `1.328/sqrt(1e5)` at Re 1e5, M 0; equals `0.455/7f64.powf(2.58) - 1700/1e7` at Re 1e7, M 0; strictly decreasing over Re 1e3..1e9 sampled each decade except across the transition; at M 2 the turbulent value is `(1+0.144*4)^-0.65` times the M 0 one). `sutherland_matches_the_reference_viscosity` (μ(273.15) = 1.716e-5 exactly; μ(300) ≈ 1.846e-5 within 0.5 %). In `curve.rs`: `mach_curves_interpolate_linearly_and_hold_outside`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p nova-aero` → does not compile (crate missing).
- [ ] **Step 3: Implement.** `Cargo.toml` with `version.workspace = true` etc. as `server/nova-server/Cargo.toml` and no dependencies. `from_points` computes `offsets[k] = max_i d_k·p_i`; thickening: for any direction pair ±d_k with `offsets[k] + offsets[opposite] < MIN_THICKNESS_M`, push both outward equally. `transformed` rotates normals and points and adds `n'·t` to offsets.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS. `just test` → PASS.
- [ ] **Step 5: Commit.** `git add server/nova-aero && git commit -m "feat(aero): nova-aero crate: convex pieces, poses, flow laws, Mach curves"` (message ending with the co-author line).

### Task 2: Voxeliser

> Built (`277c8e6..ce0f2a1`; the fix measured exposed surface at scan-line crossings, `Grid.surface: Vec<Crossing>`). Task 3b replaces its fill from k-DOPs with the shell-and-flood voxeliser on triangles, keeping `Grid`, `Grid::solid`, `Crossing`, `exposure` and the invariants of these tests.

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

- [ ] **Step 1: Write the failing tests** (in `voxel.rs`, each building pieces with `test_shapes`): `a_sphere_voxelises_to_its_volume_and_area` (r 1: Σ solid × cell³ = 4π/3 within 2 %; wetted 4π within 5 %). `a_cylinder_and_a_box_have_their_wetted_areas` (cylinder r 0.625, length 4 (with ends): `2πrL + 2πr²` within 5 %; box 1×2×3: 22 within 5 %; both also rotated 30° about two axes, still within 5 %). `a_thin_plate_does_not_vanish` (a plate 4 × 1 × 0.03 m: Σ fill × cell³ = 0.12 within 10 %; wetted ≈ 8 within 10 %). `a_part_inside_another_is_shielded` (AERO-3: a cylinder r 0.5 inside a cylinder r 1: the inner part's exposure is all zero; the grid's `solid` sum is the outer cylinder's alone, bit for bit, and so is the outer part's exposure). `parts_that_touch_present_no_faces_to_each_other` (AERO-3: two cylinders stacked end to end: total wetted = one cylinder of twice the length within 3 %). `voxelising_is_deterministic` (the same input twice gives equal `Grid`s, compared with `==` on every field). `the_budget_bounds_the_cells` (cells ≤ budget × 1.3 including padding for both budgets).
- [ ] **Step 2: Run.** `cargo test -p nova-aero voxel` → FAIL (module missing).
- [ ] **Step 3: Implement** `voxelise` and `exposure` per the Interfaces. Per piece: choose the grid axis of its smallest AABB extent; for each cell column on the 4×4 sub-lattice of the other two axes inside the piece's AABB, `line_interval` gives `[t0, t1]`; add `(overlap with each cell along the line) / cell_m / 16` to each cell's fill.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): voxelise a vessel from convex pieces; exposure and wetted area`.

### Task 3: Sections, area distribution and wave drag

> In progress when Decision 0 was made. Rulings for it: the smoothing is FAR's as written below (σ = 0.015 L, two passes on the area, one on A″, no floor in cells: the forgiveness for joints); `flat_normal` is the section's true normal (λ_min: a direction bug in FAR, audit row 5); the flatness is FAR's fourth root (audit row 4). Its wave drag (von Kármán, oblique cuts) is kept in the model (audit row 7, owner 2026-12-16), on FAR's smoothing.

**Files:**
- Create: `server/nova-aero/src/sections.rs`
- Modify: `server/nova-aero/src/lib.rs`

**Interfaces:**
- Consumes: Task 2 (`Grid`, `exposure`), Task 1 (`MachCurve`, `MACH_KNOTS`, `smoothstep`).
- Produces:
  - `pub struct Sections { pub axis: usize, pub forward: bool, pub dx: f64, pub x0: f64, pub area: Vec<f64>, pub smoothed: Vec<f64>, pub d1: Vec<f64>, pub d2: Vec<f64>, pub centroid: Vec<V3>, pub flatness: Vec<f64>, pub flat_normal: Vec<V3>, pub share: Vec<Vec<(u32, f64)>>, pub length_m: f64, pub max_area_m2: f64 }` — slice 0 at the nose (the +axis end), `share[i]` the parts' weights in slice i (Decision 8, summing to 1).
  - `pub fn sections(grid: &Grid, parts: &[Exposure]) -> Sections` — main axis: the vessel-frame axis of the solid's longest extent, ties to Y, then X, then Z; the nose is the +axis end. Area per slice from `Grid::solid`. Flatness `F = (λ_max / λ_min)^¼` of the slice's second moments of area about its centroid, clamped to ≤ 10, NaN → 1 (FAR's, audit row 4), `flat_normal` along the λ_min principal direction (the direction the section is thinnest in, its true normal; audit row 5); F = 1 for a round or empty slice. Smoothing: Gaussian σ = 0.015 L, kernel half-width ⌈3σ/dx⌉, two passes on the area, one on `d2`; derivatives by central differences.
  - `pub fn wave_drag_m2(grid: &Grid, s: &Sections, mach: f64, forward: bool) -> (f64, Vec<f64>)` — the slender-body (von Kármán) wave drag `D/q` at `mach ≥ 1` and each slice's contribution (summing to it). At Mach 1 the slices are normal cuts; above, the area distributions of oblique Mach-plane cuts at 8 roll angles θ = kπ/4 (each solid cell binned by `x − β(y cos θ + z sin θ)`, β = √(M²−1), x measured nose-to-tail, y, z lateral about the solid's centroid line; bin volume / dx is the projected cut area), each smoothed as above, `D = mean over θ`. Discrete integral: `D/q = −(dx²/2π) Σ_i Σ_j A″_i A″_j K(|i−j|)`, `K(j) = ln dx + ½[(j+1)² ln(j+1) − 2j² ln j + (j−1)² ln|j−1|] − 3/2` (cell-averaged `ln|x−ξ|`; `0·ln 0 = 0`). The area behind the last slice is held at its value for as many slices again (the wake). `forward = false` reverses the distribution.
  - `pub fn critical_mach(s: &Sections) -> f64` — study §3.6 (FAR's fineness table and roughness factor), stated there in full.
  - `pub fn wave_curve(grid: &Grid, s: &Sections, forward: bool) -> (MachCurve, Vec<MachCurve>)` — total and per-slice: 0 below `critical_mach`, `D(1)·smoothstep(M_crit, 1, M)` between, the oblique-cut value at each knot ≥ 1 up to 3, then blended linearly toward the Newtonian drag `Σ newtonian_m2` (below) by `w = clamp((M − 3)/7, 0, 1)`; per slice the same blend of its wave contribution and its Newtonian `H`.
  - `pub fn newtonian_m2(s: &Sections, forward: bool) -> Vec<f64>` — per slice, study §3.3 `H` (positive drag area, zero where the area does not grow toward the flow).

- [ ] **Step 1: Write the failing tests.** `a_cylinder_has_area_pi_r_squared_along_its_length` (r 0.625, length 6 along Y: every slice between 1 m from each end within 2 % of π r²; axis = 1). `a_sears_haack_body_has_its_closed_form_wave_drag` (AERO-8: length 10, r_max 0.5, 200 frustum slices, budget 250,000: `wave_drag_m2(M=1)` within 5 % of `9π A_max² / (2 L²)`, A_max = π r_max²; forward and backward agree within 2 %). `equal_area_distributions_have_equal_wave_drag` (AERO-8 area rule: a cylinder r and a square box of side r√π, same length, same ogive nose built from frustums: D(1) within 1 %, D(1.2) within 3 %). `a_waisted_body_has_less_wave_drag_than_a_straight_one_with_the_same_wings` (AERO-8's example: a cylinder with a pair of plate wings added at mid-length, against the same with the body's radius reduced under the wings so `A(x)` stays that of the bare cylinder: D(1) of the waisted one is lower). `the_drag_rise_begins_earlier_and_peaks_higher_for_an_abrupt_body` (AERO-8: a blunt cylinder against a Sears–Haack body of the same length and volume: `critical_mach` lower and `wave_curve` at Mach 1 higher). `flatness_is_the_ratio_of_the_section_widths` (a box 2 × 1 cross-section: F within 5 % of √2, FAR's fourth root of the moments' ratio 4; flat normal along the 1 m side). `shares_sum_to_one`.
- [ ] **Step 2: Run.** `cargo test -p nova-aero sections` → FAIL.
- [ ] **Step 3: Implement** per the Interfaces.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): area distribution, oblique cuts and slender-body wave drag`.

### Task 3a: `ksp-mu`, KSP's model files

**Files:**
- Create: `server/ksp-mu/Cargo.toml` (as `server/ksp-cfg/Cargo.toml`: workspace version, edition, license; no dependencies), `server/ksp-mu/src/lib.rs`, `server/ksp-mu/tests/fixtures/make.py`, `server/ksp-mu/tests/fixtures/*.mu` (written by `make.py`, checked in), `server/ksp-mu/tests/fixtures.rs`, `server/ksp-mu/tests/stock.rs`
- Modify: nothing else (the workspace takes `server/*`)

**Interfaces:**
- The format's reference is KSP's own loader, `~/dev/ksp-src/Assembly-CSharp/PartReader.cs` (file versions 0 to 5 all occur in stock: a header `int32 76543`, `int32 version`, a string; then the root object; strings are .NET `BinaryReader` strings, a 7-bit length then UTF-8), with Nova's writer `parts/nova_parts/mu.py` (version 4) as a second reading of it. Entries carry no lengths, so every entry type `PartReader` knows is parsed, including those not kept (materials in each version's form, textures, animations, lights, cameras, particle emitters, wheel colliders), and an unknown entry type is an error.
- Produces:
  ```rust
  pub struct Model { pub version: i32, pub objects: Vec<Object> }   // objects[0] is the root; a parent before its children, file order
  pub struct Object {
      pub name: String,
      pub parent: Option<u32>,
      pub children: Vec<u32>,              // file order: KSP's sibling order
      pub position: [f32; 3], pub rotation: [f32; 4], pub scale: [f32; 3],   // local; rotation x, y, z, w as Unity's Quaternion
      pub tag: String, pub layer: i32,     // TagAndLayer; "" and 0 without one
      pub mesh: Option<Mesh>,              // MeshFilter
      pub renderer: bool,                  // a MeshRenderer is on the object
      pub skinned: Option<Skinned>,        // SkinnedMeshRenderer
      pub colliders: Vec<Collider>,        // file order
  }
  pub struct Mesh { pub vertices: Vec<[f32; 3]>, pub triangles: Vec<[u32; 3]> }   // every submesh's triangles, in order; mesh space
  pub struct Skinned { pub mesh: Mesh, pub bones: Vec<String> }
  pub struct Collider { pub trigger: bool, pub shape: ColliderShape }
  pub enum ColliderShape {
      Mesh(Mesh),                                   // MeshCollider and MeshCollider2 (KSP makes every one convex)
      Box { center: [f32; 3], size: [f32; 3] },
      Sphere { center: [f32; 3], radius: f32 },
      Capsule { center: [f32; 3], radius: f32, height: f32, direction: i32 },
      Wheel,                                        // read and kept as a marker; never a shape
  }
  pub struct MuError { pub offset: usize, pub message: String }    // impl Display, std::error::Error
  pub fn read(bytes: &[u8]) -> Result<Model, MuError>;
  impl Model {
      /// The object at `path`, child indices from the root (empty: the root).
      pub fn object(&self, path: &[u32]) -> Option<(u32, &Object)>;
      /// The path of object `index` (inverse of `object`).
      pub fn path(&self, index: u32) -> Vec<u32>;
      /// The 3×4 affine map from object `index`'s space to the root object's
      /// space, the root's own transform left out (KSP replaces it when it
      /// places the model, PartLoader.CompileModel). f64, rows of [R·S | t].
      pub fn to_root(&self, index: u32) -> [[f64; 4]; 3];
      /// The first object named `name` in a depth-first walk in file order
      /// (what `Transform.Find`/`PartVariant.FindChild` reach for a plain
      /// name); for a `/`-separated path, child by child from `from`.
      pub fn find(&self, from: u32, path: &str) -> Option<u32>;
  }
  ```
- Bounds (Decision 19): every count (vertices, indices, submeshes, bones, materials, keyframes, string lengths) is checked against the bytes left before anything is allocated; objects nest at most 256 deep; an index into a mesh's vertices that is out of range is an error naming the object; nothing panics on any input.

- [ ] **Step 1: Write the fixtures and the failing tests.** `make.py` (run with `uv run --project parts python server/ksp-mu/tests/fixtures/make.py`; header comment: test data written with Nova's writer, run again to regenerate) writes `hierarchy.mu`: a root with two children, one of them with a child of its own (positions, rotations about two axes, a non-uniform scale and a negative one), a box mesh with a `MeshRenderer` and two submeshes, a `TagAndLayer` of layer 1, one of each collider (`MeshCollider2` non-convex in the file, `BoxCollider2`, `SphereCollider2`, `CapsuleCollider2`, one a trigger), a material and an animation (to be skipped). In `tests/fixtures.rs`: `reads_what_nova_s_writer_wrote` (every name, transform, triangle, collider field and the tree equal what `make.py` wrote, the values written out in the test). `paths_and_transforms_compose` (`object(path(i)) == i` for every object; `to_root` of the grandchild equals the product of the two local transforms, written out by hand, to 1e-12; the root's transform does not enter it). `find_reaches_what_unity_would` (a plain name finds the first in file order; `"a/b"` goes child by child). `corrupt_files_are_errors_not_panics` (Review Focus 4: every truncation of `hierarchy.mu` is `Err`; every single byte of it set to 0xFF in turn is `Ok` or `Err`; a vertex count of 2³¹ in a 100-byte file is `Err`; objects nested 100,000 deep, built in the test, are `Err`; the wrong magic is `Err`). `a_skinned_renderer_is_read` (mu.py writes none: the bytes of a one-triangle `SkinnedMeshRenderer` entry built in the test after `PartReader.cs`'s reading of it). In `tests/stock.rs` (the install as `server/ksp-cfg/tests/stock.rs` finds it; skip and say so without one): `every_stock_model_reads` (every `.mu` under `Squad` and `SquadExpansion` reads `Ok`; on a full stock install that is 551 and 151 files; prints the versions seen, the largest file's triangle count over all its meshes and colliders, and its name). `every_stock_mesh_index_is_in_range`.
- [ ] **Step 2: Run.** `cargo test -p ksp-mu` → does not compile.
- [ ] **Step 3: Implement** `read` as a cursor over the bytes (`from_le_bytes`), one function per entry type as `PartReader.cs` has them, each version's differences where it has them (`fileVersion >= 1`, `>= 3`, `>= 4`, `<= 1`).
- [ ] **Step 4: Run.** `cargo test -p ksp-mu` → PASS; `KSP_GAMEDATA=/home/alx/dev/nova/game/GameData cargo test -p ksp-mu --test stock -- --nocapture` → PASS, reading every stock file (the worktree has no `game` link: give the install by the variable). Record in the commit message the largest triangle count it printed.
- [ ] **Step 5: Commit.** `feat(ksp-mu): read KSP's .mu model files: objects, meshes, colliders`.

### Task 3b: Triangle meshes and the shell-and-flood voxeliser

Waits for Task 3 (it changes the helper of `sections.rs`'s tests). Replaces Task 1's convex pieces and Task 2's fill with triangle meshes (Decisions 2, 3, 18, 19); `Grid`, `Grid::solid`, `Crossing`, `Exposure`, `exposure` and `voxelise`'s signature stay, and so does every invariant of Task 2's and Task 3's tests.

**Files:**
- Modify: `server/nova-aero/src/geometry.rs` (remove `Piece`, `directions`, the support points, `MIN_THICKNESS_M`, `MAX_POINTS`, `MAX_PIECES` and their tests; add the mesh types; `test_shapes` returns meshes), `server/nova-aero/src/voxel.rs` (the fill, the shell, the surface), `server/nova-aero/src/sections.rs` (its tests' helper only: shapes are `PartShape`s from `test_shapes`; no assertion changes), `server/nova-aero/src/lib.rs` (module docs), `server/nova-aero/Cargo.toml` (`[dev-dependencies] parry3d-f64 = { version = "0.31", features = ["enhanced-determinism"] }`; description: "from triangle meshes")

**Interfaces:**
- Consumes: Task 1 (`V3`, helpers, `Pose`), Task 2 (`Grid`, `Crossing`, `Exposure`, `VoxelPart`).
- Produces (in `geometry`):
  ```rust
  pub const MAX_COORD_M: f64 = 1000.0;
  pub const MAX_TRIANGLES_PER_PART: usize = 262_144;      // Decision 19; ≥ 2 × the largest stock part (Task 9 checks)
  pub const MAX_TRIANGLES_PER_VESSEL: usize = 8_388_608;
  /// x' = m·[x, 1]: rows of [linear | translation].
  #[derive(Clone, Copy, Debug, PartialEq)] pub struct Affine { pub m: [[f64; 4]; 3] }
  impl Affine {
      pub const IDENTITY: Affine;
      pub fn apply(&self, p: V3) -> V3; pub fn linear(&self, v: V3) -> V3;
      pub fn then(&self, child: &Affine) -> Affine;       // self ∘ child
      pub fn det(&self) -> f64;
      pub fn is_valid(&self) -> bool;                      // every entry finite, |det| in [1e-9, 1e9]
      pub fn from_pose(p: &Pose) -> Affine;
      pub fn from_trs(position: V3, rotation: [f64; 4], scale: V3) -> Affine;   // Unity's TRS
  }
  #[derive(Clone, Debug, PartialEq)] pub struct ShapeError(pub String);   // impl Display
  /// A part's surface as a triangle soup, in its own axes. Not required to be
  /// closed, consistently wound or free of duplicates.
  #[derive(Clone, Debug, Default, PartialEq)]
  pub struct PartShape { pub vertices: Vec<V3>, pub triangles: Vec<[u32; 3]> }
  impl PartShape {
      /// Checks every vertex (finite, |c| ≤ MAX_COORD_M), every index and the
      /// count (≤ MAX_TRIANGLES_PER_PART); drops triangles of zero area.
      pub fn new(vertices: Vec<V3>, triangles: Vec<[u32; 3]>) -> Result<PartShape, ShapeError>;
      /// Appends `other` placed by `placement` (refused if it is not valid);
      /// a placement with det < 0 reverses each triangle's winding. The same
      /// checks as `new` on the result.
      pub fn append(&mut self, other: &PartShape, placement: &Affine) -> Result<(), ShapeError>;
      pub fn is_empty(&self) -> bool;
      pub fn area_m2(&self) -> f64;
      pub fn bounds(&self) -> Option<(V3, V3)>;
      /// The triangle's unit normal by its winding, (b − a) × (c − a) as Unity's cross.
      pub fn normal(&self, triangle: usize) -> V3;
  }
  /// Collider primitives as triangles (Decision 2), in the collider's own space.
  pub fn box_mesh(center: V3, size: V3) -> PartShape;                    // 12 triangles
  pub fn sphere_mesh(center: V3, radius: f64) -> PartShape;              // icosphere level 2, 320 triangles
  pub fn capsule_mesh(center: V3, radius: f64, height: f64, direction: usize) -> PartShape;  // two hemispheres and a 32-segment tube; height ≥ 2r as Unity clamps it
  pub mod test_shapes {   // each a closed, outward-wound mesh unless it says otherwise
      pub fn sphere(r: f64) -> PartShape;                                   // icosphere level 4
      pub fn cylinder(r: f64, length: f64, segments: usize) -> PartShape;   // with its ends; +Y, centred
      pub fn cuboid(half: V3) -> PartShape;
      pub fn frustum(r_bottom: f64, r_top: f64, y_bottom: f64, y_top: f64, segments: usize) -> PartShape;
      pub fn plate(span: f64, chord: f64, thickness: f64) -> PartShape;     // root at the origin, span along −X, chord along Y, thickness along Z, as Task 1's
      pub fn sears_haack(length: f64, r_max: f64, slices: usize) -> PartShape;   // one closed body of revolution, 24 segments, nose at +Y
      pub fn sheet(span: f64, chord: f64) -> PartShape;                     // an open one-sided rectangle laid as `plate` (normal +Z)
      pub fn mirrored_x(shape: &PartShape) -> PartShape;                    // x → −x, winding reversed
      pub fn joined(shapes: &[(PartShape, Pose)]) -> PartShape;             // several in one part
  }
  ```
- Produces (in `voxel`; the public items as Task 2 has them):
  - `VoxelPart<'a> { index, pose, shape: &'a PartShape }` (the new `PartShape`).
  - `voxelise(parts: &[VoxelPart], budget: u32) -> Grid` (Decision 3):
    1. Every part's vertices placed by its pose in the vessel frame. Grid sizing as now (bounds of every vertex; cell `cbrt(volume / budget)` grown by 1 % until `dims` with one cell of padding fits; a degenerate extent falls back as now; no vertices at all gives the one-cell exterior grid).
    2. *Shell.* Each triangle, in part then triangle order, is clipped exactly (Sutherland–Hodgman against the cell planes along x, then y, then z) into the cells it crosses; each piece is a *fragment* `(cell, part, area, triangle)`. A point on a cell plane belongs to the cell above it; fragments on the grid's outer planes are clamped into the cells inside the padding, so the padding is never shell. A cell with a fragment is shell.
    3. *Exterior.* A 6-connected flood from the padding over cells that are not shell (`exterior`). Interior: neither.
    4. *Fill.* Exterior 0; interior 1; a shell cell with no exterior neighbour (6-connected) 1; a shell cell with one: along each axis in turn, the 4×4 lattice of lines per cell (offsets (k + ½)/4) through it; along each line the triangles' crossings, sorted by `(t, part, triangle)`; each maximal run of shell cells along the line is bounded by cells of known state (exterior or not); inside within the run is crossing parity from the state before it; a run whose parity does not end in the state after it (an open sheet, a seam, coincident faces) is solved from both ends and a point is inside only where both say so. The cell's fill is the mean over the three axes of `inside length / cell / 16` summed over its lines, clamped to [0, 1]. A line meets a triangle by edge functions on the two coordinates across the line, each edge evaluated with its end points in a fixed (lexicographic) order and negated for the other direction, so that two triangles sharing an edge give exactly opposite values, and a line through an edge or vertex counts for exactly one of them (the top-left rule).
    5. *Owner.* A shell cell: the part with the largest fragment area in it (ties to the lower index). An interior cell or a shell cell whose fill was set to 1 with no fragment of its own: the owner of the nearest shell cell, by a 6-connected breadth-first walk from every shell cell at once, cells taken in increasing index order at each distance, ties to the lower owner.
    6. *Surface.* A fragment is exposed when, walking from its cell along its triangle normal's dominant axis (largest |n|, ties to the lower axis) in each direction over at most three shell cells, the first cell that is not shell is exterior. Its `Crossing` is `(cell, part, area_m2: the fragment's exact area, normal: the triangle's unit normal, turned to face the exterior when only one direction reaches it, as wound when both do)`. `surface` is in part, triangle, fragment order. An open sheet counts its area once (one triangle, one side): stock's wings and fins are closed meshes.
  - `Grid::solid(cell)`: 0 for an exterior cell, `fill` otherwise (interior and enclosed shell cells are 1, so a cavity inside the shape and a part inside a fairing are cross-section; Task 2's meaning, unchanged for its tests).
  - `exposure` unchanged.
- Determinism: no hash maps; every loop in a fixed order (parts, triangles, cells by index, lines by axis then cell then lattice position); sorts are total (`f64::total_cmp`, then part, then triangle). One vessel is one pool task (Task 12), so the same input is the same bytes on any number of workers.

- [ ] **Step 1: Rewrite the tests first.** In `voxel.rs`, Task 2's eight tests with their tolerances and assertions as they are, on the new `test_shapes` (`a_sphere_voxelises_to_its_volume_and_area`, `a_cylinder_and_a_box_have_their_wetted_areas`, `a_thin_plate_does_not_vanish`, `a_thin_wing_on_a_large_vessel_is_exposed`, `a_part_inside_another_is_shielded` (bit for bit), `parts_that_touch_present_no_faces_to_each_other`, `voxelising_is_deterministic`, `the_budget_bounds_the_cells`), and new: `agrees_with_parry_s_voxeliser_on_closed_meshes` (Decision 18: a sphere, a box and a cylinder at budget 20,000; parry's `VoxelizedVolume::with_voxel_size` given the mesh plus two extra unindexed points at `lo − cell/2` and `hi + cell/2` so that its voxel `(i, j, k)` is centred on this grid's cell `(i, j, k)`; every cell parry marks `PrimitiveInsideSurface` is not exterior and has fill 1 here; every cell parry marks `PrimitiveOutsideSurface` with no `PrimitiveOnSurface` cell in its 26 neighbours is exterior here). `the_shell_is_the_cells_the_triangles_meet` (for 200 triangles of a sphere and of a tilted box: every cell holding a fragment of a triangle is one parry's `intersection_test_aabb_triangle` says it meets with the cell grown by 1e-9·cell, and every cell it says it meets with the cell shrunk by 1e-9·cell holds a fragment of it; fragment areas of each triangle sum to its area within 1e-12 relative). `a_seam_narrower_than_a_cell_does_not_leak` (a box built from six separate face meshes with gaps of 0.4 cell along its edges, a small cylinder inside: the box's inside is not exterior; the cylinder's exposure is zero). `a_mirrored_part_is_its_mirror_image` (`mirrored_x` of an asymmetric shape: equal volume and wetted area to 1e-9 relative; `faces_m2` with +x and −x exchanged). `an_open_sheet_is_voxelised_and_counts_its_area_once` (Review Focus 4: `sheet(4, 1)`: wetted 4 within 1 %, no cell exterior that the sheet crosses, no panic; a single triangle the same). `hostile_meshes_are_refused_or_bounded` (Review Focus 4: `PartShape::new` with a NaN, a coordinate of 1e6, an index out of range, `MAX_TRIANGLES_PER_PART + 1` triangles: `Err`; `append` with a matrix of determinant 0 or a NaN entry: `Err`; a shape whose every triangle has zero area: `is_empty`; a part of 1e-12 m across voxelises without panic; a sphere of `MAX_TRIANGLES_PER_PART` triangles voxelises at budget 250,000 and the test prints how long it took). `wetted_area_is_the_triangles_area` (a closed cube alone: Σ exposed `area_m2` equals the mesh's area to 1e-9 relative). In `geometry.rs`: `affines_compose_invert_and_mirror` and `collider_primitives_are_closed_and_sized` (box area exact; sphere and capsule within 2 % of their closed forms). In `sections.rs`: change only the helper that builds `VoxelPart`s (it takes `(PartShape, Pose)` pairs; `mirrored_x` comes from `test_shapes`).
- [ ] **Step 2: Run.** `cargo test -p nova-aero` → does not compile.
- [ ] **Step 3: Implement** per the Interfaces. Process one axis at a time for the fill's lines (crossings bucketed by line) to bound memory.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS (Tasks 1–3 and these); `cargo test -p nova-aero --release -- --nocapture hostile` and report the time for the largest sphere; `just test` → PASS.
- [ ] **Step 5: Commit.** `feat(aero): voxelise triangle meshes: exact shell, flood, partial fill, exposed area from the triangles`.

### Task 3c: FAR's tuning in what Tasks 1–3 built; the rules renumbered in the code

Waits for Task 3 (and may run before or after 3b: it touches `flow.rs` and the wave-drag half of `sections.rs`, which 3b does not). Decision 0 and the audit's rows 1, 2, 4 and 7.

**Files:**
- Modify: `server/nova-aero/src/flow.rs` (FAR's skin friction; the reference temperature), `server/nova-aero/src/sections.rs` (keep `wave_drag_m2` and `wave_curve` as Task 3 built them, on FAR's smoothing — audit row 7; add `pressure_curves` around them; the flatness's fourth root if Task 3 landed without it), every `AERO-n` cited in `server/nova-aero/src/*.rs` (the rules were renumbered on 2026-12-16: old AERO-n is now AERO-(n+1) for n = 1..19; AERO-1 is the forgiveness rule. The code cites old AERO-2 in `voxel.rs`, old AERO-5 in `flow.rs`, old AERO-7 in `sections.rs`: they become AERO-3, AERO-6, AERO-8. Map each once, by its old number.)

**Interfaces:**
- `flow::skin_friction(reynolds: f64, mach: f64) -> f64` — FAR's (study §3.2, §5.D.1): Re floored at 1; below 5×10⁵ `1.328/√Re`; from it `0.074·Re^-0.2 − (5×10⁵/Re)·(0.074·(5×10⁵)^-0.2 − 1.328/√(5×10⁵))`; both × 1.08; then if `M/Re > 0.01`, `Cf += (0.075 − Cf)·(M/Re − 0.01)/(0.99 + M/Re)`.
- `flow::reference_temperature_k(temperature_k: f64, mach: f64, adiabatic_index: f64) -> f64` — `T·(1 + 0.58·0.843·(γ − 1)/2·M² + 0.032·M²)` (Eckert, as FAR); the evaluator takes the Reynolds number's viscosity at it (Task 6).
- `sections::pressure_curves(grid: &Grid, s: &Sections, forward: bool) -> (Vec<MachCurve>, Vec<MachCurve>)` — per slice, the axial pressure drag area without the base term, and the base term (positive is drag): the subsonic value `0.325·H·φ·λ` held up to `critical_mach(s)` (study §3.5), plus that slice's share of `wave_curve` (Task 3, audit row 7) on top; the base term `B` with FAR's clamp and flatness division (audit row 10), `0.2·B` below `critical_mach`, linear to `B` at Mach 1, then falling as `wave_curve`'s blend toward Newtonian does above it (a base costs at every Mach, AERO-1's bare base). Sampled at `MACH_KNOTS`.
- `pub const SUBSONIC_SKIN_DIVISOR: f64 = 100.0;` in `sections` (audit row 1: FAR's subsonic body-friction magnitude, independent of the slice count; Task 13a sets the final value). Task 4's skin curve uses it in place of N.
- `critical_mach`, `newtonian_m2`, `sections` stay.

- [ ] **Step 1: Write the failing tests.** In `flow.rs` (replacing Task 1's Schlichting test): `skin_friction_is_far_s` (AERO-6: the values at Re 10⁵ and 10⁷, Mach 0, written out from the formula; continuous at 5×10⁵ to 1e-12 relative; at `M/Re = 0.5` the rarefied blend's value; never above 0.075·1.08). In `sections.rs`: `skin_drag_does_not_depend_on_the_budget` (audit row 1: the same cylinder at budgets 20,000 and 250,000: Task 4's subsonic skin area within 3 %; place this test in Task 4 if `skin_m2` does not exist yet, and say so). `the_pressure_drag_of_a_closed_body_is_not_negative` (cylinders, cones, a Sears–Haack body, both directions). `a_step_between_parts_of_similar_size_costs_little` (AERO-1: a stack of three 1.25 m cylinders whose middle one is 1.1 m, against three of 1.25 m, the same nose: drag at Mach 0.5 and Mach 1 within 10 %). `a_blunt_nose_costs_much` (AERO-1, AERO-7: the same stack with a flat top against it with a cone of fineness 2: at least twice the drag at Mach 0.5 and at Mach 1). Task 3's area-rule tests stay as they are. If the AERO-1 tests fail, report the numbers to the controller (Decision 0); do not tune.
- [ ] **Step 2: Run.** `cargo test -p nova-aero` → FAIL.
- [ ] **Step 3: Implement**; renumber the code's rule citations as listed.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS; `grep -n 'AERO-' server/nova-aero/src/*.rs` shows only new numbers (checked by hand against `specs/design/aero.md`).
- [ ] **Step 5: Commit.** `feat(aero): FAR's skin friction, pressure and base curves; rule numbers after AERO-1`.

### Task 4: The body model

**Files:**
- Create: `server/nova-aero/src/body.rs`, `server/nova-aero/src/model.rs`
- Modify: `server/nova-aero/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces (in `model`, the types every later task uses):
  - `pub struct WingPlanform { pub span_m: f64, pub root_chord_m: f64, pub tip_chord_m: f64, pub sweep_deg: f64, pub incidence_deg: f64, pub root_offset_m: V3, pub mirrored: bool }` (`mirrored`: the prefab's surface node points along −X; Decision 9).
  - `pub struct Canopy { pub area_m2: f64, pub drag_coefficient: f64, pub point: V3 }`
  - `pub struct AeroPart { pub id: u32, pub parent: u32, pub pose: Pose, pub shape: Option<Arc<PartShape>>, pub wing: Option<WingPlanform>, pub canopy: Option<Canopy> }` (`parent` 0 for the root; `pose` the rest pose relative to the root).
  - `pub struct VesselShape { pub parts: Vec<AeroPart>, pub controlled: bool }`; `pub const BUDGET_CONTROLLED: u32 = 250_000; pub const BUDGET_DEBRIS: u32 = 20_000;`
  - `#[derive(Clone, Debug, PartialEq)] pub struct BodyCoeffs { pub axis: V3, pub flat_normal: V3, pub flatness: f64, pub reference_length_m: f64, pub skin_m2: MachCurve, pub axial_forward_m2: MachCurve, pub axial_backward_m2: MachCurve, pub base_m2: MachCurve, pub axial_point: V3, pub potential_forward_m2: f64, pub potential_forward_point: V3, pub potential_backward_m2: f64, pub potential_backward_point: V3, pub crossflow_m2: f64, pub crossflow_point: V3, pub crossflow_diameter_m: f64, pub moment_forward_m3: MachCurve, pub moment_backward_m3: MachCurve, pub roll_damping_m: f64 }` — all in the part's axes; `BodyCoeffs::none()` for a part with no share.
  - `#[derive(Clone, Debug, PartialEq)] pub struct PartModel { pub id: u32, pub body: BodyCoeffs, pub alone: BodyCoeffs, pub wing: Option<WingCoeffs>, pub canopy: Option<Canopy>, pub exposed_faces_m2: [f64; 6], pub wetted_m2: f64, pub shielded: bool }` (`WingCoeffs` is declared in Task 5; until then `wing` is always `None` — declare `pub struct WingCoeffs;` as a placeholder here and replace it in Task 5).
  - `#[derive(Clone, Debug, PartialEq)] pub struct Model { pub reference_length_m: f64, pub axis: V3, pub parts: Vec<PartModel>, pub area: Vec<(f64, f64)>, pub unshaped: Vec<u32> }` (`parts` in input order; `area`: (distance from the nose, smoothed area) per slice; `unshaped`: ids of parts with no shape).
  - `pub fn build(vessel: &VesselShape) -> Model` — voxelise (budget by `controlled`), sections, per-part body coefficients; parts taken in order until `MAX_TRIANGLES_PER_VESSEL` (Decision 19), those after it left out and named in `unshaped`; each part's `alone` from `build` of that part by itself at `BUDGET_DEBRIS` (its axis then its own longest).
- Produces (in `body`): `pub fn body_coeffs(grid, sections, exposures) -> Vec<BodyCoeffs>` (vessel axes; `build` rotates into part axes). Per slice i, for part p with weight w = share:
  - skin (audit row 1, FAR's): `skin_m2` is a Mach curve, `FF·S_w/SUBSONIC_SKIN_DIVISOR` at Mach 0 and 1 and `S_w` at Mach 2 and above, FAR's Hermite (slope 0 at each knot) sampled at `MACH_KNOTS`, with `S_w = Σ w·S_wet,i` the part's exposed wetted area and `FF = 1 + 60/FR³ + 0.0025·FR` (FR = L / equivalent diameter of A_max), one FF per vessel (audit row 1: no dependence on the slice count); the evaluator multiplies by `Cf`.
  - axial pressure: `axial_forward_m2 = Σ w·pressure_curves(forward).0[i]`, backward the same (Task 3c: FAR's subsonic pressure drag plus Task 3's wave drag, audit row 7).
  - base (forward flow only): `base_m2 = Σ w·pressure_curves(forward).1[i]` (FAR's, clamps included, audit row 10), kept apart so a firing engine can take it off (AERO-7).
  - potential (AERO-9): `potential_forward_m2 += w · max(0, clamp(ΔA_c,i, ±min(0.1·min(A_{i±1}), 0.01 L)))` with ΔA_c growing toward the tail as the flow meets it nose-first (FAR's clamp and zeroing, audit row 11), point the w·ΔA-weighted centroid; backward with growth toward the nose.
  - crossflow: `crossflow_m2 += w · 2 r_i dx` (r_i = √(A_i/π)), point the weighted centroid; `crossflow_diameter_m` the crossflow-area-weighted mean `2 r_i` (for the Reynolds curve, audit row 12).
  - moments (audit row 14, FAR's study §4.2): `moment_forward_m3 = Σ w·m_f,i(M)` with `m_f` FAR's blend of the slices' Newtonian moment coefficients `m_H` (study §3.3), `0.6·m_H,bwd` below Mach 0.6, `m_H,fwd` above Mach 6, linear between as the study gives it, sampled at `MACH_KNOTS`; backward with the two swapped; `roll_damping_m = Σ w·0.5·(2 r_i)·(0.75 + 0.25 F_i)` over the part's slices (the evaluator multiplies by `Cf` and FAR's `curve(M)`). Where the study leaves FAR's arithmetic unclear (what `curve(M)` is, `AS:436-439`; the Newtonian moment's exact use, `VA:1639-1657`), read FAR's source (FerramAerospaceResearchContinued on GitHub) and follow it, citing file and line.
  - flatness and flat normal: the w·A-weighted means.

- [ ] **Step 1: Write the failing tests** (in `model.rs`; a helper `eval_axial(model, mach)` may sum `axial_forward_m2.at(mach) + skin_m2.at(mach)·Cf` across parts for the assertions, using `flow::skin_friction` at Re 1e7): `three_tanks_have_the_drag_of_one_long_tank` (AERO-3's example: three cylinders r 0.625 × 1.875 m stacked vs one of 5.625 m: Σ axial forward at Mach 0.5, 1.0 and 2.0 within 2 %; Σ `skin_m2` at the same Mach numbers within 2 %; Σ crossflow within 2 %). `a_part_inside_a_fairing_changes_nothing` (AERO-3: a long cylinder r 1 and a small cylinder inside it, against the long cylinder alone: every coefficient of the long cylinder equal (`==`); the inner part's `body == BodyCoeffs::none()` and `shielded`). `a_symmetric_vessel_has_its_normal_force_points_on_its_plane_of_symmetry` (a cylinder with four box fins at 90°: Σ crossflow point and potential points have |x|, |z| < 1e-9 in the vessel frame). `a_slender_body_has_more_normal_force_per_frontal_area_than_a_stubby_one` (AERO-9: L/D 10 against L/D 2, same diameter: (potential + crossflow)/A_max larger). `a_part_with_no_shape_makes_no_body_force` (Review Focus 1: a vessel of a cylinder and a part with `shape: None`: that part's `body` and `alone` are `none()`, its id is in `unshaped`; the cylinder's coefficients equal those of the cylinder alone). `the_build_is_deterministic` (`build` twice: `==`). `alone_is_the_part_by_itself` (a two-part stack: part 2's `alone` equals part 2's `body` in a vessel of part 2 only).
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
  - `#[derive(Clone, Debug, PartialEq)] pub struct WingCoeffs { pub normal: V3, pub chord: V3, pub span: V3, pub area_m2: f64, pub mac_m: f64, pub aspect_ratio: f64, pub downwash_factor: f64, pub exposure: f64, pub lift_slope_per_rad: MachCurve, pub stall_angle_rad: MachCurve, pub wave_drag: MachCurve, pub induced_factor: MachCurve, pub k_le: MachCurve, pub ac_subsonic: V3, pub ac_supersonic: V3 }` (vectors in part axes; `chord` points forward toward the leading edge).
  - `pub fn half_wings(parts: &[AeroPart]) -> Vec<Vec<usize>>` — Decision 9 grouping (indices into `parts`, sorted; groups sorted by first index).
  - `pub fn wing_coeffs(vessel: &VesselShape, model_axis: V3, exposures: &[Exposure], alone_wetted: &[f64]) -> Vec<Option<WingCoeffs>>`. Per wing (FAR's wing model, study §5.A–§5.D, under Decision 0): area `S = span·(root+tip)/2`, `MAC = (2/3)·root·(1+λ+λ²)/(1+λ)`, AR per Decision 9 clamped to [0.25, 30]; lift slope subsonic Helmbold/DATCOM `2πA / (2 + √(A²(β² + tan²Λ_½) + 4))` with `β² = 1 − M²` frozen at 0.19 from Mach 0.9 (study §5.B.2); leading-edge sweep from the half-chord sweep with FAR's taper term `(2/AR_t)(1−λ)/(1+λ)`, `AR_t` half the full AR (audit row 18: FAR's, twice the textbook), whose `cos Λ_LE` feeds the Oswald factor, wave drag and `K_LE`; supersonic: FAR's leading-edge factor `k_le` (study §5.B.4, the subsonic- and supersonic-edge fits, β floored at √0.44) as a Mach curve, the shock-expansion itself being the evaluator's (Task 6, audit row 20); stall angle `1.6/CLα` below Mach 0.8, 60° above 1.4, linear between, on the current slope (audit row 23; lower for higher AR, AERO-11); wave drag `wave_drag` per study §5.D.2 exactly (DATCOM 4.1.5.1: zero below `M_dd = 0.8/√cos Λ_LE`, FAR's cubic to `0.025·cos^2.5 Λ_LE` at `M_pk = 1.1/√cos Λ_LE`, blended from `min(M_pk, 1.2)` to 1.4 into `0.009216/β`, or `0.009216/tan Λ_LE` for a subsonic leading edge: FAR's fixed 4.8 % thickness, audit row 19; `thickness_ratio` is not read) — the skin-friction part of the profile drag is the evaluator's (`2.2·Cf` on the MAC's Reynolds number, Task 6); induced factor `1/(π A e)` to Mach 0.8, `β/(π A e)` above 1.4, FAR's `s(M)` between (study §5.D.3); Oswald `e` per Mach knot from Nita–Scholz with `k_F = 0.974008` and `Cd0 = wave_drag(M) + 2.2·Cf(Re 10⁷, M)` (audit row 25); AC at the quarter MAC subsonic and half MAC supersonic at the MAC's spanwise station; downwash per Decision 10 (audit row 26: open until Task 13a); exposure per Decision 10.

- [ ] **Step 1: Write the failing tests.** `an_unswept_wing_has_the_lifting_line_slope` (AERO-10: half-wings of AR 6, 8, 12 (unswept, taper 1), Mach 0: `lift_slope.at(0)` within 5 % of `2πA/(A+2)`). `lift_slope_rises_toward_mach_1` (AERO-10: at(0.8) > at(0); supersonic lift falls beyond, tested on the evaluator in Task 6). `sweep_lowers_the_lift_slope` (AERO-10: 35° against 0° at Mach 0). `higher_aspect_ratio_stalls_earlier` (AERO-11: stall angle at Mach 0 of AR 10 < AR 3). `a_tail_behind_a_wing_gets_downwash_and_one_far_above_does_not` (AERO-12: tail in the wing's plane 5 m behind: factor < 0.8; the same tail 50 m above: > 0.99; a lone wing 1.0). `a_wing_inside_a_fairing_has_no_exposure` (AERO-3 with AERO-10: 0.0). `panels_joined_in_the_tree_make_one_half_wing` (two 2 m panels, one the other's child, coplanar: one group, AR = 2·4²/S; the same two at 90°: two groups). `oswald_factor_is_near_one_for_a_tapered_unswept_wing` (taper 0.45, AR 8, sweep 0: e_theo ≥ 0.98).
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
  - `pub struct Air { pub density_kg_m3: f64, pub speed_of_sound_m_s: f64, pub temperature_k: f64, pub adiabatic_index: f64 }`
  - `pub struct PartFlow { pub velocity: V3, pub angular_velocity: V3, pub exhaust: f64, pub chute: f64, pub alone: bool }` — velocity of the part through the air at its origin and its angular velocity, part axes; `exhaust` the part's engine thrust fraction (AERO-7), `chute` the canopy's drag share (Decision 14), `alone` use `alone` coefficients (Decision 11).
  - `#[derive(Clone, Debug, Default, PartialEq)] pub struct WingState { pub stall: f64 }` (hysteresis, study §5.C.2).
  - `pub struct AppliedForce { pub point: V3, pub force: V3 }` (N, part axes).
  - `pub fn evaluate_part(part: &PartModel, air: &Air, flow: &PartFlow, reynolds_length_m: f64, wing_state: &mut WingState, steady: bool) -> Vec<AppliedForce>` — the velocity at each force point is `velocity + ω × point`; `q = ½ρ|v|²`, Mach `|v|/a`, Re `ρ|v|L/μ(T_ref)` with `T_ref = flow::reference_temperature_k(T, M, γ)` (FAR's, audit row 2), `Kn* = M/(Re + M)`. Body (study §4.1–§4.2, FAR's arithmetic under Decision 0; fixed only where the audit says): with `c = v̂·axis`, `s = √(1−c²)`, lateral unit `n̂ = −(v̂ − c·axis)/s` (zero when s < 1e-9): friction `X_f = −q·Cf·skin_m2(M)·sign(c)·c²` with `(1 − Kn*)·X_f` along `axis` and `|Kn*·X_f|` against `v̂` (audit rows 1, 15); axial pressure `−q·P(M)·c²·sign(c)·axis` with P the forward or backward curve, plus base `−q·base(M)·(1 − exhaust)·c²·axis` when c > 0; potential `q·A_pot·2s|c|·cos(acos|c|/2)·f_N·n̂` at its point; crossflow `q·crossflow_m2·s²·Cdc(M·s, Re_c)·f_N·n̂` at its point, `Cdc` FAR's Mach curve times its Reynolds curve on `Re_c = (Re/L)·crossflow_diameter_m·s/f_N`, faded out between crossflow Mach 0.4 and 0.5 (audit row 12; both curves as the study tabulates them, linear between its points); `f_N = (1−k²)/F + k²F`, `k = n̂·flat_normal`; pitching moment `q·c·s·M_f(M)/f_N` about `axis × n̂` with `M_f` the forward or backward moment curve, pitch and yaw damping `−q·0.1·|4·c·s·M_f(M)|·ω_⊥`, roll damping `−q·Cf·curve(M)·roll_damping_m·ω_ax·|ω_ax|/max(|v|², 0.001)` about `axis` (audit row 14); the velocity at each force point is `velocity + ω × point` (audit row 13). Wing: `α = asin(clamp(−v̂·normal))`, lift direction `unit(normal − (normal·v̂)v̂)`; subsonic `CL_sub = CLα(M)·sinα·cosα`, supersonic `CL_sup = cos α·sign α·(2/(γ M_s²))·dp/p(M_s, α)·k_le(M)` with `M_s = max(M, 1.2)` and `dp/p` FAR's shock-expansion on a diamond of half-angle 0.05 rad (study §5.B.4: the weak oblique shock from the closed-form cubic, the max-deflection shock where it detaches, Prandtl–Meyer expansions; the inverse Prandtl–Meyer by 40 fixed Newton steps instead of FAR's table), blended by FAR's `s(M)` from 0.8 to 1.4; `CL = CL_blend·downwash·exposure·(1 − 0.769·stall)`, drag `(2.2·Cf(Re on mac_m, M) + wave_drag(M) + k_i(M)·CL²)·(1 + 3·stall)` floored by the flat-plate `Cd_max(M)·sin²α` (study §5.C.3, made continuous at Mach 1 by linear interpolation between 2.5 at 0.95 and its value at 1.05), at the AC blended by `smoothstep(0.8, 1.4, M)`; stall updates hysteresis (`steady`: the no-history rule of study §5.C.2). Canopy: `−q·Cd·area·chute·v̂` at its point. Zero force when `|v| < 0.1` or `ρ ≤ 0` (Decision 5).
  - `pub fn evaluate(model: &Model, air: &Air, velocity: V3, angular_velocity: V3, com: V3, exhaust: &BTreeMap<u32, f64>, chutes: &BTreeMap<u32, f64>, states: &mut BTreeMap<u32, WingState>, steady: bool) -> (V3, V3)` — rigid vessel in the vessel frame (root axes): each part's flow from the vessel's motion and its pose; returns total force and moment about `com`, in the vessel frame. Used by the editor, the scripted client and stability.
  - `PartModel::to_flat(&self) -> Vec<f64>` and `PartModel::from_flat(&[f64]) -> Option<PartModel>` — the order: id; for `body` then `alone`: axis(3), flat_normal(3), flatness, reference_length, skin(25), axial_forward(25), axial_backward(25), base(25), axial_point(3), potential_forward, its point(3), potential_backward, its point(3), crossflow, its point(3), crossflow_diameter, moment_forward(25), moment_backward(25), roll_damping; a flag 0/1 then the wing (normal 3, chord 3, span 3, area, mac, aspect_ratio, downwash, exposure, five curves of 25 (lift slope, stall angle, wave drag, induced factor, k_le), ac_subsonic 3, ac_supersonic 3); a flag then the canopy (area, cd, point 3); exposed_faces(6), wetted, shielded 0/1.
  - `cases::write() -> String` and the file format, one case per line: `case <name> <flat part…> | <ρ a T γ> | <v 3> <ω 3> <exhaust> <chute> <alone> <L> <stall_before> <steady> | <n> (<point 3> <force 3>)×n <stall_after>`, all numbers in Rust's shortest round-trip `{:?}` form. Cases: a cylinder, a cylinder with a base, a fin at α −10..100° in 10° steps, a stalled fin coming back, a canopy, still air, vacuum, at Mach 0.3, 0.95, 1.0, 1.05, 2, 8, 30; about 60 cases.
- Test file `tests/cases.rs`: `the_checked_in_cases_are_current` (fails, printing the command to regenerate, if `cases::write()` differs from the file; regenerate with `NOVA_AERO_WRITE_CASES=1 cargo test -p nova-aero --test cases`).

- [ ] **Step 1: Write the failing tests** (in `eval.rs`): `lift_is_proportional_to_dynamic_pressure` (AERO-10's example: a wing of 10 m² at 4°: lift at q 10 kPa is twice that at 5 kPa, same Mach and Re, to 1e-12). `still_air_and_vacuum_give_zero_force_and_no_nan` (Review Focus 2). `forces_are_continuous_through_alpha_0_90_180` (Review Focus 3: a cylinder and a fin, α stepped by 0.01° across 0°, 90°, 180°, and β ±90°: every component finite, no jump larger than 1 % of the force's magnitude at 1° away). `coefficients_are_continuous_across_mach_1` (step 0.001 across Mach 1: relative change < 1 %). `supersonic_wing_lift_falls_beyond_mach_1_4` (AERO-10: a fin at 4°, lift coefficient at Mach 2 below that at Mach 1.4; the diamond's `dp/p` at α 0 is 0). `the_shock_expansion_never_gives_nan` (Mach 1.2 to 30, α −90° to 90° by 1°: finite). `stall_is_continuous_on_entry_and_recovers_only_below_by_a_margin` (AERO-11: rising α: CL continuous across α_stall to 1e-3 of CL_max; falling α: still stalled at α_stall − 1°, recovered at α_stall − 2.4°). `a_symmetric_vessel_makes_no_side_force_or_roll_at_zero_sideslip` (cylinder with four fins, any α in 0..60°: side force and rolling moment < 1e-9 of |F|). `a_firing_engine_halves_nothing_but_lowers_base_drag` (AERO-7: drag with exhaust 1 < with exhaust 0; the difference equals the base term). `canopy_drag_is_q_times_area_times_cd_times_share` (AERO-16: exact). `a_part_flown_alone_uses_its_alone_coefficients`. `flat_round_trips` (`from_flat(to_flat(p)) == p` for every case's part). `the_evaluator_uses_only_std` (Decision 1: the sources of `eval.rs`, `flow.rs`, `curve.rs` and `model.rs`, read with `include_str!`, have no `use` or path of a crate other than `std`, `core`, `crate`, `super`).
- [ ] **Step 2: Run.** `cargo test -p nova-aero` → FAIL.
- [ ] **Step 3: Implement** `eval.rs` and `cases.rs`; generate `tests/cases.txt` with the env var.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS (including `the_checked_in_cases_are_current`).
- [ ] **Step 5: Commit.** `feat(aero): the evaluator, wing stall hysteresis, and the shared cases`.

### Task 7: Static stability analysis

**Files:**
- Create: `server/nova-aero/src/stability.rs`
- Modify: `server/nova-aero/Cargo.toml` (`nalgebra`, Decision 17)

**Interfaces:**
- Consumes: `Model`, `evaluate`, `Air`.
- Produces:
  - `pub struct Condition { pub mach: f64, pub alpha_deg: f64, pub air: Air, pub gravity_m_s2: f64 }`
  - `pub struct MassPoint { pub part: u32, pub mass_kg: f64, pub position: V3 }` (vessel frame)
  - `pub struct StageMasses { pub stage: u32, pub start: Vec<MassPoint>, pub end: Vec<MassPoint> }`
  - `pub struct Reference { pub area_m2: f64, pub chord_m: f64, pub span_m: f64 }` — Σ wing areas, their area-weighted MAC, twice the largest half-wing span; with no wings the largest section area, the length, the length.
  - `pub struct Derivatives` with one `pub f64` field each: `cl_alpha, cd_alpha, cm_alpha, cy_beta, croll_beta, cn_beta, cm_q, croll_p, cn_r` (per radian; rates non-dimensional `q̂ = qc/2V`, `p̂ = pb/2V`, `r̂ = rb/2V`; central differences of ±1° and ±0.01 rad in the non-dimensional rate).
  - `pub struct StageMargin { pub stage: u32, pub com_start_m: f64, pub com_end_m: f64, pub cop_m: f64, pub margin_start: f64, pub margin_end: f64 }` (distances from the nose along the axis; margin = (cop − com)/L, positive is stable, AERO-14).
  - `pub struct Mode { pub name: &'static str, pub real: f64, pub imag: f64 }`
  - `pub struct Analysis { pub lift_n: f64, pub drag_n: f64, pub lift_over_drag: f64, pub drag_area_vs_mach: Vec<(f64, f64)>, pub area: Vec<(f64, f64)>, pub stall_angle_deg: Option<f64>, pub margins: Vec<StageMargin>, pub derivatives: Derivatives, pub modes: Vec<Mode>, pub reference: Reference }`
  - `pub fn analyse(model: &Model, stages: &[StageMasses], condition: &Condition) -> Analysis` — lift and drag at the condition with the first stage's start masses' CoM, steady stall; drag area at α 0 for each `MACH_KNOTS` entry; CoP at the condition's Mach as `x_cop = −(dM/dα)/(dN/dα)` about the nose at α = 0 (±1°); stall angle: the α of greatest lift on a sweep 0..90° by 0.5° (None if lift still rises at 90°); modes from the linear longitudinal `[w, u, q, θ]` and lateral `[v, p, r, φ]` matrices built textbook-style from the derivatives, point-mass inertia from the first stage's start masses, `u0 = M·a`; eigenvalues per Decision 17; names "short period", "phugoid" (the two complex pairs of the longitudinal set, faster first), "dutch roll" (the lateral complex pair), "roll" and "spiral" (the lateral reals, larger magnitude first); otherwise "longitudinal"/"lateral".

- [ ] **Step 1: Write the failing tests.** `fins_at_the_tail_are_stable_and_at_the_nose_unstable` (AERO-14: a cylinder 6 m with four fins at its tail: every margin > 0 and `cm_alpha < 0`; the fins at its nose: margins < 0). `the_margin_moves_with_the_centre_of_mass` (AERO-14: a stage whose end CoM is further back than its start: `margin_end < margin_start`). `stall_angle_is_lower_for_a_higher_aspect_ratio_wing` (AERO-11 with AERO-19). `eigenvalues_of_known_matrices` (Decision 17: a diagonal 4×4 and a rotation-like block with ±2i: found to 1e-9; a matrix with a NaN gives no modes and no panic). `a_stable_rocket_has_damped_modes` (the tail-finned cylinder: every mode's real part < 0). `analysis_is_deterministic`.
- [ ] **Step 2: Run.** `cargo test -p nova-aero stability` → FAIL.
- [ ] **Step 3: Implement.** Add `nalgebra` to `server/nova-aero/Cargo.toml` as Decision 17 gives it; use it in `stability.rs` only.
- [ ] **Step 4: Run.** `cargo test -p nova-aero` → PASS; `just test` → PASS; `cargo tree -p nova-aero -e normal` shows `nalgebra` and no `rayon`.
- [ ] **Step 5: Commit.** `feat(aero): static stability analysis: centre of pressure, margins, derivatives, modes`.

### Task 8: `[wing]`, `[parachute]` and `[aero]` in the definitions

**Files:**
- Modify: `server/nova-server/src/defs.rs` (the format's documentation at the top, the reader, `UNUSED_ATTRIBUTES`), `server/nova-server/src/catalog.rs` (`PartDef` fields, fixture file lists), `specs/part-data.md` (§9.1 gains the three tables; §9.2 loses them)
- Create: fixture parts `fixtureNoseCone`, `fixtureFin`, `fixtureChute`: PART configs `server/nova-server/fixtures/GameData/NovaFixture/Parts/<name>.cfg` (copy the shape of an existing fixture cfg) and definitions `server/nova-server/fixtures/GameData/Nova/Data/Parts/<name>.toml`
- Test: `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Produces (in `catalog.rs`):
  - `pub struct WingDef { pub span_m: f64, pub root_chord_m: f64, pub tip_chord_m: f64, pub sweep_deg: f64, pub incidence_deg: f64, pub root_offset_m: [f64; 3] }` (`thickness_ratio` is an unused attribute, kept in `PartDef::unused`)
  - `pub struct ParachuteDef { pub min_pressure_atm: f64, pub deploy_altitude_m: f64, pub canopy_area_m2: f64, pub drag_coefficient: f64, pub semi_deployed_fraction: f64, pub deploy_s: f64, pub max_deploy_q_pa: Option<f64>, pub semi_animation: String, pub full_animation: String, pub canopy_transform: String }`
  - `PartDef.wing: Option<WingDef>`, `PartDef.parachute: Option<ParachuteDef>`.
- The format (document in `defs.rs` exactly so):
  ```toml
  [wing]                      # a lifting panel (specs/design/aero.md AERO-10..12)
  span_m = 4                  # root to tip, along the part's -X
  root_chord_m = 2
  tip_chord_m = 1
  sweep_deg = 25              # of the quarter-chord line
  incidence_deg = 0           # optional
  thickness_ratio = 0.08      # unused: the wing model uses a fixed 4.8 % section
  root_offset_m = [0, 0, 0]   # optional: the root chord's middle, part axes
  max_load_pa = 20000         # unused: load per area it breaks at (AERO-17)
  [wing.control]              # unused: a control surface (AERO-13)
  chord_fraction = 0.3
  range_deg = 15
  flap_positions_deg = []
  spoiler = false

  [parachute]                 # AERO-16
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

  [aero]                      # unused: any part's strength (AERO-17)
  max_force_n = 200000
  ```
  Checks: every length, area and coefficient finite and > 0 (incidence and sweep may be 0 or negative; sweep in (−80, 80)); `semi_deployed_fraction` in (0, 1]; unknown keys refused with file, line and column like every other table. `UNUSED_ATTRIBUTES` gains `"wing.thickness_ratio"`, `"wing.max_load_pa"`, `"wing.control"`, `"parachute.max_deploy_q_pa"`, `"aero.max_force_n"`.
- Fixture values (test data, not design): `fixtureNoseCone` (`dry_mass_kg = 50`), `fixtureFin` (`dry_mass_kg = 20`, `[wing] span_m = 1, root_chord_m = 1, tip_chord_m = 0.5, sweep_deg = 30, thickness_ratio = 0.06`), `fixtureChute` (`dry_mass_kg = 100`, the `[parachute]` above without the animations).

- [ ] **Step 1: Write the failing tests** in `tests/definitions.rs`: `wing_parachute_and_aero_tables_read_strictly` (the example above reads into the typed fields; each of: a negative `span_m`, `semi_deployed_fraction = 0`, an unknown key `wingspan_m`, is refused naming file, line and column). `unused_aero_attributes_are_kept` (`thickness_ratio`, `max_load_pa`, `[wing.control]`, `max_deploy_q_pa`, `max_force_n` appear in `PartDef::unused` by path). `the_fixture_catalogue_has_the_aero_fixture_parts`.
- [ ] **Step 2: Run.** `cargo test -p nova-server --test definitions` → FAIL.
- [ ] **Step 3: Implement**, add the fixture parts to the lists in `catalog.rs`, update `specs/part-data.md` (move `[wing]`, `[parachute]`, `[aero]` into §9.1 as above; remove them from §9.2's proposal; §11 question 17 stays answered).
- [ ] **Step 4: Run.** `just server-test` → PASS. Fix tests that count fixture parts only where they hard-code a number (they should count dynamically since `db3eebc`).
- [ ] **Step 5: Commit.** `feat(defs): [wing], [parachute] and [aero] tables; aero fixture parts`.

### Task 9: Part meshes on the server: the mesh library, the assembly from configs, the catalogue

No protocol change: this is the path with no KSP (Decision 2), and the library Task 10 resolves KSP's reports through.

**Files:**
- Create: `server/nova-server/src/meshes.rs`, `server/nova-server/fixtures/make_models.py`, `server/nova-server/fixtures/GameData/NovaFixture/Models/<part>.mu` (one per fixture part, seventeen with Task 8's three; written by the script, checked in), `server/nova-server/tests/meshes.rs`
- Modify: `server/nova-server/Cargo.toml` (`nova-aero = { path = "../nova-aero" }`, `ksp-mu = { path = "../ksp-mu" }`), `server/nova-server/src/lib.rs`, `server/nova-server/src/catalog.rs` (`PartDef.shapes`; `from_dirs` assembles; the compiled-in fixture models as `include_bytes!` beside the configs' `include_str!`; `set_part_meshes`), every fixture `PART` config under `fixtures/GameData/NovaFixture/Parts/` (a `MODEL` node naming its model and `rescaleFactor = 1`), `server/nova-server/src/shape.rs` (`aero_mesh`)

**Interfaces:**
- Consumes: `ksp_mu::{read, Model, Object, ColliderShape}` (Task 3a); `nova_aero::geometry::{PartShape, Affine, box_mesh, sphere_mesh, capsule_mesh, MAX_*}` (Task 3b); `ksp_cfg::Node`.
- Produces (in `meshes.rs`):
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub enum ShapeKey { Fixed, Folded, Extended }
  #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)] pub enum MeshKind { Renderer, Skinned, MeshCollider, BoxCollider, SphereCollider, CapsuleCollider }
  #[derive(Clone, Debug, PartialEq)] pub enum MeshSource {
      File { model: String, path: Vec<u32>, component: u32 },   // GameData URL without ".mu"; child indices; n-th component of the kind
      Triangles(nova_aero::PartShape),                          // already in the part's axes
  }
  #[derive(Clone, Debug, PartialEq)] pub struct Placement {
      pub kind: MeshKind, pub source: MeshSource,
      pub to_part: nova_aero::Affine,     // mesh space → part axes; IDENTITY for Triangles
      pub layer: i32, pub trigger: bool,
      pub object: String,                 // the object's name, for messages
  }
  #[derive(Clone, Debug, PartialEq)] pub struct Resolved { pub kind: MeshKind, pub layer: i32, pub trigger: bool, pub shape: nova_aero::PartShape }   // part axes
  pub struct MeshLibrary { /* gamedata root or the compiled-in fixture models; cache: BTreeMap<String, Result<Arc<ksp_mu::Model>, String>> */ }
  impl MeshLibrary {
      pub fn new(gamedata: Option<&Path>) -> MeshLibrary;          // None: the compiled-in fixture models only
      /// `<gamedata>/<url>.mu`, parsed once. Refuses a URL that is empty, absolute, holds `..`, `\` or NUL, or leaves GameData once joined.
      pub fn model(&mut self, url: &str) -> Result<Arc<ksp_mu::Model>, String>;
      /// The placement's triangles in the part's axes (Decision 19's checks; box, sphere and capsule colliders tessellated).
      pub fn resolve(&mut self, p: &Placement) -> Result<Resolved, String>;
  }
  /// How KSP builds the part's model from its PART config, FIXED state (Decision 2).
  pub fn assemble_from_config(part: &ksp_cfg::Node, config_dir_url: &str, dir_models: &[String], library: &mut MeshLibrary) -> (Vec<Placement>, Vec<String>);   // placements, warnings
  /// FAR's choice of colliders or renderers (Decision 2); the union of the chosen meshes' triangles.
  pub fn choose(meshes: &[Resolved]) -> nova_aero::PartShape;
  ```
- The assembly (mirrors `PartLoader.CompileModel`, `PartLoader.ParsePart` and `Install.TakeOver`; cite the lines in comments):
  - `scaleFactor` = `rescaleFactor`, default 1.25. A `model` object under the part with uniform scale `scaleFactor`.
  - With `MODEL` nodes, each in order: the `.mu` at `model`; its root object goes under the object `parent` names (Unity's `Transform.Find` from the `model` object: `/`-separated names, child by child), else under `model`; its local transform is `position` (default 0), `rotation` = Unity's `Quaternion.Euler(x, y, z)` of the given degrees (about Z, then X, then Y: `q = q_y·q_x·q_z`), `scale` (default 1); the file's own root transform is not used (`NestToParent` resets it). A `model` the library cannot read is a warning naming the part, and is left out.
  - With none: the model in the config's own directory. KSP takes the first `GameDatabase` loaded from it, which depends on the file system's order; the server takes the only `.mu` there, or the first by byte order of name and a warning naming the part. At the origin, identity rotation, scale `scaleFactor`. (`mesh =` is ignored by KSP 1.12, `PartLoader.cs` ~2120, and here.)
  - The base variant (`MODULE { name = ModulePartVariants }`: the `VARIANT` named by `baseVariant`, else the first): each `GAMEOBJECTS` `name = true|false` sets the active state of the first object of that name (depth-first, file order, from `model`, as `PartVariant.FindChild`). `MODULE { name = ModuleJettison }`: every object named in `jettisonName` (comma list) inactive (`Install.TakeOver` takes every shroud off). An inactive object leaves out itself and everything below it.
  - Each kept object gives: a `MeshFilter` with a renderer → `Renderer`; a `MeshFilter` without one → nothing (FAR's `ignoreIfNoRenderer`); a skinned renderer → `Skinned` (its mesh at the object, the bind pose taken as the rest pose); each collider but a wheel → its kind, `component` its index among the object's colliders of that kind. `to_part` = the chain of local transforms from the part down to the object.
- `choose`: Decision 2's rule on the resolved bounds; triggers and layer-1 objects out as it says.
- Catalogue: `PartDef.shapes: BTreeMap<ShapeKey, Arc<nova_aero::PartShape>>` (empty: the part has no shape); `Catalog::from_dirs` builds every defined part's `Fixed` shape from its config through one `MeshLibrary` on `--gamedata` (warnings into the catalogue's warnings); with no `--gamedata` the fixture configs and fixture models. `pub fn set_part_meshes(&mut self, name: &str, key: ShapeKey, meshes: &[Resolved]) -> bool` (Task 10: what KSP reported replaces the config's; `false` for a part not defined). `pub fn shape(&self, name: &str, key: ShapeKey) -> Option<&Arc<PartShape>>`: the key's, else `Fixed`'s.
- `shape::aero_mesh(shape: &ShapeDef, dims: &BTreeMap<String, f64>) -> nova_aero::PartShape` (the arguments as `shape::nodes` takes them): the Payload's cylinder and tapers as closed frusta, the Adapter's ring as a short closed tube, 48 segments, in part axes; a procedural part's catalogue shape is never used.
- Fixture models (`make_models.py`, run with `uv run --project parts python server/nova-server/fixtures/make_models.py`; header: test data, not measured): for each fixture part a closed mesh with a `MeshRenderer` and one `BoxCollider2` or `MeshCollider2` shaped like it, sized so that the parts sit where `crafts.rs` places them (tanks and engines as cylinders and frusta of their stack's radius; the probe core a short cylinder; the decoupler a thin disc; the solar panel and radiator a thin box with their panel; Task 8's nose cone a cone on a short cylinder, fin a closed 0.06-thick tapered plate as its `[wing]` says, chute a short cylinder). The Python writes nothing else into the tree.

- [ ] **Step 1: Write the failing tests** in `tests/meshes.rs`: `a_model_node_places_its_model` (a config written in the test with two `MODEL` nodes, one with `position`, `rotation = 0, 90, 0`, `scale = 2, 1, 1` and `parent`, and `rescaleFactor = 2`, over the fixture models: every vertex where the rule above puts it, to 1e-6). `the_model_in_the_directory_is_used_without_model_nodes` (and the warning with two). `the_base_variant_and_shrouds_are_applied` (a config with a `ModulePartVariants` whose base variant turns one object off and a `ModuleJettison` naming another: neither is in the assembly). `far_s_rule_chooses_colliders_that_cover_the_renderers_and_renderers_otherwise` (Decision 2: a box collider covering a cylinder renderer → colliders; a collider a third of its height → renderers; a trigger collider is not counted). `urls_cannot_leave_gamedata` (Review Focus 4: `../x`, `/etc/passwd`, `a\b`, `a\0b`: `Err`, no file read). `every_fixture_part_has_a_shape` (the compiled-in catalogue: every fixture part's `Fixed` shape is not empty and its bounds touch its attach nodes within 1 cm). With a stock install (as `ksp-cfg`'s tests find it; skipped without): `every_defined_stock_part_assembles` (every part with a definition in `data/Parts/Stock` gets a non-empty shape; prints the largest part's triangle count, which must be ≤ `MAX_TRIANGLES_PER_PART / 2`, Decision 19); `the_slice_parts_have_their_size` (`fuelTank`'s shape spans ±0.625 m in x and z within 2 %).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement**, write `make_models.py` and run it; add the models and `MODEL` nodes; list the models in `catalog.rs`'s compiled-in files.
- [ ] **Step 4: Run.** `just server-test` → PASS; `KSP_GAMEDATA=/home/alx/dev/nova/game/GameData cargo test -p nova-server --test meshes -- --nocapture` → PASS with the stock checks run. `just server-dev-stock` starts (its `--gamedata` is the hand-written `stock-shaped` configs, which have no models: the slice's parts have no shape there, a warning each, and the game goes on; Review Focus 1).
- [ ] **Step 5: Commit.** `feat(server): part meshes from KSP's model files, assembled from the PART config when no KSP has reported`.

### Task 10: Part meshes on the protocol

**Files:**
- Modify: `proto/nova_control.proto` (bump `PROTOCOL_VERSION_CURRENT` to 19), `server/nova-server/src/net.rs` (resolve file references before the core, Decision 20), `server/nova-server/src/core.rs` (`op_report_install` asks for meshes; `op_report_part_geometry` takes them; `SendMeshes`), `server/nova-server/src/meshes.rs` (`from_proto`, `resolve_report`)
- Test: `server/nova-server/tests/core.rs`, `server/nova-server/tests/meshes.rs`

**Interfaces:**
- Proto (control channel):
  ```proto
  enum ShapeState { SHAPE_STATE_UNSPECIFIED = 0; SHAPE_STATE_FIXED = 1; SHAPE_STATE_FOLDED = 2; SHAPE_STATE_EXTENDED = 3; }
  message ShapeRequest {
    // Report the part's mesh assembly (PartMeshes). If set, at both ends of
    // this animation (FOLDED at its start, EXTENDED at its end); else FIXED.
    string deploy_animation = 1;
  }
  // SimulatedPart gains:  ShapeRequest shape = 8;   // 6 at first; 8 since main's rcs_transform = 6, gimbal_transform = 7
  enum MeshKind { MESH_KIND_UNSPECIFIED = 0; MESH_KIND_RENDERER = 1; MESH_KIND_SKINNED = 2; MESH_KIND_MESH_COLLIDER = 3; MESH_KIND_BOX_COLLIDER = 4; MESH_KIND_SPHERE_COLLIDER = 5; MESH_KIND_CAPSULE_COLLIDER = 6; }
  message MeshPlacement {
    MeshKind kind = 1;
    string model = 2;            // GameDatabase URL of the .mu (relative to GameData, no extension); empty with `triangles`
    repeated uint32 path = 3;    // child indices from the model's root object, file order
    uint32 component = 4;        // its index among the object's components of `kind`
    repeated double to_part = 5; // 12: rows of the 3x4 affine map from the mesh's space to the part's axes; empty with `triangles`
    MeshTriangles triangles = 6; // a mesh with no file (run-time, or skinned and baked in the state's pose): in the part's axes
    int32 layer = 7;
    bool trigger = 8;
    string object = 9;           // the object's name, for messages
  }
  message MeshTriangles { repeated float vertices = 1; repeated uint32 indices = 2; }   // x,y,z triples; three indices a triangle
  message PartMeshes {
    string name = 1;             // AvailablePart.name
    string variant = 2;          // the base variant's name; empty for none
    ShapeState state = 3;
    repeated MeshPlacement meshes = 4;   // every active mesh and collider, renderers and colliders alike (the server chooses, Decision 2)
  }
  // ReportPartGeometry gains: repeated PartMeshes meshes = 2;
  // ServerToClient gains:     SendMeshes send_meshes = 24;
  message SendMeshes { repeated MeshWanted wanted = 1; }
  message MeshWanted { string part = 1; ShapeState state = 2; uint32 mesh = 3; }   // `mesh`: index into that PartMeshes' meshes
  ```
  Document in the proto: a report may come in several `ReportPartGeometry` messages, each replacing what was said before for the part and state it names; the limits of Decision 19 (from `nova_aero::geometry`); that the server reads the files itself and asks with `SendMeshes` for the meshes it could not read, which the client answers with a `ReportPartGeometry` whose placements carry `triangles` (the whole `PartMeshes` again, those placements with triangles).
- `meshes::from_proto(p: &cp::PartMeshes) -> Result<(ShapeKey, Vec<Placement>), String>` — checks Decision 19 (counts, finite values, matrix validity, indices); the message names the part's title.
- `meshes::resolve_report(library: &mut MeshLibrary, report: &mut cp::ReportPartGeometry)` — in `net.rs`, before the core: every file placement it can resolve becomes a `triangles` placement in the part's axes (the core sees only triangles); one it cannot stays a file reference.
- In the core: `op_report_install`'s `InstallCheck` gives every simulated part a `ShapeRequest` (the solar panel's, antenna's or radiator's deploy animation where it has one); `op_report_part_geometry` takes `meshes`: a `PartMeshes` with any placement still a file reference keeps the catalogue's shape for that part and state and the core sends one `SendMeshes` per report for all of them; otherwise `choose` and `Catalog::set_part_meshes`. A refused `PartMeshes` refuses the command (`INVALID_ARGUMENT`) with the catalogue unchanged.

- [ ] **Step 1: Write the failing tests.** In `tests/core.rs`: `install_check_asks_for_every_simulated_part_s_meshes` (each `SimulatedPart` has `shape`; the solar fixture's names its deploy animation). `reported_meshes_replace_the_config_s` (a report for `boosterTank` of a box: the catalogue's shape is that box). `meshes_the_server_cannot_read_are_asked_for` (a placement naming a model the library lacks: a `SendMeshes` naming that part, state and index; answered with triangles, the shape is taken). `report_part_geometry_refuses_bad_meshes` (Review Focus 4: NaN, a vertex of 1e6, a `to_part` of 11 numbers or determinant 0, an index out of range, `MAX_TRIANGLES_PER_PART + 1` triangles, `MAX_MESHES_PER_PART + 1` placements: `INVALID_ARGUMENT`, a message naming the part's title, the catalogue unchanged, no panic). In `tests/meshes.rs`: `resolve_report_turns_files_into_triangles` (a report naming a fixture model and path: after `resolve_report` the placement has triangles equal to `resolve` of it; a URL with `..` stays a reference and is never read).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.** `net.rs` holds one `MeshLibrary` on the server's `--gamedata` for the process.
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS (the client ignores the new fields until Task 10a).
- [ ] **Step 5: Commit.** `feat(protocol): KSP reports each part's mesh assembly; the server reads the meshes and asks for those it cannot`.

### Task 10a: KSP reports the mesh assembly

**Files:**
- Create: `plugins/Nova.Client/Aero/PartMeshes.cs`
- Modify: `plugins/Nova.Client/Nova.Client.csproj` (if it lists files), `plugins/Nova.Client/Install.cs` (report in `TakeOver`, after the base variant is applied and the shrouds are off, before the modules come off), `plugins/Nova.Client/NovaClient.cs` (send `meshes` in `ReportPartGeometry` messages under 8 MiB each; answer `SendMeshes`), `plugins/Nova.Client/TestHooks.cs` (op `part_meshes`: the report as sent, for the harness), `tools/ksp-harness/src/nova.rs` (a check in `nova-launch`)

**Interfaces:**
- Consumes: Task 10's proto; `meshes::assemble_from_config`, `MeshLibrary` (the harness links `nova-server`).
- `PartMeshes.Index()` — once per KSP session: for every model in `GameDatabase.Instance.databaseModel` (each `GameObject` named by its URL), walk its objects in sibling order and map each `MeshFilter.sharedMesh`, `SkinnedMeshRenderer.sharedMesh` and `MeshCollider.sharedMesh` to `(url, path of child indices, component index)`; box, sphere and capsule colliders by `(url, path, index)` through their transform. A prefab's clone shares these `Mesh` objects (`Object.Instantiate` keeps `sharedMesh`), so a prefab mesh is found by identity.
- `PartMeshes.Report(Part prefab, string deployAnimation) -> List<P.PartMeshes>` — for the prefab as it is (base variant applied, shrouds off): every enabled `MeshFilter` with a `MeshRenderer`, `SkinnedMeshRenderer` and `Collider` (mesh, box, sphere, capsule; wheels left out) whose object is active in the hierarchy (a prefab is inactive: test `activeSelf` up to the part, as `Install.Bounds` does), each with `kind`, the index's `(model, path, component)`, `to_part = prefab.transform.worldToLocalMatrix * t.localToWorldMatrix` (12 numbers, rows), `layer`, `trigger`, `object`. A mesh not in the index (made at run time) is sent as `triangles` in the part's axes; a skinned mesh is always sent as `triangles` from `SkinnedMeshRenderer.BakeMesh` in the state's pose, transformed by the renderer's position and rotation only (baking applies scale: study §1.1.5). A box collider with no file is sent as its 12 triangles; a sphere or capsule collider with no file is left out and logged. With `deployAnimation`: the clip (resolved as `Install.ResolveDeployClip` does) is sampled with `AnimationClip.SampleAnimation(animation.gameObject, 0)` for `FOLDED` and `(…, clip.length)` for `EXTENDED`, each reported, then sampled at 0 again; if sampling an inactive prefab moves nothing (check a transform the clip animates), do it on a temporary `Instantiate` of the prefab, destroyed after.
- `SendMeshes`: for each wanted mesh, the same report with that placement's `triangles` filled from the prefab's mesh (`Mesh.vertices`, `Mesh.triangles` of every submesh), transformed to the part's axes.

- [ ] **Step 1: Write the failing check.** In `nova-launch` (`tools/ksp-harness/src/nova.rs`), beside the attach nodes' check: `the server's assembly from configs agrees with KSP's report for the slice's parts` — for each of the seven parts, the hook's `FIXED` report against `meshes::assemble_from_config` on the clone's GameData: the same placements by `(kind, model, path, component)` (a skinned or run-time mesh compared by its resolved triangles to 1e-4 m instead), `to_part` equal to 1e-5, and `choose` of both resolved giving shapes whose vertices agree to 1e-4 m. Also that the server's catalogue after the report holds a non-empty shape for each (through the debug channel's `inspect` or the core's status).
- [ ] **Step 2: Implement** `PartMeshes.cs`, the install change, the `SendMeshes` answer, the hook and the check.
- [ ] **Step 3: Build.** `just client-build` → PASS.
- [ ] **Step 4: Run.** `just harness-nova nova-launch` → PASS; `just harness-nova-full` → PASS (every defined stock part reported; the server's log has no refused mesh). Where the check finds a difference, it is a rule of Task 9's assembly that does not match KSP's: fix the rule (it mirrors KSP), never the check.
- [ ] **Step 5: Commit.** `feat(client): report each part's mesh assembly; meshes with no file as triangles`.

### Task 11: Atmospheres in Nova's data

Decision 21: each body's air is Nova's design data, in `data/Bodies`, read by the server like every other definition; KSP no longer reports any of it. Stock's atmospheres are the design, transcribed once by hand from a running KSP (stock's curves live in the game's compiled scene assets, not in any config file: `CelestialBody.atmospherePressureCurve` and `atmosphereTemperatureCurve` are serialised `FloatCurve`s with no `.cfg` behind them).

**Files:**
- Create: `data/Bodies/Kerbin.toml`, `data/Bodies/Eve.toml`, `data/Bodies/Duna.toml`, `data/Bodies/Jool.toml`, `data/Bodies/Laythe.toml` (and one for every other stock body the dump in Step 1 shows with `atmosphere == true`, by its `bodyName`), `server/nova-server/fixtures/GameData/Nova/Data/Bodies/Kerbin.toml` (the fixture's: a copy of `data/Bodies/Kerbin.toml`, kept equal by a test)
- Modify: `server/nova-sim/src/atmosphere.rs` (pressure in pascals, the gas, density, speed of sound, no air above the top or at no altitude; the Hermite step written with explicit products for the C# port), `server/nova-sim/src/fixtures.rs` (`kerbin_atmosphere()` becomes stock's Kerbin, transcribed as Rust; the module doc's "simplified linear approximations" goes), `server/nova-sim/tests/scenario.rs` (still 1 atm at sea level), `server/nova-server/src/defs.rs` (a fifth kind of file, `body = "..."`, documented in the module doc, read strictly), `server/nova-server/src/catalog.rs` (`Catalog::atmospheres`, `with_air`, the fixture file in `FIXTURE_DEFINITIONS`, the module doc's source table: "Atmospheres | Nova's definition files"; `bodies_from_proto` no longer reads an atmosphere), `server/nova-server/src/core.rs` (air attached to the fixture table at start and to KSP's table on an accepted `ReportInstall`; body warnings in `InstallCheck.warnings`), `server/nova-server/src/world.rs` and `save.rs` (`Vessel.static_pressure_kpa` removed: it was KSP's air and nothing read it), `proto/nova_control.proto` (`BodyDef.atmosphere_depth` and `VesselInput.static_pressure_kpa` removed; bump to 20), `plugins/Nova.Client/Install.cs` (`Bodies`: no `AtmosphereDepth`), `plugins/Nova.Client/FrameExchange.cs` (no `StaticPressureKpa`), `plugins/Nova.Client/TestHooks.cs` (op `bodies`: `atmosphere_depth` replaced by `air`, KSP's own figures at fixed altitudes, for the harness's check), `tools/scripted-client/src/client.rs` (no `static_pressure_kpa`), `tools/ksp-harness/src/nova_fleet.rs` (`ephemeris_of` without `atmosphere_depth`; `nova-ephemeris` compares the air)
- Test: `server/nova-sim/src/atmosphere.rs` unit tests, `server/nova-server/tests/definitions.rs`, `server/nova-server/tests/core.rs`

**The format** (written into `defs.rs`'s module doc as its own section, "# Bodies: `body = "<KSP body name>"`", in the style of the others; the doc's "four things" becomes five):

```toml
body = "Kerbin"                 # the body as KSP names it (CelestialBody.bodyName)

[atmosphere]
depth_m = 70000                 # the top, above the body's radius: no air at or above it
molar_mass_kg_per_mol = 0.0289644
adiabatic_index = 1.4           # the gas's ratio of specific heats, cp/cv
# Curves against altitude above the body's radius, as KSP's FloatCurve keys:
# between two keys the cubic Hermite through both values, with the left
# key's out-tangent and the right key's in-tangent (Unity's AnimationCurve);
# below the first key the first value, above the last the last.
pressure = [
  { altitude_m = 0, pa = 101325, in_pa_per_m = 0, out_pa_per_m = -11.954 },
  # ...
]
temperature = [
  { altitude_m = 0, k = 288.15, in_k_per_m = 0, out_k_per_m = -0.0065 },
  # ...
]
```

(The numbers above show the shape only; the files hold the dump's.) Pressure is in pascals: the dump's kilopascals with the decimal point moved three places, never multiplied in floating point. Read strictly, each failure a problem naming file, line and column: an unknown key; `body` empty or defined in two files; `[atmosphere]` missing (it is a body file's only table for now); `depth_m`, `molar_mass_kg_per_mol` not finite and > 0; `adiabatic_index` not finite and > 1; a curve with fewer than two keys, its first key not at altitude 0, altitudes not strictly increasing or above `depth_m`, any number not finite, a pressure below 0, a temperature at or below 0. A body file naming a body KSP's report does not have is a warning ("Bodies/Foo.toml: KSP has no body Foo"), as a definition of a part KSP did not load is; before a report the body table is the fixture's and a file naming none of its bodies is simply unused. A body KSP reports with no file has no air, for the server and every client: nothing reports that KSP thinks otherwise (no per-file consistency check, `CLAUDE.md`).

**Interfaces:**
- `nova_sim::atmosphere`:
  - `pub const GAS_CONSTANT: f64 = 8.31446261815324;` (J/(mol·K), CODATA; KSP's `PhysicsGlobals.IdealGasConstant` is 8.31447, 1.4e-6 away: within every tolerance below) and `pub const PA_PER_ATM: f64 = 101_325.0;`.
  - `FloatCurve::evaluate` as today, with `x.is_nan()` giving the first value, the segment index clamped into range (never a panic on keys out of order), and `(1.0 - t) * (1.0 - t)` for `powi(2)` (the C# port mirrors these operations one for one, Task 11a).
  - `pub struct Atmosphere { pub depth_m: f64, pub pressure_curve_pa: FloatCurve, pub temperature_curve_k: FloatCurve, pub molar_mass_kg_per_mol: f64, pub adiabatic_index: f64 }` (the field `pressure_curve_atm` goes: the curve is in pascals).
  - `pub fn pressure_pa(&self, altitude_m: f64) -> f64` (0 at or above `depth_m`, at a NaN altitude, and never below 0), `pub fn pressure_atm(&self, altitude_m) -> f64` (`pressure_pa / PA_PER_ATM`; `Ephemeris::pressure_atm` keeps its signature), `pub fn temperature_k(&self, altitude_m) -> f64` (0 at or above `depth_m` and at a NaN altitude, as KSP's `GetTemperature`), `pub fn density_kg_m3(&self, altitude_m) -> f64` (`p·M/(R·T)`, 0 unless p, T and M are all > 0), `pub fn speed_of_sound_m_s(&self, altitude_m) -> f64` (`√(γ·R·T/M)`, 0 where the density is 0). The air varies with altitude only: KSP's day, latitude and season offsets to temperature (`atmosphereTemperatureSunMultCurve`, `latitudeTemperatureBiasCurve` and the rest, `CelestialBody.GetFullTemperature`) are not part of Nova's air.
- `defs`: `pub struct BodyDef { pub name: String, pub atmosphere: nova_sim::Atmosphere, pub file: String }`, read by the same `read_dir`/`from_sources` path as parts and resources (the top-level key `body` tells the kind).
- `catalog`:
  - `impl Catalog { pub fn atmospheres(&self) -> &BTreeMap<String, nova_sim::Atmosphere> }` (by body name).
  - `pub fn with_air(bodies: &mut [nova_sim::Body], catalog: &Catalog) -> Vec<String>` — sets every body's `atmosphere` to the catalogue's for its name, or `None`; returns the warnings for body files naming no body in `bodies`.
  - `bodies_from_proto` gives every body `atmosphere: None` (the air is attached by `with_air`).
- `Core`: the fixture table at start and KSP's table from an accepted `ReportInstall` both go through `with_air`; its warnings join the catalogue's in `InstallCheck.warnings`. Nothing else about the air changes: `world::atmosphere_depth`, trajectory events, the orbit topic's `atmosphere_depth` and the stable-orbit rule now read Nova's depth.
- `nova_sim::fixtures::kerbin_atmosphere()` returns stock's Kerbin, the same keys as `data/Bodies/Kerbin.toml` written as Rust (it stays because `nova-sim` cannot read the server's definitions, and the scripted client and unit tests build the fixture system from it).
- Proto: `BodyDef` loses field 12 (`atmosphere_depth`); `VesselInput` loses field 3 (`static_pressure_kpa`); the comment on `BodyDef` says the air is Nova's (`data/Bodies`, sent back with `SetAtmospheres`, Task 11a). `PROTOCOL_VERSION_CURRENT = 20`.
- Test hook `bodies`: each body gains `air`: for a body with `atmosphere`, `{ "depth_m", "samples": [ { "altitude_m", "pa", "k", "kg_m3", "m_s" } ] }` from stock's own `GetPressure(h) * 1000`, `GetTemperature(h)`, `GetDensity(GetPressure(h), GetTemperature(h))` and `GetSpeedOfSound(GetPressure(h), that density)` at `h` = 0, 1 km, 5 km, 10 km, 20 km, 40 km, half the depth and 1 m below the top; `null` for a body with none.

- [ ] **Step 1: Dump stock's atmospheres from a running KSP, once.** `just harness-nova-install`, then a detached KSP with the debug channel (`target/release/ksp-harness --ksp-dir target/ksp-nova --run-dir target/ksp-dbg start --fast-boot stub-textures --ksp-env NOVA_DEV_COMMANDS=1`), and at the main menu (the bodies exist there: `Install.Bodies` reports them then) `just dbg --data-dir target/ksp-nova/NovaData ksp -f tmp/stock-atmospheres.cs --depth 8 > tmp/stock-atmospheres.json`, where `tmp/stock-atmospheres.cs` (scratch, not committed) returns, for every body in `FlightGlobals.Bodies` with `atmosphere`: `bodyName`; `atmosphereDepth`, `atmosphereMolarMass`, `atmosphereAdiabaticIndex`; the flags `atmosphereUsePressureCurve`, `atmospherePressureCurveIsNormalized`, `atmosphereUseTemperatureCurve`, `atmosphereTemperatureCurveIsNormalized`; every key of `atmospherePressureCurve.Curve.keys` and `atmosphereTemperatureCurve.Curve.keys` (`time`, `value`, `inTangent`, `outTangent`, `weightedMode`); and the hook's samples above. Every number as a string, `float` keys by `((float)x).ToString("R", CultureInfo.InvariantCulture)` and `double`s by `x.ToString("R", CultureInfo.InvariantCulture)`, so the JSON rounds nothing. `target/release/ksp-harness --ksp-dir target/ksp-nova --run-dir target/ksp-dbg stop` after. **Stop and report to the controller** if any body uses a lapse rate instead of a curve, a normalised curve, a weighted key (`weightedMode` other than `None`), or a curve whose first key is not at altitude 0 or whose keys pass `atmosphereDepth`: the format above holds absolute, unweighted curves from the surface to the top only.
- [ ] **Step 2: Write the data by hand.** One file per body from the dump: `time` → `altitude_m`; pressure `value` and tangents with the decimal point moved three places (kPa → Pa: string edit, not arithmetic); temperature as it is. A throwaway script under `tmp/` may lay the text out; then read every file against the dump by eye before committing (the test in Step 3 catches a wrong digit only where it moves a sampled figure). The fixture's `Bodies/Kerbin.toml` is a copy of Kerbin's; `kerbin_atmosphere()` is the same keys as Rust literals.
- [ ] **Step 3: Write the failing tests.**
  - `atmosphere.rs`: `density_and_speed_of_sound_follow_the_gas_law` (AERO-2: for Kerbin's fixture at 0 and 10 km, ρ = p·M/(R·T) and a = √(γRT/M) from the same `pressure_pa` and `temperature_k`, to 1e-12). `there_is_no_air_above_the_top_with_no_gas_or_at_no_altitude` (the abandoned diff's test, on the Pa curve: at `depth_m`, 1e9, ∞ and NaN every figure is 0; no molar mass gives 0 density and speed of sound; no NaN anywhere). `a_curve_follows_its_tangents_as_unitys_does` (the abandoned diff's `y = x³` case). `a_curve_with_keys_out_of_order_gives_a_number_not_a_panic`.
  - `tests/definitions.rs`: `stock_atmospheres_are_ksps` (AERO-2: for each body file in `data/Bodies`, read through `Catalog::from_dirs(None, &["data"])`, at the dump's altitudes `pressure_pa`, `temperature_k`, `density_kg_m3` and `speed_of_sound_m_s` equal stock's figures from the dump to 1e-5 relative (KSP evaluates curves in `float`); the figures are written into the test as a table with a comment naming where they came from: stock KSP 1.12.5, `CelestialBody.GetPressure`/`GetTemperature`/`GetDensity`/`GetSpeedOfSound`, read on the date of the dump). `the_fixture_kerbin_is_stocks` (`data/Bodies/Kerbin.toml`, the fixture's file and `nova_sim::fixtures::kerbin_atmosphere()` give equal `Atmosphere`s, key for key). `body_files_are_read_strictly` (one case per refusal listed under "The format", each a problem naming file, line and column; a second file for the same body; a curve not starting at 0). `a_body_file_for_a_body_ksp_lacks_is_a_warning` (a report without Laythe: the warning names the file, the game goes on). `bodies_from_proto_carries_no_air` (the report's table through `with_air`: Kerbin's air is the data's, a body with no file has none).
  - `tests/core.rs`: `the_server_flies_on_its_own_air_after_a_report` (the core in-process: before a report the fixture Kerbin's `atmosphere_depth` on the orbit topic is the data's; after a `ReportInstall` (`tests/definitions.rs`'s `report`, which carries no air now), still the data's).
- [ ] **Step 4: Run.** `cargo test -p nova-sim` and `just server-test` → FAIL.
- [ ] **Step 5: Implement**, the proto and C# changes with it (`just client-build` → PASS), and in `nova-ephemeris` (`tools/ksp-harness/src/nova_fleet.rs`) a check: for every body the hook gives `air` for, the server's atmosphere (from the clone's `GameData/Nova/Data/Bodies`, which `client-install` copies with all of `data/`) at each sample equals KSP's to 1e-5 relative, and every body with `air` has a file. This is the transcription's check against the real game, run whenever the fleet scenarios are.
- [ ] **Step 6: Run.** `just test` → PASS; `just harness-nova nova-connect` and `just harness-nova-fleet nova-ephemeris` → PASS.
- [ ] **Step 7: Commit.** `feat(data): each body's atmosphere in Nova's data, transcribed from stock; KSP reports no air`.

### Task 11a: The air sent to the clients, and evaluated in C#

The client flies on the server's air (Decision 21). It gets the tables once, not per-frame figures: a part's air depends on its altitude at the physics frame KSP is computing, which the server sees only a frame or more later (three or four on the laptop), and the aerodynamic forces are evaluated in KSP for exactly that reason (the design: "evaluated in KSP, each physics frame"). The tables are a few dozen keys per body. The C# evaluation is a line-by-line port of `nova_sim::atmosphere`, checked against cases the Rust writes, as the evaluator is (Task 16).

**Files:**
- Create: `server/nova-server/src/aero.rs` (`air`; Task 12 adds the rest), `server/nova-server/tests/atmosphere_cases.rs` (writes and checks `server/nova-server/tests/atmosphere-cases.txt`), `plugins/Nova.Client/Aero/Air.cs` (namespace `Nova.Client.Aero`; no `UnityEngine`, no protobuf: `CurveKey`, `Atmosphere`, `Air`), `plugins/Nova.Client/Aero/Atmospheres.cs` (from `P.SetAtmospheres` to `Air.cs`'s types, by body index; uses UnityEngine only for logging), `plugins/Nova.AeroCases/Nova.AeroCases.csproj` (net8.0 console; `<Compile Include="../Nova.Client/Aero/Air.cs" />`), `plugins/Nova.AeroCases/Program.cs`
- Modify: `proto/nova_control.proto` (`SetAtmospheres`; bump to 21), `server/nova-server/src/lib.rs`, `server/nova-server/src/core.rs` (send it), `plugins/Nova.Client/Nova.Client.csproj` (include `Aero/*.cs` if it lists files), `plugins/Nova.Client/NovaClient.cs` (keep the latest `SetAtmospheres`), `tools/scripted-client/src/client.rs` (keep it too), `justfile` (`aero-cases: dotnet run --project plugins/Nova.AeroCases -- server/nova-server/tests/atmosphere-cases.txt`; Task 16 adds the evaluator's file), `.github/workflows/ci.yml` (run `just aero-cases` in the job that builds the plugins)
- Test: `server/nova-server/tests/core.rs`, `server/nova-server/tests/atmosphere_cases.rs`

**Interfaces:**
- Proto (control):
  ```proto
  // The air of every body that has any, as the server has it (Nova's data,
  // data/Bodies). Sent after Welcome, and again after the InstallCheck of
  // every accepted ReportInstall (the table it is keyed by has changed).
  // The client keeps the latest and evaluates it as nova_sim::atmosphere
  // does (server/nova-sim/src/atmosphere.rs is the normative definition):
  // density p·M/(R·T), speed of sound √(γRT/M), R = 8.31446261815324,
  // no air at or above depth_m. A body not listed has no air.
  message SetAtmospheres { repeated BodyAtmosphere bodies = 1; }
  message BodyAtmosphere {
    uint32 body = 1;                       // BodyDef.index (the fixture's id before a report)
    double depth_m = 2;
    repeated CurveKey pressure_pa = 3;
    repeated CurveKey temperature_k = 4;
    double molar_mass_kg_per_mol = 5;
    double adiabatic_index = 6;
  }
  message CurveKey { double altitude_m = 1; double value = 2; double in_tangent = 3; double out_tangent = 4; }
  // ServerToClient gains: SetAtmospheres set_atmospheres = 25;
  ```
- `aero::air(atmosphere: Option<&nova_sim::Atmosphere>, altitude_m: f64) -> nova_aero::eval::Air` — `density_kg_m3`, `speed_of_sound_m_s`, `temperature_k` at the altitude and the atmosphere's `adiabatic_index`; every field 0 with no atmosphere (Decision 5: no force). The one way the server and the scripted client turn an atmosphere into the evaluator's air.
- `aero::atmospheres_to_proto(bodies: &nova_sim::Ephemeris) -> cp::SetAtmospheres` (bodies with `Some` atmosphere, ascending id) and `aero::atmosphere_from_proto(p: &cp::BodyAtmosphere) -> Option<nova_sim::Atmosphere>` (`None` for a table the server's reader would refuse: the scripted client's guard, never trusted blindly).
- `Air.cs`: `struct CurveKey { double AltitudeM, Value, InTangent, OutTangent; }`; `static class Curve { static double Evaluate(CurveKey[] keys, double x) }` — the same steps as `FloatCurve::evaluate` (the NaN rule, the clamps, a binary search returning the same segment as Rust's `partition_point`, the same products in the same order); `sealed class Atmosphere { double DepthM; CurveKey[] PressurePa; CurveKey[] TemperatureK; double MolarMassKgPerMol; double AdiabaticIndex; double PressurePa(double altitudeM); double TemperatureK(double altitudeM); double DensityKgM3(double altitudeM); double SpeedOfSoundMS(double altitudeM); Air At(double altitudeM); }`; `struct Air { double DensityKgM3, SpeedOfSoundMS, TemperatureK, AdiabaticIndex; static readonly Air None; }` (Task 16's `EvaluatePart` takes this `Air`). Nothing in it throws: an empty curve, a NaN altitude or a table with no gas gives `Air.None`'s zeros as the Rust does.
- `Atmospheres.cs`: `static class Atmospheres { static void Set(P.SetAtmospheres m); static Air At(CelestialBody body, double altitudeM); }` — by `FlightGlobals.Bodies.IndexOf(body)` (the index `BodyDef` was reported with); a body with no table, or no `SetAtmospheres` yet, gives `Air.None`.
- `atmosphere-cases.txt`, written by `cargo test` (the test fails if the file it would write differs from the checked-in one, as Task 6's `cases.txt` does):
  ```
  # nova atmosphere cases v1: written by server/nova-server/tests/atmosphere_cases.rs
  atmosphere <name> <depth_m> <molar_mass_kg_per_mol> <adiabatic_index> <pressure keys> <temperature keys>
  key <altitude_m> <value> <in_tangent> <out_tangent>        (the pressure keys, then the temperature keys)
  at <altitude_m> <pressure_pa> <temperature_k> <density_kg_m3> <speed_of_sound_m_s>
  ```
  Numbers by Rust's `{:?}` (shortest round trip; `NaN`, `inf`, `-inf`). Atmospheres: every file in `data/Bodies` and the fixture's, plus edge tables built in the test (a gas with no molar mass, keys out of order, two keys at one altitude). Altitudes: every key's, the midpoint of each segment, −1, 0, `depth_m` − 1e-9, `depth_m`, `depth_m` + 1, 1e9, NaN, ∞.
- `Program.cs`: reads every case, evaluates with `Air.cs`, prints `ok N atmosphere cases` or the first disagreement (case, altitude, expected, got) and exits 1. Agreement: equal, or within 1e-12 relative (the operations are IEEE `+ − × ÷ √` in the same order, so they should be bit-equal; the margin is for a compiler's contraction).

- [ ] **Step 1: Write the failing tests.** `tests/core.rs`: `the_air_is_sent_after_welcome_and_after_an_accepted_report` (AERO-2: the connection's first directives after `Welcome` include one `SetAtmospheres` whose Kerbin entry `atmosphere_from_proto`s to the catalogue's; after an accepted `ReportInstall`, a second one keyed by the report's indices; a refused report sends none). `a_body_with_no_air_is_not_listed`. `atmospheres_round_trip_through_the_protocol` (`atmosphere_from_proto(atmospheres_to_proto(..))` equal key for key; a non-finite number or an out-of-order curve gives `None`). `tests/atmosphere_cases.rs`: `atmosphere_cases_are_current` (writes the file; fails if it changed). Then `Program.cs`, and `just aero-cases` → FAIL (`Air.cs` missing).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement** the proto (bump to 21), `aero::air` and the two conversions, the sending in `core.rs`, `Air.cs`, `Atmospheres.cs`, the client and the scripted client keeping the latest table (neither uses it for forces yet: Tasks 17 and 18 do).
- [ ] **Step 4: Run.** `just server-test` → PASS; `just aero-cases` → `ok` and exit 0; `just client-build` → PASS; `just harness-nova nova-connect` → PASS.
- [ ] **Step 5: Commit.** `feat(protocol): the server sends each body's air; the client evaluates it as the server does`.

### Task 12: Building models on the server

**Files:**
- Modify: `server/nova-server/src/aero.rs` (created in Task 11a with `air`), `server/nova-server/src/core.rs` (holds `AeroModels`; marks and builds in the frame step)
- Test: `server/nova-server/tests/aero.rs`, `server/nova-server/tests/threads.rs`

**Interfaces:**
- Consumes: `nova_aero::{VesselShape, AeroPart, WingPlanform, Canopy, build, Model}`; `PartDef.shapes`, `.wing`, `.parachute`, `.surface_node`.
- Produces:
  - `pub fn vessel_shape(vessel: &world::Vessel) -> nova_aero::VesselShape` — poses from each part's `placement` (`org_pos`, `org_rot`) taken relative to the first part (as `PartStructure` says); each part's shape by `ShapeKey`: `Fixed`, or for a part with `deploy`, `Extended` if it last settled extended else `Folded` (Decision 12); `WingPlanform` from `WingDef` with `mirrored` from `surface_node.orientation[0] < 0`; `Canopy` from `ParachuteDef` at the part's origin; `controlled = vessel.controllable()`.
  - `pub fn doc_shape(doc: &craft::CraftDoc) -> nova_aero::VesselShape` — the same from the document's craft parts (loose parts left out); a procedural part's shape from `shape::aero_mesh` with its configured dimensions; every other part's from `Catalog::shape`. **AERO-15: `vessel_shape` of a vessel launched from a document and `doc_shape` of that document give `build` results that are equal.**
  - `#[derive(Clone, Debug, PartialEq, Eq, Hash)] pub struct AeroKey { pub revision: u64, pub states: Vec<(PartId, ShapeKey)> }`; `pub fn aero_key(v: &Vessel) -> AeroKey`.
  - `pub struct AeroModels { built: BTreeMap<VesselId, Built> }` with `struct Built { key: AeroKey, ut: f64, serial: u64, model: Arc<nova_aero::Model> }`; `pub const REBUILD_INTERVAL_S: f64 = 1.6;` `pub fn due(&self, world: &World, materialised: &BTreeSet<VesselId>, ut: f64) -> Vec<VesselId>` (materialised vessels whose key differs and whose last build is ≥ the interval ago, or never built; ascending id); `pub fn build_now(&mut self, pool: &Pool, world: &World, vessels: &[VesselId], ut: f64) -> Vec<VesselId>` (builds on the pool with `Pool::map` over the shapes, merges in id order, returns those built); `pub fn get(&self, v: VesselId) -> Option<(&Arc<Model>, u64)>` (the model and its serial, a counter increasing with every build in this server process); `pub fn forget(&mut self, gone: impl Iterator<Item = VesselId>)`.
  - `model_to_proto` and `model_from_proto` are added in Task 14 (the proto messages do not exist yet; signatures there).
- In `core.rs`: after a frame's events are applied, `due` then `build_now`; the newly built set is kept in `pending` for Task 14 to send. Not saved: models are derived.

- [ ] **Step 1: Write the failing tests** in `tests/aero.rs` (the core in-process on the compiled-in fixture catalogue, whose parts have models since Task 9; a fixture craft of the probe core, a tank, an engine and Task 8's nose cone and fins): `a_launched_vessel_gets_a_model_and_the_editor_the_same_one` (AERO-15: `build(doc_shape)` == `build(vessel_shape)`; and, with a stock install, the same for the slice on `tests/common::slice_definitions` with `--gamedata` the install, skipped without one). `staging_rebuilds_both_vessels` (AERO-4). `a_panel_that_ends_unfolding_is_rebuilt_once_the_interval_has_passed` (AERO-4, Decision 11: no rebuild inside 1.6 s of UT, one after). `nothing_is_built_for_ghosts`. In `tests/threads.rs`: `aero_models_are_the_same_bytes_on_any_number_of_workers` (eight vessels placed with `DevPlace`, built on `Pool::new(1)` and `Pool::new(4)`: `format!("{:?}")` of every model equal).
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
- `aero::editor_analysis(doc, catalog, bodies, site_body, condition) -> tp::EditorAero` — air `aero::air(site body's atmosphere, altitude_m)`: the server's own (Nova's data, Decision 21), the same function the scripted client flies on, so AERO-15 holds by construction; gravity there; `stability::analyse`. A site on a body with no air gives no figures and `problem` saying so, naming the body.
- The condition is the core's, per session (not saved), default Mach 0.5, 1,000 m, 5° (Decision 13); `SetAeroCondition` refuses (`INVALID_ARGUMENT`, a message a player can read) a Mach outside [0, 25], an altitude outside [0, the atmosphere's depth], an α outside [−90, 90].

- [ ] **Step 1: Write the failing tests** in `tests/editor.rs`: `editor_aero_follows_the_document_revision` (subscribe; a structure change gives a new frame with the new revision; a frame is never sent for the same revision and condition twice). `set_aero_condition_recomputes_and_refuses_nonsense` (Mach 30 refused; Mach 0.9 accepted, `condition.mach == 0.9`). `editor_aero_names_parts_without_a_shape` (Review Focus 1: a document with a fixture part whose shape is removed from the catalogue: its id in `unshaped_parts`, figures for the rest). `a_finned_rocket_is_stable_in_the_editor` (AERO-14, AERO-19: fixture nose cone, tank, fins at the tail: every `margin_start > 0`). `the_editor_and_flight_see_the_same_aerodynamics` (AERO-15: `lift_n`/`drag_n` from the analysis equal `nova_aero::evaluate` of the launched vessel's model at the same condition and CoM, to 1e-9 relative).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement**; write `specs/topic-protocol.md` §5.13 "The editor's aerodynamics: `EDITOR_AERO`" in the style of §5.4 (what each field is; the command; when it is recomputed; the default condition).
- [ ] **Step 4: Run.** `just server-test` → PASS; `just ui-proto && just ui-typecheck && just ui-test` → PASS.
- [ ] **Step 5: Commit.** `feat(editor): the craft's aerodynamic analysis on EDITOR_AERO (AERO-19)`.

### Task 13a: The FAR comparison

Decision 0 makes FAR the magnitude reference; this task measures Nova against it on stock craft and settles the audit's open rows (26, 27, 28). It also sets `SUBSONIC_SKIN_DIVISOR` (audit row 1): the one constant chosen so Nova's subsonic drag area at Mach 0.3–0.8 matches FAR's on the two craft (their mean ratio), recorded with both figures in the commit and the constant's doc comment; and it reports how Task 3's wave drag (audit row 7) compares with FAR's transonic and supersonic drag. It changes no number to match: a figure outside the tolerance is reported to the owner with both values, and the owner decides (a fix of a Nova bug, a change of verdict, or an accepted difference).

**Files:**
- Create: `tools/ksp-harness/src/far.rs` (scenario `far-compare`), `tools/ksp-harness/fixtures/far/slice.craft` and `spaceplane.craft` (stock craft files built once in stock's editor on a FAR install; test data for the oracle only, never read by Nova's game), `tools/ksp-harness/fixtures/far/<part>.toml` (stand-in definitions, `stand_in = true`, for the spaceplane's wing parts: their `[wing]` planforms measured from the parts' models and written as test data, Decision 16), `plugins/Nova.TestDriver/Far.cs` (driver command `far`: FAR's figures for the active vessel by reflection; inert without FAR)
- Modify: `plugins/Nova.TestDriver/Commands.cs` (register `far`), `justfile` (`harness-far`), `tools/ksp-harness/src/main.rs` (scenario registry)

**Interfaces:**
- The FAR install: a CKAN instance cloned from `~/games/KSP` (never mod that install itself; as `~/games/KSP-restock` is made): `mono ~/.local/opt/ckan/ckan.exe` with FerramAerospaceResearchContinued, ModularFlightIntegrator and ModuleManager, at `~/games/KSP-far`; `just harness-far` clones it with the test driver and the two craft. Record the FAR version in the scenario's output.
- `far` driver command: `{ "mach": M, "altitude_m": h, "alpha_deg": a, "beta_deg": b }` → FAR's total aerodynamic force and torque on the active vessel at that condition, in the vessel's root-part axes, from FAR's own API (`FerramAerospaceResearch.FARAPI`, e.g. `CalculateVesselAeroForces`; read FAR's source for the exact signature before writing this and cite it), after FAR reports the vessel's voxelisation done. The vessel stands on the pad (the condition is FAR's evaluation input, not its flight).
- Nova's side, in the harness process: the same two craft built from the same install's files by `meshes::assemble_from_config` (Task 9) and `aero::vessel_shape`, the slice's parts with `data/`'s definitions and the spaceplane's wings with the stand-ins, built with `nova_aero::build` and evaluated with `nova_aero::evaluate` at the same conditions, in Nova's air (`aero::air` on `data/Bodies`). FAR evaluates in KSP's atmosphere, which is the same curves plus stock's day and latitude temperature offsets (Decision 21): compare drag area (D/q, each side's force over its own dynamic pressure) and coefficients, never raw forces, and print both sides' density at each condition.
- Compared, per craft: drag area (D/q) against Mach at α 0 at the 25 knots up to Mach 5; CLα and `cm_alpha` at Mach 0.5 and 2 (±1°); the centre of pressure along the craft; for the spaceplane `cn_beta` (audit row 27). Gameplay tolerance (owner may change it): drag area within 25 % at each Mach, CLα within 20 %, centre of pressure within 5 % of the craft's length, `cn_beta` of the same sign and within 30 %.

- [ ] **Step 1: Make the install and the craft.** Build `~/games/KSP-far`; on it (graphics needed: the laptop or the VNC display, CLAUDE.md "Screenshots") build the two craft in stock's editor: the slice's seven parts as `crafts.rs` stacks them; a small spaceplane (a Mk1 fuselage and cockpit, a nose cone, a pair of delta wings, a tail fin, an engine). Check them in.
- [ ] **Step 2: Write the scenario** printing a table (Mach, FAR, Nova, ratio) and the derivatives, writing it to `tmp/far-compare.md`, failing on any figure outside the tolerance.
- [ ] **Step 3: Run.** `just harness-far` → the table. For each figure outside the tolerance: find whether it is a Nova bug (fix it, with a test), or a FAR arithmetic Nova departs from (report it to the controller with the audit row and the numbers). Settle rows 26–28 with the owner from the spaceplane's figures.
- [ ] **Step 4: Commit.** `test(harness): Nova's aerodynamics against FAR's on the slice and a spaceplane` (with the table's summary in the message).

Phase 1 ends here: models are built and the editor's analysis is served; KSP still flies on stock's aerodynamics.

---

## Phase 2: wings and parachutes in flight, stock's aerodynamics off

### Task 14: Models on the control channel

*Revised 2026-12-17* (after the merge of `main`'s attitude control, ab672f4; the fork-join build, 0f51593; the model cache, 9323374). Field numbers checked free in `proto/nova_control.proto` at version 22. The model's vectors stay in KSP's own part axes, unswapped (Decision 7, `aero::rest_pose`), unlike the attitude fields beside them (`PartGeometry` actuators, `VesselInput.poses`, `PartOutput.wheel_torque`), which are protocol convention: the proto comments say so, since the file's header says otherwise for parts in general. The message also carries each part's rest pose and the model's axis, span and unshaped parts (the scripted client evaluates the vessel whole with `nova_aero::evaluate`, which needs the poses); only the area distribution, which is the editor's, is not sent. `model_to_proto` takes the vessel, not its id, so that Task 15 can put each canopy's strength beside it.

**Files:**
- Modify: `proto/nova_control.proto` (bump `PROTOCOL_VERSION_CURRENT` 22 → 23), `server/nova-server/src/aero.rs` (`model_to_proto`, `model_from_proto`), `server/nova-server/src/core.rs` (models in `Reconcile` and `Separate`; `SetAeroModel` for every other build; `aero_pending` drained), `plugins/Nova.Client/NovaClient.cs` (an empty `case` for `SetAeroModel`, so the switch names every kind; used in Task 17)
- Test: `server/nova-server/tests/aero.rs`, `server/nova-server/tests/structure.rs`

**Interfaces:**
- Proto (all new numbers free at version 22):
  ```proto
  // A vessel's aerodynamic model (specs/architecture.md §5.8, D28; aero.md).
  // The evaluation is server/nova-aero/src/eval.rs, normative; KSP runs a
  // line-by-line port (plugins/Nova.Client/Aero/AeroEval.cs). Every vector
  // and point is in KSP's own part axes as AttachNode.position has them
  // (Y up the stack), NOT swapped as Kinematics, PartPose and the actuator
  // fields are. A model is built when the vessel's shape changes, at most
  // once per 1.6 s of UT; Reconcile and Separate carry their vessels'
  // models built at once (aero plan Decision 11).
  message AeroModel {
    uint32 vessel = 1;
    uint64 serial = 2;               // increases with every model this server process builds or takes
    double reference_length_m = 3;   // the body's Reynolds length for a part in this vessel
    repeated PartAero parts = 4;
    Vec3d axis = 5;                  // the main axis toward the nose, the first part's axes
    double nose_m = 6;
    double span_m = 7;
    repeated uint32 unshaped = 8;    // parts with no shape, in part order
  }
  message PartAero {
    uint32 part = 1;
    BodyAero body = 2;               // its share of this vessel's body
    BodyAero alone = 3;              // alone in the airflow (Decision 11)
    WingAero wing = 4;               // unset: not a wing
    Canopy canopy = 5;               // unset: no parachute
    repeated double exposed_faces_m2 = 6;  // +x,-x,+y,-y,+z,-z, part axes; six or none
    double wetted_m2 = 7;
    bool shielded = 8;
    Vec3d position = 9;              // rest pose relative to the vessel's first part
    Quatd rotation = 10;
  }
  // Each `repeated double` curve holds one value per Mach knot of
  // nova_aero::curve::MACH_KNOTS (listed in this comment), in that order.
  message BodyAero {
    Vec3d axis = 1; Vec3d flat_normal = 2; double flatness = 3; double reference_length_m = 4;
    repeated double skin_m2 = 5;
    repeated double axial_forward_m2 = 6;
    repeated double axial_backward_m2 = 7;
    repeated double base_m2 = 8;
    Vec3d axial_point = 9;
    double potential_forward_m2 = 10; Vec3d potential_forward_point = 11;
    double potential_backward_m2 = 12; Vec3d potential_backward_point = 13;
    double crossflow_m2 = 14; Vec3d crossflow_point = 15; double crossflow_diameter_m = 16;
    repeated double moment_forward_m3 = 17; repeated double moment_backward_m3 = 18; double roll_damping_m = 19;
  }
  message WingAero {
    Vec3d normal = 1; Vec3d chord = 2; Vec3d span = 3;
    double area_m2 = 4; double mac_m = 5; double aspect_ratio = 6; double downwash_factor = 7; double exposure = 8;
    repeated double lift_slope_per_rad = 9; repeated double stall_angle_rad = 10;
    repeated double wave_drag = 11; repeated double induced_factor = 12;
    Vec3d ac_subsonic = 13; Vec3d ac_supersonic = 14;
    repeated double k_le = 15;
  }
  message Canopy { double area_m2 = 1; double drag_coefficient = 2; Vec3d point = 3; }  // Task 15 adds max_deploy_q_pa = 4
  // DesiredVessel gains (8 is `kind`):   AeroModel aero = 9;
  // Separate gains (5 is `result`):      repeated AeroModel aero = 6;   // `vessel`'s, then the new one's
  // ServerToClient gains (25 is SetAtmospheres): SetAeroModel set_aero_model = 26;
  message SetAeroModel { AeroModel model = 1; }
  ```
  The client adopts a `Separate`'s models when it carries the directive out and a `Reconcile`'s when it applies the world, so models and structure change in the order the server sent them; a `SetAeroModel` on arrival. A model whose serial is not above the one the client holds for that vessel is ignored. Say so in the comments.
- `pub fn model_to_proto(v: &world::Vessel, serial: u64, model: &nova_aero::Model) -> cp::AeroModel` and `pub fn model_from_proto(p: &cp::AeroModel) -> Option<nova_aero::Model>` in `aero.rs`. `model_from_proto(&model_to_proto(v, s, &m)) == Some(Model { area: Vec::new(), ..m })` for every model; a curve of the wrong length, `exposed_faces_m2` of neither 0 nor 6 values, a non-unit or non-finite rotation, or any non-finite number gives `None` (never a panic: Task 18 and the harness read it from the wire).
- `core.rs`:
  - `separate_at`: after `after_split`, `self.aero.build_now(pool, &self.world, &[vessel, new], ut)` (unthrottled; the cache of 9323374 makes a stage it has built before free) and both models in the `Separate`; both leave `aero_pending`.
  - Every `Reconcile` (`send_desired_world`): each materialised vessel with no model, or whose model's key is not its current `aero_key`, is built at once (one `build_now` over all of them, so the pool fans them out); every `DesiredVessel` carries its vessel's model; those vessels leave `aero_pending`.
  - After each `FrameOutput` (`on_frame`, where `build_aero` runs): one `SetAeroModel` per vessel left in `aero_pending`, ascending id, then the set is cleared.
  - `AeroModels::get` gives `(model, serial)`; nothing else in `AeroModels` changes.

- [ ] **Step 1: Write the failing tests.** `tests/aero.rs`: `models_round_trip_through_the_protocol` (the dart's model and every fixture part's alone model; and each refusal above gives `None`). `reconcile_carries_a_model_for_every_materialised_vessel` (AERO-3: launch the dart, place a second vessel in range with `DevPlace`: every `DesiredVessel` of the next `Reconcile` has `aero.vessel` = its id and parts equal to its part ids). `a_rebuild_is_sent_as_set_aero_model_with_a_higher_serial` (AERO-4: the dart's panel unfolds; after the interval one `SetAeroModel`, its serial above the `Reconcile`'s). `a_quickload_sends_the_models_it_kept` (a quickload's `Reconcile` carries models equal to those before it, from the cache, with new serials). `tests/structure.rs`: `separate_carries_both_models_inside_the_rebuild_window` (Review Focus 5, AERO-4: stage the fixture `two-stage` craft 0.1 s of UT after a rebuild: the `Separate` has two models, `vessel`'s then the new one's, whose parts are exactly each vessel's parts; its parts have no placements, so its shape is degenerate, which does not matter to which models are sent).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS.
- [ ] **Step 5: Commit.** `feat(protocol): aerodynamic models in Reconcile, Separate and SetAeroModel`.

### Task 15: Parachutes on the server

*Revised 2026-12-17.* Spec over plan: `design/aero.md` AERO-17 says a parachute deployed too fast for its canopy **breaks off** (VES-1), and `specs/architecture.md` §5.8 says loads break parts in KSP, which compares each part's load with its strength from the model and reports the break-up (§5.5: what physics decides, the client reports). So there is no server-side `Cut` state: the server sends the canopy's strength in the model (`Canopy.max_deploy_q_pa`) and the client breaks the part off (Task 17; the scripted client in Task 18). Decision 14 is revised to match. Arming uses the existing `Part.fired`, set by `op_stage`. Numbers checked free: `PartOutput` 10 and 11 (9 is `rcs_thrust`), `SimulatedPart` 9 (8 is `shape`), `Canopy` 4, `nova.proto` `PartState` 23. A stock parachute's canopy is a mesh of its model that stock's `ModuleParachute` hides; Nova removes that module, so the canopy is hidden by Nova (Task 17 on the prefab) and left out of the shape on the server's own path (here), or a packed chute would be voxelised open.

**Files:**
- Modify: `server/nova-server/src/world.rs` (`ChuteState`, `Part.chute`; launch gives `Some(Stowed)` to a part with `[parachute]`), `server/nova-server/src/core.rs` (`op_stage` arms; `update_chutes` per frame; `part_output` fills `chute`, `chute_state`; changed parts into `out_parts`), `server/nova-server/src/aero.rs` (`air_velocity`; `model_to_proto` fills `Canopy.max_deploy_q_pa`), `server/nova-server/src/craft.rs` (`stageable` includes a parachute), `server/nova-server/src/catalog.rs` (`InstallCheck` names a part's `ParachuteDrawing`), `server/nova-server/src/meshes.rs` (`assemble_from_config` leaves out the object named by the definition's `canopy_transform`, and its children), `server/nova-server/src/save.rs` and `proto/nova.proto` (`PartState.parachute = 23`), `proto/nova_control.proto` (bump 23 → 24), `server/nova-server/src/defs.rs` (`parachute.max_deploy_q_pa` off `UNUSED_ATTRIBUTES`; its doc line), `server/nova-server/fixtures/make_models.py` (the fixture chute's model gains a child object `canopy`, a disc of the canopy's area above the pack) and its regenerated `fixtureChute.mu`, `server/nova-server/fixtures/GameData/Nova/Data/Parts/fixtureChute.toml` (`canopy_transform = "canopy"`), `server/nova-server/src/crafts.rs` (fixture craft `chute-probe`: `probeCore` with `fixtureChute` on top, `placed` at the models' heights from `make_models.py`, the chute in stage 0), `specs/design/aero.md` AERO-16 only to say it is armed when its stage fires (intent, present tense)
- Test: `server/nova-server/tests/aero.rs`, `server/nova-server/tests/meshes.rs`

**Interfaces:**
- `pub enum ChuteState { Stowed, Armed, Semi, Full { since: f64 } }`; `Part.chute: Option<ChuteState>`.
- `pub fn aero::air_velocity(body: &nova_sim::Body, k: &world::Kinematics) -> [f64; 3]`: `k.velocity − spin × position`, the air turning with its body about +Z (`world::spin`; AERO-2: no wind). Task 15a uses it too.
- `Core::update_chutes`, in `on_frame` after the kinematics are taken and before `build_aero`, for each vessel physics holds (unpacked: AERO-5): altitude above its body's radius from `kinematics.position` as `observe_science` works it out (the server has no terrain), the body's `Atmosphere` there (`aero::air`; Decision 21): `Armed` and pressure ≥ `min_pressure_atm` → `Semi`; `Semi` and altitude ≤ `deploy_altitude_m` → `Full { since: ut }`. `op_stage`: a fired part with `Some(Stowed)` becomes `Armed`. A change marks the part's output to be sent.
- `PartOutput`: `Ramp chute = 10;` the canopy's drag share as a ramp in UT, sent only when it changes (as `deploy` is: KSP evaluates it at its own UT; clamp to 0..1): 0 stowed or armed; `semi_deployed_fraction` semi; full: `semi_deployed_fraction` at `since`, rising at `(1 − semi_deployed_fraction)/deploy_s`. `ChuteState chute_state = 11;` with `enum ChuteState { CHUTE_STATE_UNSPECIFIED = 0; CHUTE_STATE_STOWED = 1; CHUTE_STATE_ARMED = 2; CHUTE_STATE_SEMI = 3; CHUTE_STATE_FULL = 4; }` (unspecified: no parachute).
- `SimulatedPart.parachute = 9;` a `ParachuteDrawing { string semi_animation = 1; string full_animation = 2; string canopy_transform = 3; }`, set for a part with `[parachute]`.
- `Canopy.max_deploy_q_pa = 4;` the definition's, 0 for none (AERO-17's parachute clause: the client breaks off a chute whose canopy is out, share > 0, in dynamic pressure above it).
- Saved: `PartState.parachute = 23`, a `ParachuteState { ChuteStage stage = 1; double since = 2; }` (its own enum in `nova.proto`, not the control channel's).

- [ ] **Step 1: Write the failing tests** (core in-process, `chute-probe` placed with `DevPlace` above Kerbin, frames fed by hand with kinematics): `a_staged_chute_semi_deploys_in_dense_air_and_opens_fully_below_its_altitude` (AERO-16). `an_unstaged_chute_never_opens` (AERO-16: armed only when its stage fires). `chute_drag_share_ramps_from_semi_to_full_over_deploy_s` (AERO-16: the ramp is `semi_deployed_fraction` at `since`, 1 at `since + deploy_s`; sent once per change, not per frame). `the_chute_state_survives_a_save_and_load`. `the_canopy_s_strength_travels_in_the_model` (AERO-17: `Canopy.max_deploy_q_pa` is the definition's; 0 for a definition with none). `tests/meshes.rs`: `a_parachute_s_canopy_is_not_its_shape` (Decision 14: the fixture chute's config assembly holds no triangle of the `canopy` object).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `just client-build` → PASS.
- [ ] **Step 5: Commit.** `feat(server): parachutes armed by staging and deployed by the air (AERO-16)`.

### Task 15a: The aerodynamic moment in the attitude prediction

*Added 2026-12-17.* `specs/architecture.md` §5.1 (Attitude, Prediction) says the prediction steps every force and torque the server computes, aerodynamics included (D27), and `design/control.md` CTL-10 leaves only unforeseen torques (the ground, a collision) to SAS as disturbances. `attitude::sas::predict` steps only the answers in flight, so the plan as written would leave the model's moment to SAS's integral. This task puts it in the prediction and nowhere else: nothing in control.md asks the allocator to cancel an aerodynamic moment (CTL-15 cancels the engines' lean only), and nothing asks SAS to feed it forward. Gravity needs nothing here: it makes no torque about the centre of mass.

**Files:**
- Modify: `server/nova-server/src/attitude/sas.rs` (`predict` takes an external torque), `server/nova-server/src/attitude/mod.rs` (`control_vessel` passes it through), `server/nova-server/src/aero.rs` (`prediction_torque`), `server/nova-server/src/core.rs` (`control_attitude` builds it for each vessel with a model, in air), the existing callers of `predict` (tests, benches)
- Test: `server/nova-server/src/attitude/sas.rs` (unit), `server/nova-server/tests/aero.rs`

**Interfaces:**
- `pub fn predict(state: &State, mass: &MassProps, in_flight: &[(f64, [f64; 3])], external: &dyn Fn(&State) -> [f64; 3]) -> State`: each in-flight step's torque is its answer's plus `external` of the state at the step's start (root axes, protocol convention). `&|_| [0.0; 3]` is today's behaviour exactly.
- `control_vessel(..., delay, external: &dyn Fn(&sas::State) -> [f64; 3])`.
- `pub fn aero::prediction_torque<'a>(model: &'a Model, air: Air, air_velocity: [f64; 3], com: [f64; 3], exhaust: BTreeMap<u32, f64>, chutes: BTreeMap<u32, f64>) -> impl Fn(&sas::State) -> [f64; 3] + 'a`: for a state, the air's velocity into the root's axes (`quat_rotate(quat_conj(s.rotation), air_velocity)`), angular velocity likewise; both into KSP's axes (a polar vector `(x, z, y)`, an axial one `−(x, z, y)`: the swap is a reflection), and `com` (from `attitude::mass::mass_props`, root protocol axes) likewise as a point; `nova_aero::evaluate(model, &air, v, ω, com, &exhaust, &chutes, &mut fresh states, steady = true)`; the moment back to protocol axes as an axial vector, `−(x, z, y)`. Steady: the stall's hysteresis is KSP's to keep, and a prediction over a few steps does not need it. The model's frame is the first part's rest axes, which are the root's (`aero::vessel_shape`); a vessel whose model is for other parts (a break-up not yet rebuilt) gets no aerodynamic torque in the prediction.
- `core.rs` `control_attitude`: for each unpacked vessel with a model in `self.aero` and air at its altitude (`aero::air`; none outside the atmosphere), `prediction_torque` with exhaust from each engine's `thrust_fraction` and chutes from each part's chute ramp at `ut`; else `&|_| [0.0; 3]`.

- [ ] **Step 1: Write the failing tests.** `sas.rs`: `predict_steps_an_external_torque` (a constant external torque gives the same state as that torque added to every in-flight step; a zero one gives today's states bit for bit). `tests/aero.rs`: `the_prediction_steps_the_aerodynamic_moment` (CTL-10, §5.1: the fixture `attitude` craft, which has a wheel, in Kerbin's air at 3 km and 150 m/s at 10° to its axis, SAS on, `applied` three answers behind: the answer equals `attitude::control_vessel` on a copy of the vessel with `aero::prediction_torque` of the model the core holds as its external torque, and differs from the answer with none; and the same frame above the atmosphere gives the answer with none).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** `just server-test` → PASS; `cargo bench -p nova-server --bench attitude --no-run` → builds.
- [ ] **Step 5: Commit.** `feat(attitude): the prediction steps the aerodynamic moment (architecture §5.1, CTL-10)`.

### Task 16: The C# evaluator, checked against the shared cases

*Revised 2026-12-17.* `nova_aero::cases::write` writes lines that all start `case `, with no header, but `Nova.AeroCases` recognises a file by its first line (`# nova <kind> cases v<n>`, Task 11a): the writer gains a header and its test checks it. The carried notes from Tasks 6, 11a and 11 are folded in. The port allocates nothing per call: KSP's Mono runs the Boehm collector, which aborted a long harness session under allocation pressure (ef92777), and this runs for every part every physics frame. Task 1's note about `directions()` is moot: it is the build side's (`geometry.rs`), not the evaluator's.

**Files:**
- Create: `plugins/Nova.Client/Aero/AeroEval.cs` (namespace `Nova.Client.Aero`; no `UnityEngine`, no protobuf), `plugins/Nova.Client/Aero/AeroProto.cs` (from `P.AeroModel` to `AeroEval`'s types)
- Modify: `server/nova-aero/src/cases.rs` (first line `# nova evaluator cases v1`), `server/nova-aero/tests/cases.rs` (the header, then every line `case `), `server/nova-aero/tests/cases.txt` (regenerated), `plugins/Nova.AeroCases/Nova.AeroCases.csproj` (add `<Compile Include="../Nova.Client/Aero/AeroEval.cs" Link="Client/AeroEval.cs" />`), `plugins/Nova.AeroCases/Program.cs` (an `EvaluatorCases.Check` for that header), `justfile` (`aero-cases` passes `server/nova-aero/tests/cases.txt` as well; CI already runs it)

**Interfaces:**
- Consumes: the cases format (`cases.rs`: the flat model in `PartModel::to_flat` order, then air and flow, then the expected resultant force, moment about the part origin and stall after), Task 14's proto, Task 11a's `Air` (`Air.cs`): the evaluator defines no air of its own.
- `AeroEval`: `struct Vec3d { double X, Y, Z; }`, `class MachCurve`, `class BodyCoeffs`, `class WingCoeffs`, `class Canopy`, `class PartModel { static PartModel FromFlat(double[] flat) }` (null where the Rust's `from_flat` gives `None`), `struct PartFlow`, `class WingState { double Stall; }`, `struct AppliedForce { Vec3d Point, Force; }`, `static void EvaluatePart(PartModel part, Air air, PartFlow flow, double reynoldsLengthM, WingState state, bool steady, List<AppliedForce> into)` (clears `into` and fills it; no allocation per call) — a line-by-line port of `eval::evaluate_part`, `flow` and `curve`, in the same operation order, following `eval.rs`'s notes for the port: comparisons written out where Rust's `max`/`min` meet a NaN, `clamp` as `x < lo ? lo : (x > hi ? hi : x)`, the two interpolation forms each kept, no fused multiply-add. Air with density 0 and a NaN temperature (an unvalidated table) gives no force and resets the stall, as `is_air` does.
- `AeroProto.cs`: `static PartModel FromProto(P.PartAero p)` (null on a curve of the wrong length or a non-finite number, as `model_from_proto`).
- `Program.cs`: compares each case's resultant force and moment to 1e-9 relative, floored at 1e-9·|F|, and the stall after exactly; prints `ok N atmosphere cases, every figure exact` and `ok M evaluator cases`, or the first disagreement (case name, expected, got) and exits 1.

- [ ] **Step 1: Extend the check** (header, `Program.cs`) and run `cargo test -p nova-aero --test cases` → PASS after regenerating, and `just aero-cases` → FAIL (`AeroEval.cs` missing).
- [ ] **Step 2: Implement** `AeroEval.cs` and `AeroProto.cs`.
- [ ] **Step 3: Run.** `just aero-cases` → both `ok`, exit 0; `just client-build` → PASS.
- [ ] **Step 4: Commit.** `feat(client): C# port of the aerodynamic evaluator, checked against the Rust cases`.

### Task 17: KSP flies on the model

*Revised 2026-12-17.* Forces are applied as `NovaPartModule.FixedUpdate` already applies thrust and RCS (`part.AddForceAtPosition`, kN, which queues the force on `Part.RigidBodyPart`, so a physicsless part's force still acts at its point). A physicsless part has no `part.rb`: its flow is read from `part.Rigidbody` (the body it rides on), not `part.rb` as the plan had it. The model's vectors are KSP's part axes (Task 14), so the C# side takes them through `part.transform` with no `Swapped` conversion; Unity's `rb.angularVelocity` and `Vector3.Cross` are what Decision 7 is written in. The air's velocity is stock's `dragVector` (`FlightIntegrator.cs` 6056: `rb.velocity + Krakensbane.GetFrameVelocity()`), less the frame's turning where KSP's frame is not rotating. AERO-17's parachute clause is carried out here (Task 15's revision). `nova-editor-preview` needs no change: it integrates KSP's applied thrust over its mass (`burn_out`), which drag does not touch. Stock's part-thermal model stays as Decision 6 has it; whether it stays at all is the open AERO-18 (Task 20's issue); `specs/architecture.md` §5.8 still says KSP keeps it.

**Files:**
- Create: `plugins/Nova.Client/Aero/AeroForces.cs` (per part: flow, air, evaluation, forces), `plugins/Nova.Client/Aero/Models.cs` (the models held)
- Modify: `plugins/Nova.Client/NovaPartModule.cs` (aero in `FixedUpdate`; wing state; canopy drawing; the chute's break), `plugins/Nova.Client/NovaClient.cs` (`SetAeroModel` into `Models`), `plugins/Nova.Client/Reconciler.cs` (a `Reconcile`'s models when it is applied; a new epoch replaces them all; a torn-down vessel's go), `plugins/Nova.Client/FrameExchange.cs` (a `Separate`'s models when it is carried out), `plugins/Nova.Client/Aero/Atmospheres.cs` (`Ready`), `plugins/Nova.Client/Patches.cs` (Decision 6), `plugins/Nova.Client/Install.cs` (`SimulatedPart.parachute` into the module's fields; the canopy hidden on the prefab before the mesh report), `plugins/Nova.Client/TestHooks.cs` (op `aero`; `vessels` gains `chute`, `chute_state`)

**Interfaces:**
- Consumes: Task 16's `AeroEval` and `AeroProto`, Task 11a's `Atmospheres`, Task 14's proto, Task 15's `PartOutput.chute`, `chute_state`, `Canopy.max_deploy_q_pa` and `SimulatedPart.parachute`.
- `Models`: by part id, the latest `PartModel` from a model holding the part, with that model's vessel id, serial and `reference_length_m`; by vessel id, the latest `P.AeroModel` (for the hook). Adopted as Task 14's comments say; a lower serial is ignored.
- `Atmospheres.Ready`: false until a `SetAtmospheres` arrives after an accepted `InstallCheck` (the one after `Welcome` is keyed by the server's fixture bodies, not KSP's indices: Task 11a's carried note); `At` gives `Air.None` until then.
- Per physics step, in `NovaPartModule.FixedUpdate` after the gimbal is posed and before thrust, for a part with a model, not packed (AERO-5), with `part.Rigidbody` not null:
  - `rb = part.Rigidbody`; at the part's origin `p = part.transform.position`: `v = rb.GetPointVelocity(p) + Krakensbane.GetFrameVelocity()`, less `part.vessel.mainBody.getRFrmVel(p)` when `!FlightGlobals.RefFrameIsRotating`; flow velocity `part.transform.InverseTransformDirection(v)`, angular velocity `part.transform.InverseTransformDirection(rb.angularVelocity)`.
  - Air: `Atmospheres.At(part.vessel.mainBody, FlightGlobals.getAltitudeAtPos(p, part.vessel.mainBody))`, never KSP's `atmDensity`, `speedOfSound` or temperature (Decision 21).
  - `exhaust` = the part's `PartOutput.thrust_fraction`; `chute` = `PartOutput.chute` evaluated at `Planetarium.GetUniversalTime()`, clamped to 0..1; `alone` = `part.vessel.persistentId` (the server's id) differs from the model's vessel (Decision 11); Reynolds length the model's `reference_length_m`, or the part's `alone.reference_length_m` when alone.
  - Each `AppliedForce`: `part.AddForceAtPosition(part.transform.TransformDirection(force) / 1000, part.transform.TransformPoint(point))`. Wing state kept on the module, `steady = false`.
  - AERO-17, a parachute: where the chute share is above 0 and `½ρ|v|²` exceeds `Canopy.max_deploy_q_pa` (> 0), the part breaks off: `part.decouple()` (a root chute: each child decoupled from it). It is not a directive: `TrackStructure` finds the new KSP vessel and reports the split as for any break-up (§5.5).
- Patches (Decision 6), each with its reason in a comment as `Patches.cs` has for every patch: prefixes skipping `FlightIntegrator.ApplyAeroDrag` and `ApplyAeroLift` for a part with a model; postfixes on `CalculateAreaExposed` and `CalculateAreaRadiative` giving the model's areas; a postfix on `UpdateAerodynamics(Part)` setting `ShieldedFromAirstream` from the model and `angularDrag = 0` on `part.rb` where the part has one (a physicsless part shares its parent's body, whose own pass sets it). Stock's `ModuleLiftingSurface`, `ModuleControlSurface`, `ModuleDragModifier` and `ModuleParachute` are already removed with every module by `Install.TakeOver`.
- Canopy drawing (Decision 14): `Install.TakeOver` sets the `canopy_transform` object inactive on the prefab before `PartMeshes.Report` (stock's `ModuleParachute`, which hid it, is gone; else the stowed chute's shape is the open canopy). `NovaPartModule` shows it in `SEMI` and `FULL` only, holds `semi_animation` at its end in `SEMI` and samples `full_animation` at the chute ramp's progress from semi to full in `FULL` (sampled as `Pose` samples the deploy clip). Stock's `cap` object is not named by the definition and stays shown (a picture-only gap, Task 20).
- What stays on KSP's atmosphere: stock's part-thermal model (fed the model's areas, Decision 6), effects and stock's readouts.
- Test hook `aero` (active vessel; `vessel` optional): per simulated part, the model's vessel and serial, `alone`, the altitude and the air used, the flow (part axes), the forces applied this step in part axes and in the world, and the vessel's `P.AeroModel` as base64 protobuf (once per vessel), so the harness evaluates the same model in Rust (Task 19).

- [ ] **Step 1: Build.** `just client-build` → PASS; `just aero-cases` → ok.
- [ ] **Step 2: Run the existing scenarios** for regressions: `just harness-nova` (with `nova-attitude`, in orbit: no air, so its numbers must not move) and `just harness-nova-editor nova-editor-preview nova-editor-loadout nova-editor` → PASS. A check that changes only because stock's drag is gone and Nova's is applied (for instance `nova-burn`'s coast in the lower atmosphere, which leans on drag to keep the spent stage pressed to the upper) is adapted to what the model gives, with a comment in the scenario saying why; no tolerance is widened to hide a difference.
- [ ] **Step 3: Commit.** `feat(client): fly on the server's aerodynamic model; stock's drag and lift off for simulated parts`.

### Task 18: The scripted client flies on the model

*Revised 2026-12-17.* The scripted client now turns as a rigid body (`physics::turn`, `Client::actuation`), so the model's moment is used as well as its force: both enter `actuation` with the actuators', in the root's protocol axes. The model is in KSP's axes (Task 14), so the client converts at the boundary as Task 15a does. The scripted pilot still holds the engines' thrust straight up whatever the vessel's attitude (`integrate`); that stays, because the flight tests' ascents are written on it. With drag on, it means a vessel's path is decided by the vertical thrust and gravity plus the aerodynamic force at its actual attitude, and its attitude by the aerodynamic moment and its actuators: a stable craft (the dart) weathervanes into the airflow, an unstable one turns away unless SAS holds it, and the drag then grows with the angle. Tests that assert a figure on drag fly the dart (stable, with fins) or hold attitude with SAS; tests written for vacuum figures turn aero off. The fixture crafts without placements (`two-stage`, `probe`, …) have every part at the origin, a degenerate but valid shape: no test asserts aerodynamic figures on them. The stock slice is no use here: the server's tests run it on `stock-shaped/`, which has no model files, so its parts are unshaped. AERO-17's parachute clause is carried out here as in Task 17.

**Files:**
- Modify: `tools/scripted-client/Cargo.toml` (`nova-aero`), `tools/scripted-client/src/client.rs` (models from `Reconcile`, `Separate` and `SetAeroModel`, adopted as Task 14 says; the aerodynamic force and moment in `actuation`; wing states; the chute's break), `tools/scripted-client/src/physics.rs` (`to_ksp`, `from_ksp_polar`, `from_ksp_axial`: the swap), `tools/scripted-client/src/main.rs` (`--no-aero`), `server/nova-server/src/crafts.rs` (fixture craft `dart`, the layout of `tests/common/session.rs` `build_dart` without the solar panel, `placed` with rotations for the fins: a `placed_turned` beside `placed`; `build_dart` unchanged), existing flight tests that assert vacuum figures (`aero: false`, each with a comment naming why)
- Test: `server/nova-server/tests/flight.rs`, `server/nova-server/tests/attitude_flight.rs`

**Interfaces:**
- Consumes: `aero::model_from_proto`, `nova_aero::eval::{evaluate_part, Air, PartFlow, WingState}`, `aero::air` on `client.atmospheres` (the received tables, as KSP flies on them), `physics::Body::surface_velocity`.
- `ScriptedClient { aero: bool, .. }` (default true); `models: BTreeMap<u32 /*vessel*/, (u64, nova_aero::Model)>`; `wings: BTreeMap<u32 /*part*/, WingState>`.
- `fn aero_load(&mut self, v: &SimVessel, com: V3) -> (V3, V3)`: force and moment about `com`, root protocol axes, from the vessel's air velocity (`v.velocity − body.surface_velocity(v.position)` turned into root axes) and angular velocity. Per part: its rest pose relative to the vessel's first part in KSP's axes (from `org_pos`/`org_rot`, unswapped, as `aero::rest_pose` takes it); the flow at its origin in its own axes; `evaluate_part` with `alone` where the part's model is another vessel's (a piece the client broke off, before the server's model of it arrives; Decision 11); each force back through the pose, summed with its moment about `com` (in KSP axes), then into protocol axes: the force as a polar vector `(x, z, y)`, the moment as an axial one `−(x, z, y)`. `exhaust` from `PartOutput.thrust_fraction`, `chute` from `PartOutput.chute` at the client's UT. Zero when `aero` is off, the vessel is packed (AERO-5) or clamped to the pad, or there is no air.
- `actuation` adds the aerodynamic force to its root-axes force and the moment to its torque (so `integrate` turns the force into the inertial frame as it does RCS's, and `turn` takes the moment). `actuation` takes `&mut self` or returns the wing states to keep.
- A chute whose share is above 0 in dynamic pressure above its `Canopy.max_deploy_q_pa` breaks off with `break_joint` (AERO-17), reported as any break-up.

- [ ] **Step 1: Write the failing tests** in `tests/flight.rs`: `a_coasting_vessel_decelerates_by_its_model` (AERO-2: the dart launched, burnt out, coasting below 30 km: over one step the change in velocity less gravity's equals the model's force over the mass, the force evaluated independently in the test with `nova_aero::evaluate` on the received model at the reported state, to 1e-6 relative). `drag_lowers_the_apoapsis` (the dart with `aero: true` reaches a lower apoapsis than with `aero: false`). `a_stable_dart_turns_into_the_airflow` (AERO-14: the dart placed at 2 km and 200 m/s, the client turning it so that its axis is 10° off its path (the scripted client owns its physics state): the angle shrinks). `a_chute_brings_a_falling_probe_to_its_terminal_speed` (AERO-16: `chute-probe` placed descending through 3 km at 80 m/s (below its strength at semi-deployment), staged: below 500 m its speed is within 2 % of the speed where the model's drag at the received air there equals its weight, computed from the model, not a constant). `a_chute_opened_too_fast_breaks_off` (AERO-17: `chute-probe` staged at 8 km and 400 m/s: the chute leaves the probe as a vessel of its own, on the server too). `no_drag_on_rails` (AERO-5: a packed vessel's motion is the rails'). In `tests/attitude_flight.rs`: `sas_holds_against_an_aerodynamic_moment_four_steps_late` (CTL-10 with Task 15a: the `attitude` craft in air at a dynamic pressure where its model's moment at 5° is half its wheel's authority, worked out in the test from the model and `VESSEL_CONTROL`'s authority; SAS on, `answer_delay = 4`, kicked 5° off: it settles back without lasting oscillation as `sas_holds_after_kick` judges it).
- [ ] **Step 2: Run.** `just server-test` → FAIL.
- [ ] **Step 3: Implement.** Then run the whole `just server-test`: each flight test that now fails because it asserted a vacuum figure gets `aero: false` with a comment; any other failure is a finding to report, not a number to change.
- [ ] **Step 4: Run.** `just server-test` → PASS; `just ui-test-server` → PASS (the demonstration flight flies with drag).
- [ ] **Step 5: Commit.** `feat(scripted-client): aerodynamic force and moment from the server's model`.

### Task 19: KSP-in-the-loop: `nova-aero`

*Revised 2026-12-17.* Modelled on `nova-attitude` (`tools/ksp-harness/src/nova.rs`): its `motion()` (KSP's own motion through the C# evaluator, acceleration less gravity, turned into protocol axes), `until_ut`, `hold`, `switch` (SAS by stock's action group) and `nova op=vessels`, reused rather than copied (made `pub(crate)` where they are private). The slice climbs with SAS on: with stock's drag off and no fins it is not stable by itself, and the climb then also checks Task 15a's prediction live. The stand-in chute's strength is set above what the opening drop meets, and a second, fast drop checks that a chute opened too fast breaks off (AERO-17). The extracted attach nodes are compared by `nova-launch` against every simulated part KSP reports, so that scenario is not run on this clone.

**Files:**
- Create: `tools/ksp-harness/src/nova_aero.rs` (scenarios `nova-aero-drag`, `nova-aero-chute`), `tools/ksp-harness/fixtures/aero/parachuteSingle.toml` (stand-in definition, Decision 16: `stand_in = true`, `dry_mass_kg = 100`, the `[parachute]` of Task 8's example with `max_deploy_q_pa = 20000` and stock's names `semiDeploySmall`, `fullyDeploySmall`, `canopy`)
- Modify: `tools/ksp-harness/src/main.rs` (scenario registry), `tools/ksp-harness/src/nova.rs` (`motion`, `until_ut`, `hold`, `switch`, `eval_numbers` to `pub(crate)`), `server/nova-server/src/crafts.rs` (fixture craft `drop`: `probeCoreOcto.v2` with `parachuteSingle` on top, with `stack`, so it exists only where KSP has reported their nodes), `justfile` (`harness-nova-aero`: a clone with `nova_parts` and `parachuteSingle`, their definitions and the stand-in, running both scenarios)

**Interfaces:**
- Consumes: the `aero` and `vessels` test hooks (Task 17), `aero::model_from_proto`, `nova_aero::eval::evaluate_part`, `aero::air` on `Catalog::from_dirs(None, &[<clone>/GameData/Nova/Data]).atmospheres()` (as `nova_fleet.rs`'s air check reads it).

- [ ] **Step 1: Write the scenarios.** `nova-aero-drag`: the slice launched with SAS on (`switch`), burnt to 250 m/s, throttle cut; over the next 5 s, at 5 frames: (a) for every part, the force KSP applied (the `aero` hook, part axes) equals `evaluate_part` on the hook's model, flow and air, to 1e-6 relative (the C# port in situ); (b) the vessel's acceleration less gravity (`motion()`, after the 1 s it takes stock's smoothed figure to settle, as `hold` waits) equals Σ applied aerodynamic force over the server's mass within 5 % (any force stock still adds shows as a mismatch); (c) each part's air equals `aero::air` at the hook's altitude to 1e-12 relative (the C# atmosphere in situ; Decision 21); (d) during the climb SAS kept it within 10° of where it took hold (a sanity bound, not a design number; the angle is a metric); (e) no warning or error in the server's log (`finish`). `nova-aero-chute`: `drop` placed with `DevPlace` on a suborbital orbit descending through 8 km at 150 m/s, made active, flown; staged: `chute_state` `SEMI` above 1,000 m and `FULL` below, the canopy object active in KSP from `SEMI` on, and at 300 m the descent speed within 5 % of the speed where the model's drag in the server's air there equals the weight; then a second `drop` through 8 km at 450 m/s, staged: the chute breaks off (AERO-17: a new vessel on the server holding the chute, the probe flying on without it). If KSP or the server will not take a vessel placed on rails inside the atmosphere, stop and report it rather than change the approach.
- [ ] **Step 2: Run.** `just harness-nova-aero` → PASS (both).
- [ ] **Step 3: Run the rest once.** `just harness-nova` → PASS.
- [ ] **Step 4: Commit.** `test(harness): KSP flies on the server's aerodynamics; a parachute brings a probe down`.

### Task 20: Documentation and porting issues

**Files:**
- Modify: `CLAUDE.md` (a working rule "Aerodynamics is the server's" in the style of the others: the crate, the adapter, Decisions 0 (FAR's tuning is the reference; a craft is treated as well faired), 2, 4, 6, 11, 14 in a sentence each; the fixtures count (seventeen parts); the new recipes `aero-cases`, `harness-nova-aero`, `harness-far` (and `~/games/KSP-far`, the CKAN install with FAR); the server reading KSP's `.mu` files (Decisions 2, 20: KSP reports the assembly, `SendMeshes` for files the server cannot read, so a laptop server whose GameData lacks the models still works); the air (Decision 21) in the "Each fact has one source" rule (each body's atmosphere is Nova's, `data/Bodies`, one file per body, transcribed from stock; KSP reports none; `SetAtmospheres` gives it to the clients, which evaluate it as `nova_sim::atmosphere` does) and in the layout's `data/` line; `defs.rs`'s five kinds of file; layout lines for `server/ksp-mu`, `server/nova-aero`, `server/nova-server/src/meshes.rs`, `plugins/Nova.Client/Aero`, `plugins/Nova.AeroCases`), `specs/architecture.md` §5.8 only where it now says something the code does differently (state intent; do not record status)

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
  - **AERO-13** control surfaces, flaps and spoilers (`[wing.control]` is read and unused; no deflection in `PartOutput`; attitude allocation absent).
  - **AERO-17** aerodynamic loads breaking parts (`[aero] max_force_n`, `[wing] max_load_pa` unused; the client does not compare loads).
  - **AERO-20** flight figures (no vessel topic serves q, Mach, α, β, L/D, margin, loads).
  - **AERO-18** heating from the server's flow (stock's thermal model is fed the model's areas only, and reads KSP's own atmosphere, whose temperature has the day and latitude offsets Nova's air leaves out).
  - **AERO-4** a part between two shapes flies on its folded or extended model, not interpolated (architecture §5.8 "Until a new model arrives"); shapes for cargo bays and fairings (no such part has a definition).
  - **AERO-4** mesh assemblies are reported for the base variant only (architecture §5.8 "under each variant").
  - **AERO-3** FAR's per-part geometry overrides (`forceUseMeshes`, `forceUseColliders`, `ignoreForMainAxis`) and its fairing and drill cases have no counterpart (Decision 2: one rule for every part).
  - **AERO-19** presentation: `EDITOR_AERO` has no view in the UI (`specs/ui-design.md` has none; design open question 5).
  - **AERO-10** and **AERO-16**: no part in `data/` has a `[wing]` or `[parachute]` definition (the stock wings, fins, nose cones and parachutes of `tools/stock-census/README.md`'s Aero and Utility rows are the owner's to design).
  - Each figure of Task 13a's comparison still outside its tolerance after the owner's decisions, and each audit row the owner left open, one issue each, titled by the rule it touches.
  Before filing, `gh issue list --label porting --search AERO` and update an existing issue instead of duplicating.
- [ ] **Step 3: Verify.** `just test` → PASS; `just server-test` → PASS; `just aero-cases` → ok; `just client-build` → PASS; `python3 tools/check-specs.py` if it checks spec links → PASS.
- [ ] **Step 4: Commit.** `docs(aero): CLAUDE.md for the server's aerodynamics` (the issues are on GitHub, not in the commit).

---

## Phase 3 follow-ups (not in this plan; each a plan of its own)

- **Control surfaces (AERO-13):** `[wing.control]` taught; deflections from the server's attitude allocation in `PartOutput`; the model carries deflection derivatives per surface; the client rotates the surface's transform for the picture only; flaps and spoilers as topic commands; `Derivatives` gains control derivatives and the editor's analysis shows control authority.
- **Loads (AERO-17):** each part's load from the evaluated forces against `[aero] max_force_n` or `[wing] max_load_pa`, compared by the client, a break-up reported as any other.
- **Flight figures (AERO-20):** a `VESSEL_AERO` topic from the frame's kinematics and the model.
- **Heating (AERO-18)**, once decided.
- **Interpolation between shape states** and per-variant shapes (Task 20's issues).
