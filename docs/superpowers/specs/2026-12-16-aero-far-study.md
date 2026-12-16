# Ferram Aerospace Research: a study of its aerodynamics algorithms

Purpose: a clean-room description of FAR's mathematics, for an independent MIT-licensed reimplementation in Rust (Nova).
No FAR code is reproduced here. Everything is in our own words and equations, with `file:line` citations into the
source so that each claim can be checked.

Source studied: https://github.com/dkavolis/Ferram-Aerospace-Research at commit `79eb411b` (2026-12-09), cloned outside the repository and only read. It is a recent fork of FAR 0.17 "Maxwell" for KSP 1.12,
not plain upstream. Besides FAR proper it carries:
- per-thread "slot" scratch state, so that the editor's analyses can run in parallel;
- vessel snapshots for trajectory predictors;
- a "whole-wing aspect ratio" extension (§5.F.4);
- a GPU "Exposure" renderer (§1.9).

Comments in the code cite "issue 198" and "the test suite's coverage run". The source was only read: nothing in it was
built or run.

## Abbreviations

Paths are relative to `FerramAerospaceResearch/` unless stated otherwise.

| Short form | File |
|---|---|
| `VA` | `FARAeroComponents/VehicleAerodynamics.cs` (cross-sections to aero sections, body drag curves) |
| `AS` | `FARAeroComponents/FARAeroSection.cs` (per-frame body forces) |
| `APM` | `FARAeroComponents/FARAeroPartModule.cs` |
| `FVA` | `FARAeroComponents/FARVesselAero.cs` |
| `MFI` | `FARAeroComponents/ModularFlightIntegratorRegisterer.cs` |
| `VV` | `FARPartGeometry/VehicleVoxel.cs` |
| `AU` | `FARAeroUtil.cs` |
| `FC` | `FARFloatCurve.cs` |
| `WAM` | `LEGACYferram4/FARWingAerodynamicModel.cs` |
| `WI` | `LEGACYferram4/FARWingInteraction.cs` |
| `CS` | `LEGACYferram4/FARControllableSurface.cs` |
| `BA` | `LEGACYferram4/FARBaseAerodynamics.cs` |
| `SDC` | `FARGUI/FAREditorGUI/Simulation/StabilityDerivCalculator.cs` |
| `ICS` | `FARGUI/FAREditorGUI/Simulation/InstantConditionSim.cs` |
| `SDS` | `FARGUI/FAREditorGUI/Simulation/StabilityDerivApproxSim.cs` |
| `RK` | `FARGUI/FAREditorGUI/Simulation/RungeKutta.cs` |
| `CFG` | `GameData/FerramAerospaceResearch/FerramAerospaceResearch.cfg` |

## Markers

- **(unsure)**: our reading may be wrong.
- **(bug?)**: the code appears not to do what its own comments say.

## Overall architecture

FAR models two separate things:

1. **Bodies** (every part, wings included) through a voxel model of the whole vessel. The vessel is voxelised and
   sliced along a main axis into cross-sections. Each slice becomes an "aero section", which carries:
   - Mach-dependent axial force curves;
   - a slender-body (Jorgensen-type) normal force;
   - an Allen–Perkins viscous crossflow term;
   - moment and damping coefficients.

   The sections are rebuilt only when the geometry changes. Each physics frame, a section is evaluated once per part
   it touches. Its force is shared out among those parts by their exposed voxel faces.
2. **Lifting surfaces** through the "legacy" per-panel wing model (`LEGACYferram4`). Each wing or control-surface
   panel is a lifting-line-style element with:
   - DATCOM lift slopes;
   - a supersonic shock-expansion model;
   - stall with hysteresis;
   - neighbour interactions found by raycasts.

   It applies its own force at its own aerodynamic centre.

Wing parts get **both** models: their voxels take part in the body sections, and the panel model adds lift and drag
on top. Evidence:
- wings are only excluded from choosing the main axis (`VA:495-504`);
- any part with a `FARAeroPartModule` takes a share of a section's force (`VA:1487-1508`);
- the flight force context applies it without checking for wings (`FARAeroComponents/FlightForceContext.cs`).

Forces are computed as "force per unit dynamic pressure" (m²). KSP's per-part dynamic pressure in kPa then scales them,
so forces come out in kN (`MFI:166-193`, `APM:567-573`).

## 1. Voxelisation

Subsections 1.1 to 1.6 follow the order of the question. Inside them, a bare "§n.m" cross-reference means §1.n.m, except that §7 means §2.1 and §8 means §1.10.

### 1.1 What geometry is read

#### 1.1.1 Who has geometry
- Every part except launch clamps gets a `GeometryPartModule` and `FARAeroPartModule` by ModuleManager (`GameData/FerramAerospaceResearch/_FARPartModule.cfg:1-12`). EVA kerbals and flags get one added at runtime by the vessel module (`FARAeroComponents/FARVesselAero.cs:172-179`).
- A part with no collider is skipped entirely unless it is a wheel, an EVA kerbal or a flag (`FARPartGeometry/GeometryPartModule.cs:251-255`).
- EVA kerbals and flags are not meshed at all: each is replaced by a box 0.5 × 0.8 × 0.5 m centred on the part origin (`GeometryPartModule.cs:830-837`, `1032-1035`).

#### 1.1.2 Which transforms are considered
Start: every Transform under the part's model (`PartGeometryExtensions.cs:183-198`), plus, for asteroids, the procedural asteroid's whole child hierarchy found by reflection (third private field of `ModuleAsteroid`) (`PartGeometryExtensions.cs:191-192`, `200-216`).

Removed (in this order):
1. **Module exception list** (`Settings/FARPartModuleTransformExceptions.cs:45-63`; data in `GameData/.../FARPartModuleTransformExceptions.cfg:1-36`): for each configured (module name, list of names), if the part has that module, each name is read either as the name of a string field on the module (whose value is a transform name, e.g. `ModuleParachute.canopyName`) or as a transform name directly. Shipped entries: parachute canopies (stock and RealChute), Firespitter propeller blades/rotor discs, a USI warp bubble.
2. **Inactive GameObjects** (`activeInHierarchy == false`) (`FARPartModuleTransformExceptions.cs:65-73`). This is how part variants are handled: KSP deactivates the variant's unused model transforms, so they vanish from the list. In flight, mesh gathering waits until `vessel.HoldPhysics` is false so that variant-unused transforms are already disabled (`GeometryPartModule.cs:263-276`).
3. **Tags** "ladder" and "airlock" (case-insensitive) (`FARPartModuleTransformExceptions.cs:75-77`).
4. **Per-part config** `ignoreTransform = <name>` (repeatable) (`GeometryPartModule.cs:384-390`, `1061`).
5. **Layer**: transforms on Unity layer "TransparentFX" are ignored; also ignored if the *prefab's* transform of the same name is on that layer (handles parts whose live layer was changed) (`GeometryPartModule.cs:392-408`).
- `unignoreTransform = <name>` overrides 4 and 5 and also the "needs a renderer" rule below (`GeometryPartModule.cs:386-387`, `795`).

#### 1.1.3 Meshes vs colliders (per part)
`CreateMeshListFromTransforms` (`GeometryPartModule.cs:824-936`):
- Compute two AABBs in the part's own frame: the **renderer bounds** (all MeshFilter/SkinnedMesh/MeshCollider mesh bounds, TransparentFX MeshFilters excluded; `PartGeometryExtensions.cs:64-115`) and the **collider bounds** (MeshCollider and BoxCollider bounds; `PartGeometryExtensions.cs:148-181`).
- **Use colliders** when (`GeometryPartModule.cs:850-856`):
  `forceUseColliders` OR part is a fairing (stock procedural fairing or `ProceduralFairingSide`) OR part is a drill (`ModuleAsteroidDrill`/`ModuleResourceHarvester`) OR
  (renderer footprint `Rx·Rz < 1.6 · Cx·Cz` AND renderer height `Ry < 1.2 · Cy` AND |renderer centre − collider centre| < 0.3 m),
  AND NOT `forceUseMeshes`.
  In words: colliders are trusted if they roughly cover the visible mesh (footprint within 60 %, height within 20 %, centres within 0.3 m).
- Collider geometry (`GeometryPartModule.cs:749-782`): a MeshCollider contributes **the MeshFilter's mesh on the same transform** if there is one (comment: the collider's own shared mesh "does not contain all the triangles or verts"), else the collider's mesh. A BoxCollider becomes a 12-triangle box (`938-1030`). Sphere and capsule colliders are ignored.
- **Use visible meshes** when no collider was found, or `forceUseMeshes`, or the part is a fairing, and the part is not a drill (`903`, `920`). So fairings get **both** collider and visible meshes; drills get colliders only.
- Visible mesh per transform (`GeometryPartModule.cs:784-822`): a MeshFilter's shared mesh, but only if the transform also has a MeshRenderer (unless `ignoreIfNoRenderer = false` or the transform is unignored; default `ignoreIfNoRenderer = true`, `82`). Otherwise a SkinnedMeshRenderer is **baked** into a temporary mesh (current pose) and flagged skinned.
- Defaults (`GeometryPartModule.cs:75-84`): forceUseColliders false, forceUseMeshes false, ignoreForMainAxis false, ignoreIfNoRenderer true, rebuildOnAnimation false. Config is read in the editor/prefab load only; flight copies the prefab's config (`1048-1063`, `246-249`).
- Shipped overrides (`GameData/.../FARVoxelGeometryOverrides.cfg`): 25 parts forced to meshes (Mk3 adapters etc.), one to colliders (procedural tanks), `ignoreForMainAxis` for structural panels, landing gear/wheels, IR parts, `HeatShield0` (`:215-262`), `rebuildOnAnimation` for the inflatable heat shield (`:32-38`).

#### 1.1.4 Engine shrouds (ModuleJettison)
(`GeometryPartModule.cs:870-916`) Every jettison transform's name is collected (with part variants, `jettisonName` is a comma-separated list of names). Each jettison transform that is not jettisoned and is active is added as a visible mesh; then the general visible-mesh pass skips every transform whose name is in that set (so shrouds are counted once, and a jettisoned one not at all). Note the shroud is added as a visible mesh even when the part otherwise uses colliders.

#### 1.1.5 Transforming to the vessel frame
`GeometryMesh` (`GeometryMesh.cs:74-142`): stores the mesh-local vertices, and the vertices transformed by `M = worldToVessel · meshLocalToWorld`. For skinned meshes `meshLocalToWorld` is position+rotation only, unit scale (`156-162`), because baking already applied scale. A per-mesh AABB in the vessel frame is the transform of the 8 local-bounds corners (`216-250`). NaN/∞ vertices or bounds mark the mesh invalid (`111-136`).
- **Mirrored parts** set `invertXYZ = −1` (else +1) (`138-141`); this flips the inside/outside sign during rasterisation (§3.3), compensating for reversed triangle winding.
- `gameObjectActiveInHierarchy` is cached at construction because worker threads cannot query Unity (`65-66`, `117`). The voxeliser skips meshes whose cached flag is false (`VehicleVoxel.cs:342`, `1686`, `1708`).

#### 1.1.6 Part bounds and readiness
- `overallMeshBounds` (vessel frame) and `localMeshBounds` (part frame) are unions of the valid meshes' AABBs (`GeometryPartModule.cs:411-456`), computed in `FixedUpdate` once no mesh re-transform is pending (`299-316`). Side effect: every stock drag cube of the part is given `localMeshBounds`' size and centre (`305-313`) (not needed for a reimplementation).
- `Ready` = mesh data built AND `Start` ran AND `OnStart` ran (`148-151`). The vessel defers voxelisation until every module is Ready (`FARVesselAero.cs:905-922`).
- Rebuild (`RebuildAllMeshData`, `GeometryPartModule.cs:339-382`): gather transforms, build mesh list, create GeometryMesh objects, publish the list atomically (comment: a worker thread may be enumerating the old one, `356-357`). Meshes with zero vertices are dropped (`366-372`).
- Re-transform only (`UpdateTransformMatrixList`, `691-737`; `GeometryMesh.TransformBasis`, `GeometryMesh.cs:164-204`): re-read each mesh transform's world matrix and re-transform the stored local vertices; meshes whose transform has been destroyed are dropped. Cross-section adjusters are re-transformed too.
- In the editor, mesh building waits until the part is placed (not held) and is in the ship (`GeometryPartModule.cs:278-297`); a part picked up (TransparentFX layer) does not invalidate the previous voxelisation (`329-337`).

#### 1.1.7 Animations
- At `Start`, the module collects `AnimationState`s named by string fields `animationName`, `animationStateName`, `animName`, `deployAnimationName` on any of the part's modules (`GeometryPartModule.cs:458-496`). A module listed in `FARAnimOverrides` with that field name is **skipped** (`479-480`; data `GameData/.../FARAnimOverrides.cfg`: throttle animations, lights, B9/AJE effects), i.e. the list excludes cosmetic animations.
- Polling (`CheckAnimations`, `627-666`, called from `FixedUpdate` `318-319`): every 31st physics tick, each tracked state whose `time` moved more than 1e-4 since the last poll triggers an update. Then either a full mesh rebuild (`rebuildOnAnimation`) or just a re-transform of the existing meshes, and in both cases a voxel update request to the vessel (`AnimationVoxelUpdate` message) or editor (`677-683`).
- Consequence (my inference): the re-transform path handles **rigid** animated transforms (doors, panels, gear) but not skinned/deforming meshes, whose baked vertices stay as they were; that is why the inflatable heat shield is configured to rebuild.
- Cargo bays have **no special code** (no `ModuleCargoBay` reference anywhere): a bay's door animation is an ordinary tracked animation; opening the doors moves the door meshes, the shell gets a gap, and the solid fill (§3.4) then leaks into the bay, exposing the payload.

#### 1.1.8 Geometry updaters (`FARPartGeometry/GeometryModification/`)
Run before each voxelisation, for every module (`FARVesselAero.cs:802-806`, `EditorGUI.cs:555-559`, `GeometryPartModule.cs:591-599`):
- **Compound parts** (struts, fuel lines): full rebuild if the attach state or target changed, or the target is no longer in the vessel/ship (`CompoundPartGeoUpdater.cs:62-82`).
- **Stock procedural fairings** (`StockProcFairingGeoUpdater.cs`): editor: forces every panel to the non-exploded, opaque state with colliders active (so the editor's exploded view does not corrupt the voxels), and rebuilds if the panel count or any panel's bounds changed (`83-123`). Flight: nothing per tick; instead a static subscription to `onFairingsDeployed` rebuilds the part's meshes and requests a revoxel (`64-68`, `127-132`).
- **ModuleJettison** (engine shrouds): rebuild when the shroud's visibility (active and not jettisoned) changes (`StockJettisonTransformGeoUpdater.cs:65-85`).
- **Asteroids**: rebuild once on the first flight update (`StockProcAsteroidGeoUpdater.cs:65-73`).

#### 1.1.9 Intakes and air-breathing engines (cross-section adjusters)
Not part of the voxel geometry itself but they set voxel ownership priority (§3.5) and post-correct the area curve (§7.6). Set up in `GeometryPartModule.cs:533-589`:
- Intake (`ModuleResourceIntake`, or AJE's `AJEInlet`) **and** an engine module on the same part → `IntegratedIntakeEngineCrossSectionAdjuster`.
- Intake alone → `IntakeCrossSectionAdjuster`.
- Engine alone, air-breathing (AJE jet, or any propellant named `IntakeAir`) → `AirbreathingEngineCrossSectionAdjuster`.
- Intake area = 100 × the intake module's `area` (`IntakeCrossSectionAdjuster.cs:52`, `203`; `IntegratedIntakeEngineCrossSectionAdjuster.cs:52`, `176`). Engine exit area = −π·((e_x + e_z)/2)², with e the part's collider-bounds half-extents (`AirbreathingEngineCrossSectionAdjuster.cs:75-81`; note the bounds are taken in the identity basis, i.e. world axes, which looks unintended).
- An adjuster is active for the vessel's main axis `a` if `a · f > 0.9` (or `−a · f > 0.9`, sign −1), with `f` the intake's forward (+Z of its transform) or the engine's reversed thrust direction, in the vessel frame (`GeometryPartModule.cs:601-625`; `...Adjuster.cs` `AreaRemovedFromCrossSection(Vector3)`).
- Side-mounted intakes: the first stack node lying forward of the intake gives a threshold area −π(0.625·size)² (size 0 → 0.5) (`IntakeCrossSectionAdjuster.cs:178-196`). An intake whose occlusion node is attached removes nothing (`IntakeCrossSectionAdjuster.cs:90-95`).

---

### 1.2 Voxel size, grid and storage

#### 1.2.1 Target voxel count (settings)
`FARVoxelSettings` defaults (`FARSettingsScenarioModule.cs:358-367`): **250 000** voxels for a controllable vessel, **20 000** for debris, **80** minimum physics ticks between voxelisations, **8-bit sub-voxels on** (`useHigherResVoxelPoints = true`). GUI fallbacks if a negative number is typed: 100 000 / 5 000 / 80 (`:276-291`).
Choice per vessel (`FARVesselAero.cs:944-950`): non-commandable vessel → 20 000 if it has ≥ 2 parts, **200** if it is a single part; commandable → 250 000. The editor always uses the controllable count (`EditorGUI.cs:540-544`).

#### 1.2.2 Size formula (`VehicleVoxel.cs:178-297`)
1. `B` = union of all valid modules' `overallMeshBounds` (vessel frame). `B_fixed` = the same union **excluding wheel parts** (`ModuleWheelBase` or `KSPWheelBase`, `157-161`), so deploying gear does not change `h` or shift the lattice (comment `187-189`, `253-255`). If `B_fixed` is empty/degenerate, use `B` (`244-247`).
2. `V_fixed = ∏ size(B_fixed)`; `h = (V_fixed / N)^{1/3}` where N is the target count (`249-251`). There is **no min/max clamp on h** (only the memory gate below).
3. Centre `c` = centre of `B_fixed` (or of `B` if the two volumes are equal), **snapped to the h-lattice**: `c_a ← round(c_a/h)·h` for each axis (`256-259`).
4. Half-span per axis to cover all of `B` from `c`: `s_a = 2·max(B.max_a − c_a, c_a − B.min_a)` (`260-262`).
5. Chunks per axis: `n_a = ceil(s_a / (8h)) + 2` (`264-268`). Cells per axis `8·n_a` (`281-283`).
6. Grid extents `E_a = 4·n_a·h` (half-size); lower corner `C = c − E`; grid `Bounds` = (c, 2E) (`286-295`).
Because `c` is a multiple of `h` and `E_a = 4 n_a h`, the corner `C` and every voxel position `C + i·h` lie on the global lattice `h·ℤ³` of the vessel frame: small changes that keep `h` keep voxels aligned. Note that "+2 chunks" means at least ~8 empty cells of padding each side, which the solid fill and boundary tests rely on.
- `Volume` (reported) = ∏ size(B) of the full bounds (`236`).

#### 1.2.3 Chunks
- A **chunk** is 8 × 8 × 8 = 512 voxels (`VoxelChunk.cs:92`). The grid is a dense 3-D array of chunk references, null where nothing was ever written (`VehicleVoxel.cs:297`); chunks are created lazily on first write (`1457-1494`, `1539-1576`, `1578-1621`).
- Voxel addressing: global linear key `g = i + 8j + 64k`; a chunk whose base cell is (i₀, j₀, k₀) (multiples of 8) stores `offset = i₀ + 8 j₀ + 64 k₀`, so local index = `g − offset` = `(i−i₀) + 8(j−j₀) + 64(k−k₀)` (`VoxelChunk.cs:91`, `141`). Chunk of cell = `(i>>3, j>>3, k>>3)`.
- Each voxel is a `PartSizePair` object: owner part, the owner's claim depth byte (`ownerLocation`), and six fill bytes (8-bit) or three bytes with two nibbles each (4-bit) (`PartSizePair.cs:47-62`, `PartSizePair8Bit.cs:52-53`, `PartSizePair4Bit.cs:54`).

#### 1.2.4 Partial-fill encoding (the "size" of a voxel)
For each grid axis there are two directed fill values, "UP" and "DOWN", each 0..L (`PartSizePair8Bit.cs`, `PartSizePair4Bit.cs`). Writes keep the **maximum** per slot (`SetPlaneLocation`, 8-bit `120-214`, 4-bit `120-246`). `FILL_VOXEL` raises all six slots to the given value.

Occupied fraction (`GetSize`, 8-bit `63-94`, 4-bit `63-94`):
- per axis `t_a = up_a + down_a`; if `t_a > L` then `t_a ← t_a − L`.
- if `t_x = t_y = t_z = 0` → size 0 (empty).
- otherwise a zero `t_x` or `t_z` means "no surface cuts this voxel across that axis" and becomes `L`;
- **`t_y` is always replaced by `L`** (comment: "quick solution; always full in flight direction").
- `size = t_x · L · t_z / L³` ∈ (0, 1].
Interpretation (my reading): `up` and `down` are the fractions of the cell lying on the solid side of a surface crossing it, measured from either face. If both are present and sum above L, the solid is taken to be their **overlap** (a thin wall whose two faces cross the same cell, thickness `up+down−L`); if they sum to ≤ L, the two solid pieces are taken as **disjoint** slabs and added. A full cell has up = down = L → t = L.
Consequence: partial fill only ever reduces area across **x and z**, which is right for sections perpendicular to y (rockets) and only approximate for other main axes.
- `SetFilledSides` (`PartSizePair8Bit.cs:96-117`): a side whose neighbour voxel is occupied is set to L. It is called **during cross-section extraction** (`VehicleVoxel.cs:1381`), so voxels with an occupied neighbour on a side are treated as full across that side: partial fill survives only at the true surface. (This mutates the grid while reading it.)
- 4-bit mode has the same semantics with L = 15 (`PartSizePair4Bit.cs:49-52`). The pool's chunks remember their format; changing the setting discards them (`VehicleVoxel.cs:140-145`, `427-429`).

#### 1.2.5 Memory pooling (`VehicleVoxel.cs:60-71`, `118-154`, `397-435`)
- Pool size `Q = ceil(N_controllable × 0.034375)` chunks (comment "2.2 / 64"; 8 594 for the default 250 000), pre-allocated at setup; hard cap on chunks in use `A = ceil(1.5·Q)`.
- Before building, the voxel reserves its **dense worst case** `n_x·n_y·n_z` chunks against the global `chunksInUse` counter, blocking (monitor wait) while `chunksInUse ≥ A` (`270-279`); release subtracts it and wakes waiters (`397-413`). A guard ignores a second release of the same voxel (`401-408`).
- Chunks are popped from the pool when a cell is first written, or freshly allocated if the pool is empty; on release each chunk is cleared and pushed back while the pool is below Q (`415-435`).
- Sweep planes for the solid fill (2-D arrays of sweep points) are pooled too: 8 of them, grown to `xCells × zCells` on demand (`60`, `127-134`, `2334-2376`).
- In flight the voxel grid is released as soon as the cross-sections are extracted, unless debug voxels are on (`FARAeroComponents/VehicleAerodynamics.cs:447-453`). Only the cross-section array is kept.

---

### 1.3 Rasterisation and fill

#### 1.3.1 Order and inputs
`BuildVoxel` (`VehicleVoxel.cs:330-388`): shell rasterisation of every triangle of every valid, active mesh of every module, then (if `solidify`) the interior fill. Single-threaded order is the module list order (`337-344`); the comment about children first is stale (ownership is order-independent now, §3.5).

#### 1.3.2 Triangle plane and dominant axis (`VehicleVoxel.cs:1773-1798`, `2261-2276`)
For triangle (p₁,p₂,p₃) in the vessel frame: `n = (p₂−p₁) × (p₃−p₁)` (unnormalised), and the plane in **index space** is `n·q + w = 0` with `w = n·(C − p₁)/h`. Degenerate triangles (|n_x|+|n_y|+|n_z| ≈ 0, NaN, ∞) are silently skipped (`1787-1790`).
Projection axis = largest |normal component|: Z if `|n_z| ≥ |n_y|` and `|n_z| ≥ 0.999|n_x|`; else X if `|n_x| > |n_z|` and `|n_x| ≥ |n_y|`; else Y (`1792-1797`).

#### 1.3.3 One voxel per column (`VoxelShellTrianglePerpX`, `1800-1936`; Y `1938-2077`; Z `2079-2217`, identical up to axis permutation — verified by diffing)
Taking X as the dominant axis (columns along X, the triangle projected onto the YZ plane):
1. Vertices to index space `q_m = (p_m − C)/h`; `e₁ = q₂−q₁`, `e₂ = q₃−q₁`.
2. Inside sign `σ = −sign((e₁ × e₂)_x) · invertXYZ` (`1816`).
3. 2-D barycentric setup in (y,z): `d11 = e₁·e₁`, `d12 = e₁·e₂`, `d22 = e₂·e₂` (2-D dots), `D = 1/(d11 d22 − d12²)` (`1818-1822`).
4. Column range: `j ∈ [trunc(min y) − 1, ceil(max y) + 1]`, same for k, clamped to the grid (`1824-1836`). (`trunc(x−1)` here, which equals floor−1 for positive x.)
5. For each column (j,k): `t = (0,j,k) − q₁`; `u = (d22 (e₁·t) − d12 (e₂·t)) D`, `v = (d11 (e₂·t) − d12 (e₁·t)) D` (2-D dots) (`1843-1849`).
   Plane crossing `x* = −(n_y j + n_z k + w)/n_x`; voxel `i = round(x*)`; skip if outside the grid (`1851-1854`). Voxel centres are at integer indices, i.e. cell i spans [i−½, i+½].
6. Fill fraction of the cell on the inside of the plane: `f = (i − x*)·σ + ½` ∈ [0,1] (`1864`). Slot = X_UP if σ ≤ 0 else X_DOWN (`1873`).
   - **Inside the triangle** (u ≥ 0, v ≥ 0, u+v ≤ 1): store `ceil(clamp(f·L, 0, L))` (`1862-1877`).
   - **Near a vertex**: with `R_C = 0.5` (index units, `62`) and 3-D distances from the column point (now at x = i) to each vertex, the tests are: (u+v < ½ and |t₁| ≤ R_C) or ((u < ½ or u+v > ½) and |t₂| ≤ R_C) or ((v < ½ or u+v > ½) and |t₃| ≤ R_C). Store `ceil(clamp(f·L/4, 0, L))` (`1879-1898`).
   - **Near an edge**: distance from the column point to each edge segment in turn (p₁p₂, p₁p₃, p₂p₃); `DistanceFromSide` returns the perpendicular distance if the projection falls within the segment, else 1 (`2219-2234`). First edge with distance d ≤ R_C wins; store `ceil(clamp(f·L·(R_C − d), 0, L))` (`1900-1934`).
   - The vertex and edge rules are an anti-aliasing / gap-closing heuristic: they mark cells just outside the triangle's projected footprint with a reduced fill so that adjacent triangles meeting at shared edges leave no holes, and thin sliver triangles still produce something. Edge cells get at most half the fill, vertex cells a quarter.
7. Write with `SetVoxelPoint(i,j,k, part, slot, value)` (`1578-1621`): chunk allocation under a lock on the chunk array; the voxel update under a lock on the chunk's array (`VoxelChunk.cs:189-202`).
Because the dominant axis has the largest normal component, the surface's slope against the column direction is ≤ 1 in both in-plane axes, so one voxel per column yields a surface without gaps along the column axis (standard "dominant-axis" surface voxelisation).

#### 1.3.4 Interior fill: sweep-plane 2-D flood (`SolidifyVoxel`/`SolidifyLoop`, `2313-2545`)
The grid is swept slice by slice along **j (the Y index)**, carrying a persistent 2-D array of *sweep points*, one per (i,k) column, each with a mark, a part, and `jLastInactive` (`2547-2581`). Marks: VoxelShell, VoxelShellPreviouslyInterior, Active, ActivePassedThroughInternalShell, InactiveInterior, Clear.
Per slice j:
1. **Update from the slice** (`2401-2453`). For each column with voxel owner `p` at (i,j,k):
   - no sweep point yet: create one (mark VoxelShell, part p, `jLastInactive = j`) if `p` exists, else leave the column empty (never-touched columns count as **outside**);
   - point exists, slice empty here: a VoxelShell point becomes **Active**; a VoxelShellPreviouslyInterior point becomes **ActivePassedThroughInternalShell**; both go on the active list. Points already interior/clear are left as they are.
   - point exists, slice occupied here, and the point is not already a shell: drop it from the interior set; mark VoxelShell if it was Clear, else VoxelShellPreviouslyInterior; set part = p and `jLastInactive = j`.
2. **Resolve active points** (`2455-2535`), a BFS within the slice over the growing active list. For each active point look at its 4 neighbours (±i, ±k). If any neighbour is missing (no sweep point) or Clear, the point is **outside**: mark it Clear (part cleared), and re-activate every neighbour that is InactiveInterior (append to the active list). Otherwise it is **interior**: mark InactiveInterior and add it to the interior set; if it had passed through an internal shell, first **fill the shell cells it crossed** to full size (size only, owner unchanged): j from `jLastInactive` up to the current slice (sweeping up), or from the previous slice down to `jLastInactive` (sweeping down) (`2500-2530`). Comment: this keeps internal part boundaries inside cargo bays from making "dips in cross-section".
3. **Fill** (`2539-2544`): every point in the interior set fills voxel (i,j,k) as full (`FILL_VOXEL`, value L) and **owned by the point's part**, i.e. the part of the last shell crossed in that column along the sweep.
Properties (my analysis):
- For a watertight shell this is correct: every column entering the interior from the grid's (empty) ends crosses the shell first, so it has a sweep point; the 2-D flood marks as outside every empty point 4-connected to a never-touched or Clear column. A shell that is not 4-connected in a slice leaks, and the region becomes outside.
- Interior voxels are attributed to the nearest shell part *along the sweep direction*, not to the part that encloses them in 3-D.
- Neighbour range checks use `i−1 > 0` / `k−1 > 0` instead of `≥ 0` (`2463`, `2471`): cells at index 1 treat index 0 as missing. Harmless given the ≥ 8-cell padding, but a reimplementation should use ≥ 0.
- `ductingParts` is only ever set false (`2495`, `2532`, `2578`): the "ducting" branch (`2502-2515`) is dead; it would have filled the shell voxels with the part as owner.
- The comment on `2339`/`2364-2369` labels the directions "back to front"/"front to back" (y up = front for a rocket).

#### 1.3.5 Which part owns a voxel (`VoxelChunk.cs:223-264`, priorities `VehicleVoxel.cs:309-328`)
Every write that names a part is a *claim* (part, depth = the byte value written). The voxel keeps one owner:
- the same part again: the owner's depth becomes the max of old and new;
- otherwise the new claim wins if the voxel has no owner, or by lexicographic comparison: **higher priority**, then **larger depth** (reaches further into the cell), then **earlier in the vessel's part list** (the module list order at voxelisation, `VehicleVoxel.cs:231`).
This makes ownership independent of thread scheduling (comment `VoxelChunk.cs:230-232`, "issue 198"). Note the fill bytes (size) are maxed regardless of who owns the voxel (`226`): **size is the union of all parts' claims, ownership is the best single claim**.
Priority levels:
- `+∞` (int max): part has a cross-section adjuster with nonzero max area (intakes, air-breathing engines);
- 3: procedural fairing (stock `ModuleProceduralFairing` or `ProceduralFairingSide`);
- 2: `ProceduralFairingBase`;
- 1: control surfaces, RCS, engines;
- −1: everything else; parts with no priority entry rank lowest (`VoxelChunk.cs:55`, `248-251`).
Solid-fill claims use depth L, so they beat shell claims of equal priority (but they only ever write empty cells, §3.4 step 1).

#### 1.3.6 How partial occupancy is estimated, in summary
Only surface cells get partial values, from the exact plane crossing within the cell along the triangle's dominant axis (§3.3 step 6), one directed fraction per axis and side, maxed over triangles; a cell's area weight is then `t_x·t_z/L²` with the y fraction ignored (§2.4), and any side with an occupied neighbour is promoted to full at extraction time.

---

### 1.4 Cargo bays, fairings, shielding

- **There is no explicit "is this part inside" test and no 3-D flood fill from the outside.** Enclosure comes from the slice-wise solid fill (§3.4): if a bay/fairing shell is closed, its interior (and the payload's surroundings) becomes solid voxels.
- **Shielding is derived from exposure in the cross-sections** (`DetermineIfPartGetsForcesAndAreas`, `VehicleVoxel.cs:1289-1383`): while extracting each section, for every occupied voxel the six face neighbours are tested for occupancy (size > 0; outside the grid counts as empty). Each empty neighbour adds `h²` to that part's side area for the corresponding face (iP/iN/jP/jN/kP/kN) and 1 to `exposedAreaCount`. A part enters a section's `partSideAreaValues` only once one of its voxels in that section has an exposed face; after that, each further voxel of the part in that section increments `crossSectionalAreaCount` whether exposed or not (`1301-1379`; my reading of the `partGetsForces` flag: it starts false only when the part is not yet in the dictionary).
- After all sections are processed, any part whose aero module never appeared in any section is "unused" (`VehicleAerodynamics.cs:1608-1624`) and is marked shielded on the main thread (`FARVesselAero.cs:238-248`): `FARAeroPartModule.SetShielded(true)` sets stock's `ShieldedFromAirstream`, adds a stock shield and zeroes its forces (`FARAeroPartModule.cs:266-281`). Parts that did appear are unshielded and get their projected areas from the summed side areas (`VehicleAerodynamics.cs:1481-1506`, `1583-1589`).
- So a payload inside a closed fairing/bay: its own shell voxels are surrounded by occupied voxels (bay interior is filled), so it has no exposed faces → shielded. Opening the doors (animation, §1.7) or deploying the fairing (event, §1.8) breaks the shell, the fill leaks, the payload's faces become exposed.
- Fairings get priority 3/2 (§3.5) so where a fairing's shell and the payload's shell share cells, the fairing owns them.
- Caveat: exposure is judged per section along the main axis (each voxel visited once per section it falls into), but the neighbour test itself is a full 6-neighbour test in the grid, so it is effectively a 3-D surface test.

---

### 1.5 Threading

- **Dedicated voxelisation threads**: `VoxelizationThreadpool` starts 8 threads (`FARThreading/VoxelizationThreadpool.cs:55`, `73-86`) that take whole-vessel voxelisation jobs from a queue (`107-134`). Its stated purpose (`52`): keep the .NET ThreadPool from being choked by top-level jobs that then block waiting on their own sub-jobs (which would deadlock at the pool's thread limit).
- **A main-thread task queue** (`136-176`): workers block until the main thread runs their action in `ExecuteMainThreadTasks`, called from the flight addon's and editor GUI's `Update` (`FARKSPAddonFlightScene.cs:69`, `EditorGUI.cs:452`). In debug builds `RunInMainThread` is set (`FARKSPAddonFlightScene.cs:58`) and even mesh enumeration is marshalled to the main thread (`VehicleVoxel.cs:1671-1693`).
- **Per vessel**: `TryVoxelUpdate` (main thread, `VehicleAerodynamics.cs:362-416`) refuses if a voxelisation is running or the object's lock is held; it snapshots matrices and part transforms, re-transforms all meshes (`UpdateTransformMatrixList`), computes the main axis (§7.1), releases the old grid, sets `Voxelizing` and queues `CreateVoxel`. `CreateVoxel` (worker, `420-465`) builds the grid, extracts cross-sections, computes aero data, releases the grid in flight, clears the flag.
- **Inside one voxelisation** (`VehicleVoxel.cs:330-388`):
  - Shell: `P−1` work items on the .NET ThreadPool (P = processor count), each taking a contiguous slice `[⌊N·i/(P−1)⌋, ⌊N·(i+1)/(P−1)⌋)` of the module list; the coordinator waits on a monitor countdown (`threadsQueued`) (`348-362`, `1722-1729`). Bug: with P = 1 there are zero items and nothing is voxelised.
  - Writes from different threads can hit the same voxel: chunk creation is under a lock on the chunk array, voxel writes under a lock per chunk (`1588-1620`; `VoxelChunk.cs:198-201`). Determinism comes from max-merging and the ownership order (§3.5).
  - Solid fill: 2 work items split at a chunk boundary `j_mid = 8·⌊n_y/2⌋`: one sweeps j upward over `[0, j_mid)`, the other downward over `[j_mid, 8n_y)` (`367-387`). Each half writes only its own chunks (lock-free `SetVoxelPointNoLock`), and each starts its flood fresh from its own end of the grid. Single-threaded mode sweeps the whole range downward (`376-379`).
- `ThreadBarrier` is entirely commented out (`FARThreading/ThreadBarrier.cs:49-103`): there are no barriers; synchronisation is monitor countdowns.

---

### 1.6 When re-voxelisation happens; rate limiting

#### 1.6.1 Flight (`FARAeroComponents/FARVesselAero.cs`)
- Counter `R` ("update rate limiter") starts at 20 (`98`), increments once per FixedUpdate while below `M = minPhysTicksPerUpdate` (default 80) (`266-269`). When `R ≥ M` and an update is queued, `VesselUpdate` runs (`268-269`, `855-942`): sets `R = 0`, clears the queue flag, and starts a voxelisation.
- A **request** (`RequestUpdateVoxel`, `847-853`) queues an update and, if `R > M`, sets `R = M − 2`: so a request after a long quiet spell waits **2 ticks** (debounce, coalescing bursts of events); a request soon after the last voxelisation waits until `M` ticks have passed since it. So at most one voxelisation per `M` = 80 ticks (1.6 s at KSP's 0.02 s step).
- Animation requests (`AnimationVoxelUpdate`, `826-831`) additionally set `R = M − 2` when `R == M` exactly.
- Failure paths (modules not Ready, a voxelisation already running) set `R = M − 2` and re-queue (`900-904`, `916-921`, `931-935`).
- Triggers: vessel load (`952-967`); `GameEvents.onVesselStandardModification` (staging/decoupling, docking/undocking, part destruction, etc.) with the geo-module list rebuilt (`833-845`, `964`); part animations (§1.7); fairing deployment (§1.8); TweakScale rescale (`GeometryPartModule.cs:161-168`). A vessel whose root is a launch clamp disables FAR's vessel module (`880-884`).
- Results are double-buffered: the main thread swaps in the new sections/modules when `CalculationCompleted` (`222-255`).

#### 1.6.2 Editor (`FARGUI/FAREditorGUI/EditorGUI.cs`)
- Same counter and request rule (`481-503`, `505-553`).
- Events (`217-222`): `onEditorPartEvent` for rotate, offset, attach, detach, root selected, unknown → re-transform the part's meshes (full rebuild for "unknown") and request (`375-403`); `onEditorVariantApplied` → treated as "unknown", i.e. **full mesh rebuild** of that part (`369-373`); undo/redo/load/ship-modified → re-transform every part, and request only if a hash of (part count, each part's persistent id, world position and rotation) changed (`296-345`).
### 1.9 "Exposure" (`FerramAerospaceResearch.Base/Geometry/Exposure/*`, `FARAeroComponents/VehicleExposure.cs`)

**It is not part of the voxel model or the force calculation.** It is a GPU (or Burst-job) rendering of the active vessel to measure each part's **projected (silhouette-visible) area** from up to three directions: the airstream (surface velocity, only in atmosphere, density > 1e-10), the Sun (from body 0), and the main body (`VehicleExposure.cs`, `LateUpdate`). Method: an orthographic camera fitted to the voxel grid's bounds (passed in from the last voxelisation, `FARVesselAero.cs:234`) looking along the direction, near/far from the bounds corners' depths, margins of 0.1 m and a 1.1 extent factor (`Renderer.cs:86-135`); every part is drawn in a flat unique colour (its index) with a replacement shader; a compute shader or parallel job counts pixels per index (`Renderer.cs:38-56`, `RenderBatch.cs:259-350`); area per part = pixel count × (ortho window area / (width × height)) (`RenderBatch.cs:298`, `422-423`). Default render target 512 × 512, and it is **off by default** (`device = None`, all three directions false; `GameData/.../FARConfig.cfg:145-170`). In this source its results are only shown in the debug GUI (`FARGUI/FARFlightGUI/DebugGUI.cs:28`); nothing in the aero or thermal code consumes them. Its evident purpose is future occlusion-based exposure for thermal/solar (sun, body) and airstream shielding.
For Nova: irrelevant to the voxel port; if Nova ever needs per-part sun/airstream occlusion, a CPU ray cast or the voxel grid's own face-exposure (§4) along the direction would be the server-side equivalent.

### 1.10 Approximations, known bugs and weaknesses noted

Stated in comments:
- Sub-voxel fill is never applied along Y: "quick solution; always full in flight direction" (`PartSizePair8Bit.cs:89`, `PartSizePair4Bit.cs:89`).
- Degenerate triangles are dropped silently "after much user confusion" (`VehicleVoxel.cs:1789`).
- "TODO: Look into setting better limits for iterating over sweep plane to improve off-axis performance" (`VehicleVoxel.cs:446`).
- Mesh collider shared meshes said to lack triangles, so the renderer's mesh is used (`GeometryPartModule.cs:754-755`).
- AJE support is hard-coded (`GeometryPartModule.cs:542`).
- Animation polling has a "rate limiter for computer's sanity and error reduction" (`GeometryPartModule.cs:663`).
- `VoxelCountFromType`: "TODO: have this grab from a config file" (`FARVesselAero.cs:943`).
- Exposure rendering: "TODO: bounds seem off in KSP" (`VehicleExposure.cs`, in `LateUpdate`).

Found by reading (my findings; worth avoiding in a port):
1. **Moment accumulators not reset per section in the X- and Z-dominant branches**: `Ixx, Ixy, Iyy` are declared once outside the section loop (`VehicleVoxel.cs:749`, `1005`), unlike the Y branch (`506`). Flatness for non-Y main axes accumulates over all previous sections.
2. **Principal axis built in the wrong plane (probable)**: moments are taken in the section's local (x, y) plane, but the axes are built as (1, 0, tanθ) and (·, 0, ·), i.e. in the local (x, z) plane, whose z maps to the flow axis (`690-697`, `721`). The resulting `flatNormalVector` then has a component along the main axis. I am fairly confident but have not run it.
3. **Axis-aligned flat sections report flatness 1**: when Ixy = 0 (a rectangle aligned with the section axes) tanθ = 0, and the code returns F = 1 regardless of Ixx/Iyy (`693`, `1387-1388`). Also the chosen axis is the **long** direction (larger spread), whereas the struct comment says "perpendicular to the longest distance" (`VoxelCrossSection.cs:61`).
4. **Fourth root** in the flatness ratio gives sqrt(aspect) for a rectangle (§7.3).
5. Single-core machines voxelise nothing (`threadsQueued = P − 1`, `VehicleVoxel.cs:332`, `348-356`).
6. `GeometryMesh.TransformBasis` sets `valid` per vertex, so only the **last** vertex decides validity (`GeometryMesh.cs:174-187`).
7. `GetPartColliderBoundsInBasis` applies the transform's matrix to a BoxCollider's **world-space** `bounds`, transforming twice; and it starts from a zero-size box at the origin, so the origin is always included (`PartGeometryExtensions.cs:151-166`). This feeds the collider-vs-mesh heuristic and the engine exit area.
8. The engine exit area uses collider bounds in the identity (world) basis (`AirbreathingEngineCrossSectionAdjuster.cs:75`).
9. Solid-fill neighbour checks `> 0` instead of `≥ 0` (`VehicleVoxel.cs:2463`, `2471`); dead `ductingParts` branch (§3.4).
10. Cross-section extraction mutates the grid (`SetFilledSides`, `VehicleVoxel.cs:1381`); harmless for a single pass but a pure reimplementation should compute "covered sides" as a read.
11. Interior voxels are attributed to the last shell part crossed along the sweep (Y), not to the enclosing part; and the two solid-fill halves flood independently.
12. Skinned/deforming meshes are only re-baked on full rebuilds; animation-triggered updates only re-transform (§1.7).
13. Oblique-section area factor `sqrt(‖n‖₁/|n_D|)` is empirical (§7.3), and sub-voxel fill ignores the section's actual orientation (always x/z).
14. The chunk reservation counts the dense worst case `n_x n_y n_z`, though only touched chunks are allocated (§2.5); a very elongated vessel can block on the memory gate.

## 2. Cross-sectional area distribution

### 2.1 Cross-section extraction from the voxel grid

#### 2.1.1 Axis choice (`VehicleAerodynamics.cs:468-582`)
The axis is chosen by the caller, not by the voxel grid. For each part (once per symmetry group):
- an intake: candidate = its intake transform's +Z (summed over symmetry counterparts);
- skipped: parts with no geometry module, `ignoreForMainAxis`, wings, control surfaces, wheels;
- otherwise: if surface-attached to a parent, take the surface node's orientation `o` (part frame) and map it to `(0, |o_x|+|o_z|, |o_y|)`, then snap to the part-frame axis Z, Y or X by the largest component (special case: zero node position with result +Z → +Y); if stack-attached/root, part +Y. Transform to world, summed over symmetry counterparts.
Then in the vessel frame take absolute values per component and accumulate `a += (Vx·Vy·Vz of the part's overallMeshBounds) · |candidate|`. Finally, if one component of `a` exceeds **twice** each of the other two, snap to that vessel axis (+X, +Y or +Z); else use `a/|a|`. Default +Y if nothing qualified.
Note the absolute values: the axis is always in the positive octant.

#### 2.1.2 Sweep plane (`CalculateEquationOfSweepPlane`, `2236-2259`)
With unit axis `n` (in index space directions): plane `n·q + w = 0`, starting `w₀ = −Σ_{a: n_a>0} n_a·(8 n_a^{chunks})` i.e. through the grid corner furthest along `n`; step `Δw = max_a |n_a|`. Sections therefore march from the **front** (largest n·q) toward the back.
Dominant axis D = Y if |n_y| ≥ |n_x|, |n_z| (checked first, "most likely the flow direction", `473`), else X if strictly largest, else Z (`474`, `735`, `988`).

#### 2.1.3 Per-section sampling (Y-dominant case, `474-734`; X `735-987`; Z `988-1239` analogous)
- Normalise the plane by n_y: `j(i,k) = −(n_x/n_y · i + n_z/n_y · k + w/n_y)`; each section moves `w/n_y` by `±1`, i.e. exactly one cell in the dominant index. Rounding: Y branch subtracts ½ from w once and truncates (`496-497`, `562`); X/Z branches add ½ and truncate (`777`, `816`, `1035`, `1076`) — both mean "round to nearest" for the positive values that matter.
- Section count `S = L_D + ⌊L_a·|n_a|/|n_D|⌋ + 1 + ⌊L_b·|n_b|/|n_D|⌋ + 1`, capped by the array length `L_x+L_y+L_z` cells (`476-477`, `737-738`, `990-991`; array length `111-114`).
- Section thickness `Δs = h · |n_D|/|n|` (`486`, `747`, `1001`).
- Voxel area factor: `A_vox = h² · sqrt((|n_x|+|n_y|+|n_z|)/|n_D|)` (`478-480`, `739-741`, `993-996`) — an empirical correction for oblique sections (1 for an axis-aligned axis). The geometrically exact per-column plane area would be `h²·|n|/|n_D|`; FAR uses the square root of a 1-norm ratio instead.
- Iteration (`512-666`): over 8×8 blocks of the two non-dominant indices; for each block the dominant index range of the plane over the block's corners is computed, mapped to at most three chunk layers, and whole blocks with no chunks are skipped; then for each of the 64 columns **exactly one voxel**, at the rounded dominant index, is read.
- For each occupied voxel (owner not null):
  - exposure / per-part side areas: §4 (`573`, `648`), which also promotes covered sides to full (§2.4);
  - weight `s = min(size, 1)`;
  - accumulate `A += s`, `Σ s·(i,j,k)`, and second moments of the voxel's position rotated into the section frame: with `R` the rotation taking local +Z to `n` (`462-466`), `r = R⁻¹ (i,j,k)`, accumulate `Ixx += s r_x²`, `Ixy += s r_x r_y`, `Iyy += s r_y²` (`575-587`).
- Section outputs (`668-731`):
  - `centroid = (Σ s·(i,j,k)/A)·h + C` in the vessel frame (`681`, `723`);
  - `area = A · A_vox` (`728`);
  - central moments by the parallel-axis rule: `I•• −= A·c•c•` using the centroid rotated by `R⁻¹` (`684-687`);
  - principal angle: `tan 2θ = 2Ixy/(Ixx − Iyy)` (0 if Ixx ≈ Iyy), `tan θ = tan2θ / (1 + sqrt(1 + tan²2θ))` (half-angle identity) (`1385-1397`);
  - principal second moments `λ₁ = Ixx + Ixy·tanθ`, `λ₂ = Ixx − Ixy/tanθ` (the code writes λ₂ via the second axis' z/x ratio) (`699-700`);
  - **flatness ratio** `F = (λ₁/λ₂)^{1/4}`; if F < 1 invert it and use the other axis; clamp to ≤ 10; NaN → 1; if tanθ ≈ 0, F = 1 (`689-719`). For a filled rectangle a×b, λ₁/λ₂ = (a/b)², so F = sqrt(a/b), not a/b as the struct comment ("ratio of the longest distance to shortest distance", `VoxelCrossSection.cs:58`) suggests. (I am fairly sure of the algebra; the intent is unclear.)
  - **flat normal vector**: the chosen principal axis mapped back by `R` (`721`, `730`).
- Front/back indices = first and last section with A > 0 (`669-680`).
- **Second derivative of area** (`1243-1286`): `A''_m = (A_{m−1} − 2A_m + A_{m+1})/Δs²`, using the stencil shifted forward at the front index and backward at the back index; `maxCrossSectionArea` = max area over [front, back].

#### 2.1.4 The `VoxelCrossSection` record (`FARPartGeometry/VoxelCrossSection.cs:49-75`)
Per section: `area` (m²), `centroid` (vessel frame), `secondAreaDeriv` (for slender-body wave drag), `flatnessRatio` and `flatNormalVector` (for body lift/drag of flattened sections), `cpSonicForward`/`cpSonicBackward` (filled later by the aero code), and `partSideAreaValues`: per part, six face areas (m², counted as h² per exposed face: iP, iN, jP, jN, kP, kN — **grid** axes, not section axes), `exposedAreaCount` (number of exposed faces) and `crossSectionalAreaCount` (number of the part's voxels counted in the section after it first had an exposed face). `exposedAreaCount` is used to weight how a section's forces are split among parts (`VehicleAerodynamics.cs:1500-1511`); the summed side areas become each part's projected areas and the section's wetted area (`1487-1499`).

#### 2.1.5 Downstream (summary; details in §2.2)
`VehicleAerodynamics.CalculateVesselAeroProperties` (`1056-…`): length = Δs·(back − front); a "grid filledness" `= 25 · (Σ area · Δs)/Volume` sets a Gaussian smoothing cutoff `clamp(3·filledness, 0.5, 3)` and extra smoothing passes; fineness ratio from max area.

#### 2.1.6 Intake/engine ducting correction (`VehicleAerodynamics.cs:843-1054`), briefly
Only if both total intake area and total engine exit area are nonzero. Per section, for each active non-integrated adjuster whose part appears in the section, `±max(0, crossSectionalAreaCount·h² + threshold)` is summed and scaled by 0.75; the curve is converted to increments (positive increments for intakes going forward, negative for engines going backward), then re-integrated by prefix sums; integrated intake-engines add `min(|count·h²·0.75|, |declared area|)` signed; the tail is zeroed back from the end while positive. Each section's area becomes `max(0.15·A, A − max(0, adjustment))`. This models air flowing through the duct instead of being blocked.

### 2.2 From raw slices to the smoothed area distribution (`VA:1056-1135`)

Inputs from the voxel pass (§2.1):
- slice areas `A_i`;
- centroids;
- flatness ratios and flat normals;
- per-part face areas;
- front and back indices `f, b`;
- slice thickness `Δx`;
- maximum area `A_max`.

The steps:

1. **Length and fullness.** Length `L = Δx·(b − f)`.

   Filled volume `V_f = Δx·Σ A_i`, against the voxel bounding-box volume `V_box`. From these comes a "grid
   filledness" `g = 25·V_f/V_box` (`VA:1068-1084`). A vessel that fills its bounding box (a rocket) has a large `g`;
   a plane with long wings has a small one.
2. **Smoothing parameters** (`VA:1085-1104`):
   - Gaussian cutoff, in standard deviations: `k_σ = clamp(3g, 0.5, 3)`.
   - Fineness ratio `FR = L / (2·sqrt(A_max/π))`, i.e. length over equivalent diameter.
   - Extra derivative-smoothing passes: `max(0, round((5 − FR)/2)) · n_deriv`.
   - Extra area-smoothing passes: `max(0, round(4(g/25 − 0.5)))`.
3. **Intake/engine ducting correction** (§1.1.9 and §2.1.6). It runs before smoothing (`VA:1114-1118`,
   `VA:843-1054`). Air that passes through a jet's duct is not counted as blocked area: sections between an intake
   and an engine lose up to 75 % of the duct's voxel area. Each section keeps at least 15 % of its original area.
   `A_max` is recomputed.
4. **Gaussian smoothing** (`VA:588-736`).
   - Standard deviation `σ = L · φ`. The vehicle-length fraction `φ` defaults to 0.015 (presets 0.010 to 0.03,
     `GameData/.../FARDifficultyPresets.cfg`; the default preset is index 4, "Full Drag, Moderate Area Ruling":
     `φ = 0.015`, 2 area passes, 1 derivative pass).
   - Kernel half-width `m = ceil(k_σ σ / Δx)` samples. If `m ≤ 1`, nothing is smoothed.
   - Weights `w_n ∝ exp(−(nΔx)²/(2σ²))` for `n = 0..m−1`, normalised so that `w_0 + 2Σ_{n≥1} w_n = 1`.
   - Each pass is a symmetric convolution over `[f, b]`. Samples beyond the back end take the value at `b`. Before
     the front, the history buffer is primed with the value at `f`.
   - Any sample that is exactly zero has its weight removed and the result renormalised ("border scaling"), so the
     zero padding does not pull the ends down.
   - The area is smoothed `n_area + extra` times. Then the second derivative is computed (step 5) and smoothed
     `n_deriv + extra` times with the same kernel.
   - Implementation detail: the convolution writes in place, but keeps the unsmoothed past values in a ring buffer.
     Each output therefore uses unsmoothed inputs on both sides.
5. **Second derivative of area** (`VA:739-841`). A noise-robust second-derivative filter: Holoborodko's smooth
   differentiators, cited in the comment at `VA:738`.
   - One-sided length `M = clamp(m, 2, 40)`, full length `N = 2M+1`.
   - Integer coefficients `s_k` for `k = 0..M`, from the recurrence:
     - `s_M = 1`, and `s_k = 0` for `k > M`;
     - `s_k = ((2N − 10)·s_{k+1} − (N + 2k + 3)·s_{k+2}) / (N − 2k − 1)`.
   - Then `A''_i = [s_0 A_i + Σ_{k=1..M} s_k (A_{i−k} + A_{i+k})] / (2^{N−3} Δx²)`, with areas outside `[f, b]` taken
     as zero.
   - The first and last `M` points use the plain 3-point stencil `(A_i − 2A_{i±1} + A_{i±2})/Δx²` instead.

   The voxel pass computes its own plain 3-point `A''` (§2.1.3). That value feeds the critical-Mach
   roughness factor (§3.6), which runs after smoothing and so reads the smoothed value. This step replaces it.
6. **Sonic pressure coefficients** (§3.4), computed from `A`, `A'` and the smoothed `A''`.

### 2.3 How the axis is used per part

- All slices are perpendicular to the single vehicle main axis `a` (§2.1.1). Each slice's local axial
  direction `x_i` is not `a` itself:
  - it is the direction from the next slice's centroid to the previous slice's, `c_{i−1} − c_{i+1}`, which points
    forward;
  - it is limited to 10° off `a` (`tan ≤ 0.17633`);
  - the first and last slices use `a` (`VA:1451-1469`).

  So a body that curves (a nose drooped below the axis) gets local axes that follow its centreline.
- The flat normal of the slice, `n_i`, is rotated by the same rotation that takes `a` to `x_i` (`VA:1471-1475`).
- Each slice becomes one `FARAeroSection` (`VA:1173-1560`). For every part with voxels exposed in that slice:
  - The weight is `w_p = (exposed face count of p) / Σ exposed face counts` (`VA:1484-1512`).
  - The force application point is the slice centroid's position along `a`, plus the part's own lateral position,
    plus the offset between the slice centroid and the weighted mean lateral position of the parts in it
    (`AS:147-194`). Taken over all the parts, the weighted mean point is the slice centroid.
  - The point, `x_i` and `n_i` are stored in the part's local frame, so the section keeps working as the vessel
    flexes.
- **Merging** (`AS:204-291`; `VA:1539-1553`). Consecutive sections merge when:
  - fewer than 10 merges have happened so far;
  - their equivalent diameters differ by less than 5 % relative;
  - they pass a flatness and normal test: two sections whose flatness differs by less than 5 % relative, are both
    flatter than 1.05, and have flat normals more than about 2.6° apart (`|n·n'| ≤ 0.999`) do not merge.

  Merging:
  - adds their scalar coefficients and Hermite curves (the curve coefficients are summed, keeping the first curve's
    Mach breakpoints);
  - averages flatness, inverse flatness and diameter;
  - running-averages the per-part points and weights, and renormalises the per-part direction vectors.

  The flatness test looks inverted **(bug?)**: very different flatness ratios do not block a merge, while similar
  ones with rotated normals do. It also uses a signed relative difference.
- After all sections are built, each part's six-face projected areas (the sum of its exposed voxel faces, transformed
  into the part frame) are sent to the part on the main thread (`VA:1583-1588`, `APM:303-370`). They are used for:
  - shielding (total area 0 means shielded);
  - stress limits (§9);
  - KSP's thermal areas (§7.4).

## 3. Drag

Wing drag (profile, induced, wave, stall) is in §5.D. This section covers the body model, which every part goes
through.

### 3.1 The structure: per-section axial force curves in Mach

Each section holds three piecewise-cubic Hermite curves in Mach number (`FARFloatCurve`):
- each segment is a cubic built from (x, y, dy/dx) at its two ends (`FC:47-50`, `FC` `BuildSection`);
- outside the end points the curve is held at the end value (`FC` `Evaluate`).

The three curves:
- `xForcePressureAoA0`: axial pressure force when the flow comes from the front (`cos α > 0`). Six knots.
- `xForcePressureAoA180`: the same when the flow comes from behind. Six knots.
- `xForceSkinFriction`: three knots.

All values are forces per unit dynamic pressure (m²), signed along the local axis `x_i`, which points forward. A
negative value is drag. Knots:

| knot | Mach | AoA0 value | slope |
|---|---|---|---|
| 0 | `M_crit` (§3.6) | subsonic value (§3.5) | 0 |
| 1 | 1 | sonic value `D_s` (§3.4) | 0 |
| 2 | 2 | `D_s/β₂ + (1 − 1/β₂) H`, `β₂ = √3` (factor 0.5773503) | `−0.2735292 (|D_s| − |H|)` |
| 3 | 5 | factor `1/√24 = 0.2041242` | `−0.04252587 (|D_s| − |H|)` |
| 4 | 10 | factor `1/√99 = 0.1005038` | `−0.0101519 (|D_s| − |H|)` |
| 5 | 35 | `H` (Newtonian) | 0 |

(`VA:1268-1269`, `VA:1414-1449`.)

So between Mach 1 and Mach 35 the supersonic pressure drag falls from the sonic (linear-theory) value like `1/β`,
`β = sqrt(M² − 1)`, toward the Newtonian value `H` (§3.3). The knot slopes at Mach 5 and 10 are exactly `d(1/β)/dM =
−M/β³`. At Mach 2 that slope would be −0.3849, but the code uses −0.2735 (**(unsure)**: perhaps chosen to keep the
cubic monotone).

The AoA180 curve is the mirror image, built from the backward sonic `Cp` and the backward Newtonian drag with the
opposite sign (`VA:1269`, `VA:1423-1449`).

Below `M_crit` both pressure curves are constant at their knot-0 value: there is no other Mach dependence subsonically.

### 3.2 Skin friction and viscous form drag (bodies)

The skin-friction coefficient comes from the vessel's Reynolds number on its length, `Re = ρ V L / μ(T*)` (§7). It is
evaluated once per frame per vessel (`FVA:284-290`) by `AU:702-724`:

- `Re < 5×10⁵`: laminar Blasius, `Cf = 1.328/√Re`. Rarefied blend: if `M/Re > 0.01`, then
  `Cf ← Cf + (0.075 − Cf)(M/Re − 0.01)/(0.99 + M/Re)`, which tends to 0.075.
- `Re ≥ 5×10⁵`: Prandtl–Schlichting turbulent `0.074 Re^{−0.2}`, minus a laminar-run correction
  `(5×10⁵/Re)·(0.074·(5×10⁵)^{−0.2} − 1.328/√(5×10⁵))`.
- Both are times 1.08 for roughness (`AU:61-64`).

Per section (`VA:1143-1148`, `VA:1486-1521`):
- `S_w` = the section's exposed voxel face area, summed over all six faces of every part in it.
- `FF = 1 + 60/FR³ + 0.0025 FR`. The comment calls this DATCOM 4.2.3.1 para. A, a body's subsonic form factor
  (pressure drag due to skin friction).
- Skin-friction knots: `(M 0: S_w FF/N)`, `(M 1: S_w FF/N)`, `(M 2: S_w)`, where `N` is the number of sections, all
  with slope 0. Comments: "subsonic incompressible", "transonic", and "above Mach 1.4, viscous is purely surface
  drag".

**(bug? / unsure)** As written, the subsonic and transonic knots divide by the section count `N` ("fraction of viscous
drag applied to each section"). But `S_w` is already that one section's own area, so the total subsonic body skin
friction comes out as `Cf · FF · S_wet / N`, while from Mach 2 up it is `Cf · S_wet`. This is a jump of order N
(usually 50 to 300). Either we misread what `S_w` covers (we checked: it is per slice, `VV:1289-1383`), or this is a
real defect. A port should use `Cf · FF · S_wet` directly.

There is also a voxel staircase effect: face counting overestimates the wetted area of a smooth body, by about 4/π
for a cylinder seen along an axis.

Per-frame axial friction on a section (`AS:381-385`):
- `X_f = −Cf · curve(M) · sgn(cos α) · cos²α`.
- With the "pseudo-Knudsen number" `Kn* = M/(Re + M)`, a share `Kn*` of `X_f` is taken off the axial direction and
  applied along the local velocity instead (`AS:381-385`, `AS:441-442`). In rarefied flow the friction drag therefore
  turns to point straight against the velocity.

Wing panels compute their own `Cf` on their chord (§5.D.1).

In the editor, when no flight condition is given, `Cf = 0.005` and `Re/L = 10⁴` are used (`ICS:113-127`,
`WAM:603-614`).

### 3.3 Newtonian (hypersonic) drag and moment per slice

For a slice treated as a conical frustum between equivalent radii `r₁ = sqrt(A_low/π)` and `r₂ = sqrt(A_high/π)`, with
`Δr = r₂ − r₁ > 0`, over a length `Δx` (`VA:1969-1985`):

    H = −2π Δr³ (r₁ + r₂) / (Δx² + Δr²)

This is exactly `C_p = 2 sin²θ` (Newtonian, `C_p,max = 2`) on a cone of half-angle θ, `tan θ = Δr/Δx`, times its
projected annulus `π(r₂² − r₁²)`. It is zero if the area does not grow in the direction the flow meets it.

Forward drag uses `(A_{i−1} → A_i)`; backward uses `(A_{i+1} → A_i)` (`VA:1236-1238`).

Hypersonic moment coefficient (`VA:1639-1657`):

    m_H = −Δx · 2π (r₁² + r₂² + Δx²/2) Δr² / (Δx² + Δr²)

This is used for the section's pitching moment (§4.2).

Separation proxy: `φ = (|H/2| / |ΔA|)⁴ = sin⁸θ`. It is divided by `F²` if the flatness `F ≥ 1`, else multiplied by
`F²` (`VA:1240-1262`). It is used as `φ` in the subsonic knot and as `(1+φ)/2` in the sonic one.

### 3.4 Transonic/supersonic wave drag: the area rule

FAR's wave drag is **not** a Sears–Haack comparison and **not** the von Kármán double integral. Two unused,
commented-out routines are kept:
- `CalcAllTransonicWaveDrag` (`VA:1987-2014`) is the discretised von Kármán/Eminton–Lord form
  `D/q = −(Δx²/π) Σ_j L_j Σ_i A''_i A''_{i−j}`, with `L_j = (j+½)ln(j+½) − (j−½)ln(j−½)`.
- `CalculateTransonicWaveDrag` (`VA:2016-2089`) is a per-section variant of it.

Neither is called.

What is used is a **near-field pressure distribution from linearised supersonic slender-body theory**, computed once
per voxelisation at a fixed Mach 1.2 (`VA:1659-1758`). The comment cites NASA TR R-213, Appendix A:

1. **Linear Cp.** For each slice `n` (`VA:1761-1797`), with `β = sqrt(1.2² − 1)` and the slice's equivalent radius
   `r = sqrt(A_n/π)`:

       Cp_lin(n) = sqrt(Δx / (2 β π r)) · Σ_{i ≤ n} (√(n−i+1) − √(n−i)) · A''_i

   The weights are the exact cell integrals of the kernel `1/sqrt(x − ξ)`, so this is a discretised Abel-type
   integral `∫ A''(ξ)/sqrt(x−ξ) dξ`: Whitham's F-function evaluated at the body.

   By our algebra, textbook theory, `Cp = 2F/sqrt(2βr)` with `F(x) = (1/2π)∫ A''(ξ)/sqrt(x−ξ) dξ`, gives the same form
   with a constant larger by `2/√π`. FAR's constant is about 0.886 of the textbook one **(unsure; check before relying
   on it)**.

   `Cp > 2`, NaN and ∞ are clamped to 2. A clamp on `|A''|` exists but is passed an infinite limit, so it does nothing
   (`VA:1684`, `VA:1772`).

   The backward coefficient sums from the back instead (`VA:1799-1835`).
2. **Finite-pressure limit** (`VA:1847-1859`). With `u = −Cp/2` (the axial velocity perturbation): if `u < 0`
   (compression), replace it by `u' = 1 − 2(1−u)²/(1 + (1−u)²)`, which tends smoothly to −1 (stagnation). Then
   `Cp = −2u'`.
3. **Nonlinear expansion correction** (`VA:1873-1934`). Where `Cp < 0`:
   - The local surface slope is `θ = atan(A'/(2 sqrt(π A))) = atan(dr/dx)` (`VA:1887-1911`).
   - An "equivalent deflection" is formed: θ plus the difference between the Prandtl–Meyer angles of the outer and
     inner Mach numbers `M(1 + u)`. It uses a γ = 1.4 closed form (`ν = √6·atan(sqrt((M²−1)/6)) − acos(1/M)`, with a
     subsonic extension, `VA:1947-1967`).
   - From it, a pressure is found through a fitted inverse Prandtl–Meyer and isentropic stagnation ratios
     (`VA:1913-1945`; constants 130.45°, 0.42, 0.313, 0.56, all fit constants).
4. **Clamp** to `Cp ≤ Cp₉₀(1.2)`, the Rayleigh-pitot stagnation coefficient (`VA:1861-1871`).

The forward value is stored as `cpSonicForward` and the backward one as `cpSonicBackward`.

**Sonic axial force per slice** (`VA:1271-1408`). Definitions:
- `a_F = (A_{i−1} − A_{i+1})/2`, minus the central area change: negative where the body grows.
- `k = 1/(1 + FR/2)`.
- `B = 0.21 · ΔA_c`, the base-drag term of §3.5 (positive where the area grows, negative where it shrinks).

The code then forms, for the forward case:

    D_s,fwd = k·Cp_f·a_F − 0.3 k H_f φ'_f + 1.4 (1 + k) H_f φ'_f  [+ B where the slice shrinks, B < 0]
    D_s,bwd = k·Cp_b·a_F + 0.3 k H_b φ'_b − 1.4 (1 + k) H_b φ'_b  [+ B where the slice grows, B > 0]

where `φ' = (1 + φ)/2`. We expanded these from the three branches at `VA:1278-1408`. The code adds `B` both inside the
`(1−blend)` bracket and outside it, and the two net out to a coefficient of exactly 1.

The comment says "at high fineness ratios, use the entire above section for sonic drag", which implies a blend
weight that goes to 1 at high `FR`. In the code:
- `lowFinenessRatioBlendFactor` is assigned the value of the counter *before* a postfix decrement, so it equals
  `1 + k`, not `k`;
- the linear-theory term is therefore multiplied by `1 − (1+k) = −k`;
- the Newtonian term is multiplied by `1.4(1+k)`.

The sign flip happens to turn the linear-theory "thrust" at a nose (`Cp > 0`, `a_F < 0`) into drag. But the linear
term then fades as `1/(1+FR/2)` at high fineness, the opposite of what the comment says, while the Newtonian term
grows. **(bug? We are fairly confident of the arithmetic, not of the intent.)** For a port: implement area-rule
transonic drag deliberately, for example as `Cp·dA` from the near-field pressure or the von Kármán integral, scaled by
a stated transonic factor.

The editor reports the "transonic drag area": every section evaluated at Mach 1, `Re/L = 5×10⁴`, `Cf = 0.005`,
times −1000 (`VA:1626-1637`). The area-ruling overlay plots `A`, `A''` and `Cp_sonic` along the body
(`FARGUI/FAREditorGUI/EditorAreaRulingOverlay.cs`, `VA:293-334`).

### 3.5 Subsonic pressure drag and base drag

- **Area change.** `ΔA_c` is the central difference `(A_{i+1} − A_{i−1})/2`, one-sided at the ends (`VA:1208-1214`).
- **Base drag.** `B = 0.21·ΔA_c`. It is scaled by `|ΔA_c/ΔA_max|` when `|ΔA_c| < ΔA_max = min(0.1·min(A_{i±1}),
  0.01 L)`, and divided by `F²` (or multiplied, if `F < 1`) (`VA:1216-1234`).
  - The number 0.21 matches a typical subsonic base-pressure coefficient.
  - At knot 0 (`M_crit`) only `0.2 B` is used; at Mach 1 the full `B` is used.
  - So base drag on a shrinking section rises from `0.042 ΔA` subsonic to `0.21 ΔA` at Mach 1.
- **Knot-0 (subsonic) value.** Let `λ = 1/(1+FR/2)`, the low-fineness factor.
  - forward: `0.325 · H_f · φ_f · λ`, plus `0.2 B λ` on shrinking slices;
  - backward: `−0.325 · H_b · φ_b · λ`, plus `0.2 B λ` on growing slices (`VA:1278-1381`).

  Comment: "hypersonic drag used as a proxy for effects due to flow separation". Subsonic pressure drag is therefore
  a fraction of Newtonian drag, heavily weighted (`sin⁸θ`) toward steep, blunt area changes, and larger for stubby
  bodies.

### 3.6 Critical Mach number (`VA:1150-1155`, `VA:2091-2143`)

Base value by fineness ratio, piecewise linear:

| FR | M_crit |
|---|---|
| ≤ 1.5 | 0.285 |
| 1.5–3 | 0.33 FR − 0.21 |
| 3–4 | 0.07 FR + 0.57 |
| 4–6 | 0.025 FR + 0.75 |
| 6–10 | 0.00625 FR + 0.8625 |
| > 10 | 0.925 |

It is then multiplied by a roughness factor in (0.5, 1]. With `R = 0.5·max|A'| + 0.3·max|A''|` (taken over the whole
array):
- `c = 0.5 + (A_max − 0.5 R)/(2 A_max + 5 R)`;
- factor `= min(1, c + 3.5(1 − c)/(4 + FR))`.

`M_crit` is the Mach number at which the pressure curves leave their subsonic plateau (§3.1).

### 3.7 Intake ram drag (`FARAeroComponents/VesselIntakeRamDrag.cs:150-289`)

Per enabled intake facing the flow (`cos α_i > 0`), a force against the velocity of:

    cos α_i · r(M) · (100 · intake.area) · q · max(pseudoRe multiplier, 1)

where:
- `r(M) = [2/(1+M²) · 0.1875 + 0.1] · (1 − 2t)`;
- 0.1875 = 0.25·(1 − 0.25), an assumed nozzle velocity ratio for turbojets;
- `t` is the mean throttle of the air-breathing engines, and there is no ram drag when `t > 0.5`.

It is applied at the intake part's origin.

### 3.8 Wing drag

See §5.D: profile drag `2·1.1·Cf`, DATCOM 4.1.5.1 wave drag, Nita–Scholz induced drag, and stall drag with a
flat-plate floor.

## 4. Body lift, side force and moments from the area distribution

### 4.1 Normal force per section (`AS:317-379`; set-up `VA:1207-1234`, `VA:1514-1536`)

The body model is the classic **Jorgensen / Allen–Perkins** split: a potential (slender-body) term plus a viscous
crossflow term. FAR does not name Jorgensen, but its potential term has exactly the form `sin 2α cos(α/2)` from
Jorgensen's NASA TR R-474.

Per section and per part sharing it, every frame:

1. **Local flow.**
   - `v` = the part's air-relative velocity in the part frame (rigid-body velocity + Krakensbane frame velocity −
     wind, `APM:670-696`).
   - Rotation is added as `v ← v + r × ω`, with `r` the section's application point in the part frame (`AS:344-348`).
     The comment there reads "some transform issue here, needs investigation". A rigid point velocity is `v + ω × r`,
     so the sign looks reversed, and `r` is measured from the part origin rather than its CoM **(bug? unsure:
     Unity's left-handed frames make sign arguments easy to get wrong)**.
   - `α` is the angle between the local axis `x_i` and `v̂`: `cos α = x_i·v̂`. The normal-force direction `n̂` is the
     component of `−v̂` perpendicular to `x_i`.
2. **Potential (slender-body) normal force.**

       N_pot = ΔA_c,clamped · sgn(cos α) · cos(α/2) · sin(2α)

   - `ΔA_c,clamped` is the section's central area change, clamped to `±min(0.1·min(A_{i±1}), 0.01 L)` (`VA:1216-1225`).
     The clamp limits the effect of voxel noise and of abrupt steps.
   - `sin 2α` here is built from `2 sin α |cos α|` (`AS:356-361`).
   - Negative values are set to zero ("potential flow is not significant over the rear face", `AS:362-364`). Only
     sections whose area grows in the direction the flow meets them produce potential lift. This is the slender-body
     result `dN/dx = q·dS/dx·sin 2α` with the boattail contribution removed, so a body's total potential normal force
     is about `q·S_max·sin 2α·cos(α/2)`, not zero.
3. **Viscous crossflow.**

       N_visc = (2 r Δx) · sin²α · C_dc(M_c, Re_c)

   - `2rΔx` is the slice's planform area, with `r = sqrt(A/π)` (`VA:1514`).
   - Crossflow Mach `M_c = M sin α`.
   - Crossflow Reynolds number `Re_c = (Re/L)·(2r)·sin α / f_N` (`AS:373-377`), with `f_N` the flatness factor below.
   - `C_dc` is a product of a Mach curve and a Reynolds curve (`AS:598-639`):
     - **Mach curve:** 1.2 up to `M_c = 0.3`, then 1.5 at 0.7, 1.41 at 0.85, 2.1 at 0.95, 2.0 at 1, 1.6 at 1.3, 1.4 at
       2, 1.25 at 5, 1.2 at 10.
     - **Reynolds curve:** a cylinder drag-crisis factor, normalised to 1: 1.0 at 10⁴, about 1.008 from 10⁵ to
       1.8×10⁵, 0.667 at 2.5×10⁵, 0.25 at 3×10⁵, 0.208 at 5×10⁵, 0.333 at 10⁶, 0.583 at 10⁷.
     - For `M_c > 0.5` only the Mach curve is used. Between 0.4 and 0.5 the Reynolds effect is faded out linearly.
   - There is no Allen–Perkins `η` (finite-length crossflow factor), i.e. `η = 1`.
4. **Non-circular sections.**
   - `F` is the section's flatness ratio (§2.1.3).
   - `c² = (n̂·n_i)²`, where `n_i` is the section's "flat normal".
   - `f_N = (1 − c²)/F + c² F`. When the normal force acts along `n_i`, `f_N = F`; across it, `f_N = 1/F`.
   - The total normal force is `f_N (N_pot + N_visc)`.

   So a flattened body (a lifting body, a wing-like slice) makes more normal force in one plane than in the other.
   §1.10 records suspected bugs in how `F` and `n_i` are computed (§1.10, items 1–4); they matter
   here.
5. **Rarefied split** (§3.2) and the force vector:

       F = X x_i + N n̂ − |Kn* X_f| v̂

   with `X = X_f(1 − Kn*) + cos²α · P(M)`, where:
   - `P` is the AoA0 pressure curve if `cos α > 0`, else the AoA180 curve (`AS:381-413`);
   - `X_f` is the skin-friction axial force of §3.2.

   The axial pressure drag therefore falls off as `cos²α`, while the normal force takes over.

### 4.2 Section moments and damping (`AS:387-456`)

- **Pitching moment.**

      m = cos α sin α · m_f / f_N

  It is applied about the axis `x_i × n̂`.
  - `m_f` blends the Newtonian moment coefficients of §3.3 by Mach number. For forward flow:
    - `0.6·m_H,bwd` below Mach 0.6;
    - `m_H,fwd` above Mach 6;
    - linear in between, with `t = 1.111 − 0.1852 M`: `0.6 t·m_H,bwd + (1−t)·m_H,fwd`.
  - Backward flow swaps the two.
- **Pitch/yaw damping.** The torque is `−0.1·|4 cos α sin α m_f| · ω_⊥`, with `ω_⊥` the angular velocity component
  normal to the axis.

  Note that it is proportional to `sin α cos α`, so a body flying at zero angle of attack gets **no** aerodynamic
  pitch damping from the body model. Once scaled by `q` it is also not divided by `V`, so it is not the textbook
  `C_mq·(qc/2V)` form **(weakness)**.
- **Roll damping.**
  - Coefficient `R = Cf·curve(M)·0.5·(2r)·(0.75 + 0.25F)` ("just an approximation for now", `AS:436-439`).
  - Torque `−ω_ax·R·|ω_ax|/max(|v|², 0.001)`.
  - Once multiplied by `q ∝ |v|²` this is quadratic in roll rate and independent of airspeed.
- **Force modifier.** Another mod may register a force modifier delegate per part (`AS:458-486`). It scales the drag,
  lift and torque magnitudes.
- **Weighting and application.** The force and torque are multiplied by the part's weight `w_p` (§2.3) and added to
  the part at its application point (`FlightForceContext.cs`; `APM:661-668`).

### 4.3 Dynamic pressure and stock multipliers (`MFI:151-193`, `APM:557-631`)

Each part accumulates a local force/torque "per unit q". Every physics frame:

1. `q_part = 0.0005·ρ·|v_part|²` (kPa).
2. The component along the velocity (drag) is multiplied by `q·max(pseudoReDragMult, 1)`. That multiplier is KSP's
   own low-Reynolds drag curve `PhysicsGlobals.DragCurvePseudoReynolds`, evaluated by stock at `ρ·V`.
3. The rest (lift and side force) is multiplied by `q·bodyLiftMultiplier`.
4. The torque is multiplied by the drag scalar.
5. Under water, the submerged share uses the ocean density, times 0.25 for drag and 0.25 for lift (`FARConfig.cfg`).
6. The forces go to the rigid body with `AddForce` and `AddTorque`, i.e. at the CoM plus a torque. The torques
   include `r × F` for each section application point (`APM:655-668`).

The editor's prediction path does the same with its given density and velocity (`SimulatedForceContext.cs`). There is
one difference: the torque is scaled by plain `q`, not by the drag scalar.

### 4.4 Distribution onto parts, summarised

- Each section's force is shared among the parts whose voxels are exposed in that slice, in proportion to their
  exposed face counts.
- Each part evaluates the section with its *own* velocity and attitude.
- Each part applies its share at a point that keeps the section's centroid.

Parts never exposed in any slice are shielded and get no body force (§1.4). Wing panels add their own lift and drag
separately (§5).

## 5. Wings (FARWingAerodynamicModel, FARWingInteraction, FARControllableSurface)

Inside this section a bare letter reference such as "F.3" means §5.F.3. The paths are abbreviated as in the table at the top, with `CFG` for `GameData/FerramAerospaceResearch/FerramAerospaceResearch.cfg`. In the wing code, dynamic pressure is in kPa and forces are in kN (`q = ρV²/2000`, `WAM:1181`). Angles are in radians, except control-surface deflections, which are in degrees.

### 5.A Wing geometry definition

#### 5.A.1 Config fields (one wing *panel* per part; a symmetric pair is two parts)

| field | meaning | cite |
|---|---|---|
| `b_2` | span of this one panel, root to tip (m). Despite the name it is the panel's span, i.e. the semispan of the wing the panel and its mirror make | `WAM:103`, `WAM:878` |
| `MAC` | the panel's mean chord (m). Used as the *mean geometric* chord: area is `S = b_2 * MAC`, and root chord is recovered as `c_r = 2 MAC/(1+lambda)` | `WAM:86`, `WAM:878`, `WAM:733-736` |
| `TaperRatio` | lambda = c_tip / c_root | `WAM:94` |
| `MidChordSweep` | sweep of the half-chord line, degrees | `WAM:107` |
| `rootMidChordOffsetFromOrig` | vector (part-local) from the part origin to the middle of the root chord | `WAM:144` |
| `nonSideAttach` | 0: a normal side-attached panel whose span runs along the part's -x (right) axis. 1: a small control surface hung from its leading edge (elevons): geometry is treated as a rectangle centred 0.7 MAC behind the root point | `WAM:92`, `WAM:699-707`, `WAM:741-748` |
| `e` | present in configs (e.g. a strake has `e = 0.7`, `CFG` NP_zmisc_strake) but the code overwrites it every evaluation with the computed Oswald factor, so the config value is effectively unused | `WAM:90`, `WAM:1298` |
| `S` | can be read from config (`BA:276-277`) but is overwritten by `b_2*MAC` at initialisation | `WAM:878` |
| `ctrlSurfFrac` (control surfaces) | fraction of the panel chord that is the movable surface; it scales the deflection angle that rotates the panel normal, and splits the stress limit between wing and control-surface templates | `CS:65`, `CS:1075`, `CS:688-697` |
| `maxdeflect` (default 15 deg, UI range +-40) | max control deflection | `CS:125` |
| `maxdeflectFlap` (default 15 deg, range +-85) | flap/spoiler full deflection | `CS:174` |
| `transformName` (default `obj_ctrlSrf`) | the model transform animated | `CS:67` |
| `massMultiplier` (0.05..4, default 1) | user "wing strength" scaling of mass and of failure limits | `WAM:80-82` |
| `wingBaseMassMultiplier`, `massOverride` | mass tweaks | `WAM:72`, `WAM:163` |

`b_2_actual`, `MAC_actual` are the config values times a TweakScale linear scale (`WAM:270-273`).

Example: stock elevon 1 is `b_2 = 1.825, MAC = 0.519, TaperRatio = 1, MidChordSweep = 0, nonSideAttach = 1,
maxdeflect = 20, ctrlSurfFrac = 1` (`CFG:681-696`); a canard is `MAC 0.931, MidChordSweep 37.0, b_2 1.79,
Taper 0.139, maxdeflect 20` (`CFG` AdvancedCanard). Parts with stock `ModuleLiftingSurface` that FAR does not
want lifting have that module deleted (`CFG:1-60`).

#### 5.A.2 Derived planform quantities

- Area: `S = b_2 * MAC` (`WAM:878`).
- Panel "aspect ratio" (as FAR names it, `transformed_AR`): `b_2 / MAC`, i.e. semispan over chord, which is **half**
  the aspect ratio of the full wing made of the panel and its mirror (`WAM:883`). The factor of two is restored by
  the neighbour/root-coverage factor `ARFactor` (section F.3) or by the whole-wing measurement (F.4).
- Wing centroid (point of force application before the AC shift), in part-local coordinates
  (`WAM:696-710`):
  - side-attached: root mid-chord point plus a spanwise offset to the spanwise station of the mean chord,
    `y_mac = (b_2/3) (1 + 2 lambda)/(1 + lambda)`, along the span direction (part `-x` times the attach sign), plus
    `y_mac * tan(Lambda_half)` aft along the chord axis (part `-y`). (The classic trapezoid MAC-station formula.)
  - `nonSideAttach`: root point minus `0.7 MAC` along the chord axis.
- Planform corners (used only by the whole-wing grouping, F.4): root chord `c_r = 2 MAC/(1+lambda)`, tip chord
  `lambda c_r`, tip mid-chord at `b_2` out and `b_2 tan(Lambda_half)` aft (`WAM:726-755`).
- `srfAttachNegative` = -1 if the surface-attach node's x orientation is negative (mirror side), else +1
  (`WAM:880-881`). It flips the spanwise sign in all the local geometry.

#### 5.A.3 Sweep handling (computed each evaluation from the local in-plane flow direction)

Two "perpendicular to the sweep line" unit vectors are precomputed in part coordinates (`WAM:886-902`):

- `sweepPerp`: normal (in the wing plane) to the half-chord line: `(sin Lambda_half * sign, cos Lambda_half)` in
  (x, y).
- `sweepPerp2`: a second line used when flow comes from the side. Its angle is
  `Lambda_side = 0.5 * k * (pi/2 - atan(tan Lambda_half + 4 k / AR_t))`, with `k = (1-lambda)/(1+lambda)` and
  `AR_t = b_2/MAC`. I read this as an ad-hoc "sweep of the tip/root edge" seen by spanwise flow **(unsure of intent)**.

At run time (`WAM:1789-1810`): let `f` be the unit vector of the free-stream velocity projected into the wing plane,
expressed in part coordinates. The code takes the dot product of `f` with each of the two perpendiculars and keeps
the one of larger magnitude as `cos(Lambda_eff)`; then `tan(Lambda_eff) = sqrt(1-c^2)/c`. So the effective sweep is
measured relative to the actual flow direction, which also captures sideslip.

That half-chord tangent is converted to a leading-edge sweep (`WAM:1841-1849`):
`tan Lambda_LE = tan Lambda_half + (2/AR_t) (1-lambda)/(1+lambda)`, and
`cosSweepAngle = 1/sqrt(1 + tan^2 Lambda_LE)`. Standard planform geometry gives
`tan Lambda_LE = tan Lambda_half + (2/AR_full)(1-lambda)/(1+lambda)`; since `AR_t = AR_full/2`, FAR's correction is
twice the textbook one **(bug? or deliberate; flagging)**. `cosSweepAngle` is what the Oswald factor, wave drag,
supersonic leading-edge factor and transonic AC shift use.

#### 5.A.4 Effective span and chord under sideslip (`WAM:1797-1805`)

With `cos^2 = f_y^2` (flow component along the chord axis squared) and `sin^2 = 1 - cos^2`:

- `b_eff = max(b_2 cos^2, MAC sin^2)`
- `c_eff = MAC cos^2 + b_2 sin^2`
- `AR_t,eff = b_eff / c_eff`

So a panel in pure spanwise flow swaps span and chord. `c_eff` is also the length used for the skin-friction
Reynolds number and the AC offsets.

#### 5.A.5 Effective aspect ratio (`WAM:1812-1817`)

`effective_AR = SpanChainedAR(AR_t,eff)` (section F.3/F.4), then clamped to `[0.25, 30]` ("keeps the Oswald numbers in
check").

#### 5.A.6 Parent/child wing chains

- Mass only: a wing's supported area is its own `S` plus one third of each child wing's (own + supported) area,
  recursively; if it has a parent wing, the total is multiplied by 2/3 ("transferred to the parent")
  (`WAM:1338-1369`). Mass = supported area * `massPerWingAreaSupported` * `massMultiplier`, times
  `wingBaseMassMultiplier`; reported to KSP as the difference from the prefab mass (`WAM:246-253`, `WAM:1344-1346`).
- The parent/child chain does **not** change aerodynamic AR in classic FAR; AR coupling comes from raycast
  neighbours (F.3) and, in this fork, from the geometric grouping of touching panels (F.4).

---

### 5.B Lift

#### 5.B.1 Angle of attack and local velocity

- Flight: the velocity is the rigid body's point velocity at the wing centroid (so it includes `omega x r` from the
  vessel's rotation) plus the Krakensbane frame velocity minus wind (`WAM:966-970`).
- `AoA = asin( n . v_hat )`, where `n` is the part's forward axis (the panel normal), clamped (`WAM:1371-1383`).
  It is a signed angle in `[-pi/2, pi/2]`; flow from either face is handled symmetrically.
- Control surfaces use a deflected normal instead: `n' = R(n)` with local components `(0, sin d, cos d)`,
  `d = deflection_deg * ctrlSurfFrac * pi/180` (`CS:968-983`, `CS:1075-1082`). So a deflection is literally a change
  of the panel's incidence, scaled by the movable fraction.
- Sideslip has no separate treatment: it enters only through the in-plane flow direction (effective sweep A.3,
  effective span/chord A.4, which neighbours are "upstream" F.2).
- Lift direction: `perp = n x f`, `liftDir = normalize(perp x v)`; drag is `-v_hat` (`WAM:1184-1187`, `WAM:1236-1246`).
- Editor: the caller passes a unit velocity and density 2, so `q = 1/1000 kPa` and forces * 1000 are coefficient
  times area (`ICS:271`, `ICS:294`, `WAM:615-631`).

#### 5.B.2 Subsonic lift-curve slope (`WAM:1819-1837`)

This is the DATCOM/Helmbold-Polhamus form with section efficiency kappa = 1:

    CL_alpha = 2 pi A / ( 2 + sqrt( A^2 (beta^2 + tan^2 Lambda_half) + 4 ) ) * F_body

- `A = effective_AR` (clamped 0.25..30).
- `beta^2 = 1 - M^2` for M < 0.9; frozen at 0.19 (the value at M = 0.9) for M >= 0.9.
- `tan Lambda_half` is the panel's effective half-chord sweep from A.3, or for a wing rooted on a bare fuselage the
  whole wing's fitted half-chord sweep (F.4).
- `F_body` = 1, or the body-carry-over factor of F.4.

This raw slope is per radian. It is then blended with upstream wings' slopes (F.2):
`CL_alpha_eff = CL_alpha_raw (1 - I) + sum_i CL_alpha_raw,i w_i` where `I = sum_i w_i` (`WAM:1409-1420`).

#### 5.B.3 Normal force and lift as functions of alpha

Subsonic, M <= 0.8 (`WAM:1519-1534`):

    Cl = (CL_alpha cos(alpha) sgn(alpha) + dCl_flap) * |sin(alpha)|
       = CL_alpha sin(alpha) cos(alpha) + dCl_flap |sin alpha|

`sin alpha cos alpha` gives a lift that peaks at 45 deg and returns to zero at 90 deg (a flat-plate-like shape).
`dCl_flap` is the camber increment from F.5. Note it is multiplied by `|sin alpha|` of this panel, which makes the
flap increment scale with this panel's own angle **(bug? looks dimensionally odd; it is identical in upstream FAR)**.

Supersonic, M > 1.4 (`WAM:1539-1553`): a shock-expansion calculation on a symmetric diamond aerofoil gives a
normal-force pressure difference (B.4), converted to a coefficient and multiplied by a planform factor:

    Cn = (2/(gamma M^2)) * dp/p_inf(M, alpha) * K_LE
    Cl = Cn cos(alpha) sgn(alpha)

(`FinalLiftSlope` holds `Cn`, which is not a per-radian slope in this branch.)

Transonic, 0.8 < M <= 1.4 (`WAM:1558-1603`): a cubic smoothstep weight between the two:

    s(M) = -(1/0.216) (2 M^3 - 6.6 M^2 + 6.72 M - 2.176)

`s(0.8) = 0`, `s(1.4) = 1`, `ds/dM = 0` at both ends (its derivative is `6(M-0.8)(M-1.4)` times the constant).

    Cl = (1-s) * [CL_alpha sin alpha cos alpha (+ dCl_flap |sin alpha| only if M <= 1)]
         + s * cos(alpha) sgn(alpha) * (2/(gamma Ms^2)) dp/p(Ms, alpha) K_LE,   Ms = max(M, 1.2)

with `CL_alpha` here being the subsonic slope frozen at `beta^2 = 0.19`.

#### 5.B.4 Supersonic diamond aerofoil (`WAM:1672-1762`)

Half-angle of the diamond: 0.05 rad (about 2.9 deg, comment says roughly a 4.8 % thick section) (`WAM:1678`).
Four regions:

1. upper surface, front: turning angle `t1 = 0.05 - |alpha|`; if `t1 >= 0` an oblique shock, else a Prandtl-Meyer
   expansion through `|t1|`;
2. upper, rear: expansion through `2 * 0.05` from region 1's Mach;
3. lower, front: shock through `0.05 + |alpha|`;
4. lower, rear: expansion through `0.1` from region 3.

Result `dp/p_inf = ((p3 + p4) - (p1 + p2)) / 2` (all ratios to free-stream static pressure).

- Oblique shock (`WAM:1707-1734`): weak-solution shock angle from the closed-form cubic of NASA CR-187173 (`AU:754-794`;
  returns NaN if the cubic's discriminant > 0.001, i.e. detached, in which case the max-deflection shock angle is
  used, `AU:796-818`). Normal Mach `M sin(beta)` (clamped >= 1); static pressure ratio
  `(2 gamma Mn^2 - (gamma-1))/(gamma+1)` (`AU:402-412`); downstream normal Mach
  `sqrt(((gamma-1) Mn^2 + 2)/(2 gamma Mn^2 - (gamma-1)))` (`AU:414-425`); downstream Mach recombines with the
  unchanged tangential component `M cos(beta)`. A clamp of `sinBeta` to `[1/M, max]` is written but its result is
  discarded (`WAM:1720`) **(bug: no effect)**.
- Prandtl-Meyer (`WAM:1737-1762`, `AU:190-260`): `nu(M) = sqrt((g+1)/(g-1)) atan(sqrt((g-1)/(g+1)(M^2-1))) -
  atan(sqrt(M^2-1))`, tabulated from M = 1 to 250 (step 0.1 below M 3, 0.5 below 10, 2 below 25, 25 above) as a
  Hermite curve with analytic slopes, and its inverse; `nu_max = 90 (sqrt((g+1)/(g-1)) - 1)` deg. Downstream Mach
  from `nu1 + theta`, pressure ratio is the ratio of isentropic stagnation-to-static ratios
  `(1 + (g-1)/2 M^2)^(g/(g-1))` (`AU:371-382`).
- `gamma` is the current body's adiabatic index at the vessel (`AU:127-...`).

Planform (leading-edge) factor `K_LE` (`WAM:1636-1668`), with `beta = sqrt(M^2 - 1)` floored at `sqrt(0.44)`
(i.e. M = 1.2) (`WAM:1502-1504`), `T = tan Lambda_LE` from `cosSweepAngle`, `x = beta / T`, `A = effective_AR`:

- subsonic leading edge (`x < 1`):
  - `x < 0.5`: `K = beta * 1.57 A / (A T + 0.5)`
  - else: `K = beta * (1.57 - 0.28 (x - 0.5)) A / (A T + 0.5 - 0.25 (x - 0.5))`
- supersonic leading edge (`x >= 1`): `K = 1 + (1/x) (1.43 A T / (A T + 0.375) - 1)`

These look like fits to linear supersonic wing theory charts; the constants are empirical.

#### 5.B.5 Final lift scaling

After stall: `Cl *= ClInterferenceFactor` (biplane interference, F.6) (`WAM:1625`). Force:
`L = liftDir * Cl * S * q` (`WAM:1244`).

---

### 5.C Stall

#### 5.C.1 Stall angle (`WAM:1765-1786`)

    alpha_max_raw = 1.6 / CL_alpha            for M < 0.8   (critical Cl = 1.6, WAM:65)
                  = 60 deg (1.0472 rad)       for M > 1.4
                  = linear from 1.6/CL_alpha at M=0.8 to 60 deg at M=1.4

`CL_alpha` here is the blended slope **from the previous evaluation** (it is read before being refreshed in
`WAM:1397-1399`) **(order quirk)**.

With upstream wings (`WAM:1409-1427`): `alpha_max = sum_i alpha_max_raw,i w_i + alpha_max_raw` (own value is *not*
weighted by `1 - I`), otherwise `alpha_max = alpha_max_raw`. So a panel fully behind another gets roughly twice the
stall angle **(unsure whether intended: possibly because a flap's own AoA includes its deflection)**.

#### 5.C.2 Stall fraction with hysteresis (`WAM:1431-1465`)

`s` in [0, 1], persisted between frames. With `a = |alpha|` (rad) and `s_up = sum_i stall_i w_i` (upstream stall):

- `a > alpha_max`: `s = max( clamp(10 (a - alpha_max), 0, 1), s_prev ) + s_up`: grows to full stall 0.1 rad
  (5.7 deg) past the stall angle, and cannot decrease while above it.
- `a < alpha_max`: `s = min( 1 - clamp(25 (alpha_max - a), 0, 1), s_prev ) + s_up`: fully recovers 0.04 rad
  (2.3 deg) below the stall angle, and cannot increase while below it.
- equal: keep `s_prev`.
- clamp to [0,1]; values < 1e-5 become 0.

That gives a hysteresis loop: entering, stall ramps between `alpha_max` and `alpha_max + 5.7 deg`; leaving, it
only falls once below `alpha_max`, reaching 0 at `alpha_max - 2.3 deg`. In flight, stall resets to 0 when
`rho = 0` or `V < 0.1` (`WAM:1087-1097`).

For predictions (no history), a "steady" stall is used instead (`WAM:1475-1487`): above stall angle, 1 if any
upstream stall else the ramp; below, `1 - clamp(25(...)) + s_up` if upstream stall else 0.

#### 5.C.3 Effect of stall (`WAM:1612-1621`)

    Cl <- Cl (1 - 0.769 s)
    Cd <- Cd (1 + 3 s)
    Cd <- max(Cd, Cd_max(M) sin^2 alpha)          (flat-plate floor)

Flat-plate normal drag at 90 deg (`WAM:1855-1866`):

| M | Cd_max |
|---|---|
| < 0.5 | 2 |
| 0.5..1 | 2 + 2 (M - 0.5)^2 |
| 1..1.2 | 3.39 - 0.609091 M |
| > 1.2 | 0.4 / beta^2 + 1.75 |

(The 0.5..1 and 1..1.2 pieces do not meet at M = 1: 2.5 vs 2.78 **(discontinuity)**; the last two meet at 1.2.)

A `minStall` floor exists but is always 0 (`WAM:1494`, `WAM:1613`) (vestigial).

Stall also moves the aerodynamic centre aft (E.2).

---

### 5.D Drag

`Cd = Cd_induced + Cd0`, then the stall terms of C.3 (`WAM:1510-1621`).

#### 5.D.1 Profile (zero-lift) drag

    Cd0 = dCd_wave(M) + 2 * 1.1 * Cf

- `Cf`: flat-plate skin friction from `AU:685-723`, with the Reynolds number on the effective chord `c_eff`
  (`WAM:1205-1215`). The 2 accounts for two wetted faces, 1.1 for thickness (`WAM:1218`, `WAM:1511`).
  - Reynolds: `Re = rho V c / mu(T_ref)`, with reference temperature `T_ref = T_ext (1 + 0.58 r (g-1)/2 M^2 + 0.032 M^2)`,
    recovery factor `r = 0.843` (Eckert-style reference temperature) (`AU:652-683`). Viscosity by Sutherland's law
    with constant 110 K and per-body reference `mu_0 = 1.7894e-5 Pa s` at 288 K (Eve and Duna 7e-5 at 194.5 K)
    (`AU:633-650`, `FARAeroData.cfg`).
  - `Re < 5e5`: laminar Blasius `Cf = 1.328/sqrt(Re)`; if `M/Re > 0.01` (rarefied), blended toward 0.075 as
    `Cf_lam + (0.075 - Cf_lam)(M/Re - 0.01)/(0.99 + M/Re)`.
  - `Re >= 5e5`: turbulent `0.074 Re^-0.2` minus a laminar-run correction
    `(5e5/Re) (0.074 * (5e5)^-0.2 - 1.328/sqrt(5e5))` (Prandtl-Schlichting style transition correction).
  - Both multiplied by 1.08 for roughness (`AU:63-64`).
  - Editor default when no flight condition is given: fixed `Cf = 0.005` (a comment says that is about twice the real
    value at sea-level Reynolds numbers and too low at high altitude) (`WAM:603-614`, `WAM:1198-1215`, `ICS:113-127`).

#### 5.D.2 Wave / compressibility drag of a wing (`WAM:1871-1970`)

Following DATCOM 4.1.5.1, with `c = cosSweepAngle` (leading-edge), `T = tan Lambda_LE`:

- Drag-divergence Mach `M_dd = 0.8/sqrt(c)`; peak Mach `M_pk = 1.1/sqrt(c)`; peak increment
  `dCd_pk = 0.025 c^2.5` (with a fast approximate `pow`, `MU:194-200`).
- `M < M_dd`: 0.
- `M_dd <= M <= M_pk`: cubic smoothstep from 0 to `dCd_pk`:
  `dCd = dCd_pk [2M^3 - 3(Md+Mp)M^2 + 6 Md Mp M + Md^2 (Md - 3Mp)] / (Md - Mp)^3`.
- `M > M_pk`: `dCd_pk`.
- From `M_s = min(M_pk, 1.2)` to 1.4 it is linearly blended toward the supersonic value; above 1.4 it is the
  supersonic value: `0.009216 / T` for a subsonic leading edge (`beta/T < 1`), else `0.009216 / beta`.
  `0.009216 = 4 * 0.048^2`, the linear-theory wave drag `4 tau^2 / beta` of a 4.8 % thick diamond.
- With upstream wings, the result is blended: `dCd = dCd_own (1 - I) + sum_i dCd_i w_i`; if `I > 0.99` the
  upstream value is used outright.

#### 5.D.3 Induced drag

    Cd_i = Cl^2 / (pi A e)                    M <= 0.8
    Cd_i = beta Cl^2 / (pi A e)               M > 1.4
    Cd_i = (s beta + (1 - s)) Cl^2/(pi A e)   transonic (s the smoothstep of B.3)

(`WAM:1531`, `WAM:1549`, `WAM:1597-1599`.) Note the supersonic form multiplies by `beta`, and `Cl` here already
includes the flap increment but not the stall reduction.

Oswald efficiency, Nita and Scholz (2012) (`AU:855-899`, called at `WAM:1514`):

1. Taper/sweep coupling: `dl = 0.45 exp(-0.0375 Lambda_LE_deg) - 0.357` (exp by the `(1+x/256)^256`
   approximation, `AU:573-585`); `l = lambda - dl`.
2. `f(l) = 0.0524 l^4 - 0.15 l^3 + 0.1659 l^2 - 0.0706 l + 0.0119`.
3. `e_theo = 1 / (1 + f(l) A)`.
4. Fuselage interference constant: `k_F = 0.974008` (from `1 - 2 (d/b)^2` with an average `d/b = 0.114`), so
   `e' = 0.974008 e_theo`.
5. Viscous term: `e = e' / (1 + 0.38 Cd0 pi A e')` (they use `Cd0` from D.1 including wave drag, i.e. a crude
   compressibility correction).

An older Shevell formula is left commented out (`AU:840-852`).

#### 5.D.4 Force

`D = -v_hat * Cd * S * q` (`WAM:1246`).

---

### 5.E Moments and point of application

FAR does not compute a separate pitching-moment coefficient for a panel (the `Cm` field is not set by the wing
model); moments arise purely from applying the panel force at a moving aerodynamic centre:
`part.AddForceAtPosition(F, AC)` (`WAM:1085`).

#### 5.E.1 Aerodynamic centre vs Mach (`WAM:757-792`)

Start from the wing centroid (A.2, the mid-chord at the MAC station). Offset along `f` (the in-plane flow direction;
it points in the direction the wing moves, i.e. toward the leading edge for normal flight), scaled by `c_eff`, then
multiplied by `cos^2 alpha` (so it vanishes at 90 deg):

| M | offset / c_eff |
|---|---|
| < 0.85 | 0.25 (quarter chord) |
| 0.85..0.9 | 0.25 + 2 (M - 0.85) k |
| 0.9..1.0 | 0.25 + (1 - M) k |
| 1.0..1.4 | 0.625 - 0.375 M (0.25 at M 1, 0.10 at M 1.4) |
| > 1.4 | 0.10 (i.e. 40 % chord) |

with `k = cos^2 Lambda_LE cos^2 alpha`. The forward bump between 0.85 and 1.0 (peaking at 0.25 + 0.1 k at M 0.9)
models transonic pitch-up, weaker for swept wings (comment `WAM:776`). For `nonSideAttach` panels there is no
offset (AC = centroid).

#### 5.E.2 Further AC shifts (`WAM:1605-1623`)

- Flap/camber shift, M <= 1 only: `+ dx_flap * f`, where `dx_flap` comes from F.5 and is first scaled by
  `|ACweight / Cl|` (clamped <= 1) when `|Cl| > |ACweight|` (`WAM:1529-1530`).
- Stall shift: `- (0.75/1.6) c * |Cl| * s * cos(alpha) * f` (aft), with `c = MAC_actual` (not the effective chord).

#### 5.E.3 Centre of lift in the editor

`FARCenterQuery` accumulates total force, torque about the origin (`r x F`) and a magnitude-weighted mean point
(`LEGACYferram4/FARCenterQuery.cs:73-80`); `TorqueAt(o) = T - o x F` (`:116-119`). The editor CoL marker runs every
wing's force at Mach 0.5 twice (the first pass into a dummy accumulator so flap interactions settle) (`BA:246-271`).

---

### 5.F Wing-wing interaction

Two layers: (1) classic FAR raycast neighbours for upstream effects and the AR factor; (2) in this fork, a geometric
"wing group" that measures the whole wing's aspect ratio. Both are rebuilt only when the vessel changes.

#### 5.F.1 Finding neighbours by raycast (`WI:250-338`, `WI:533-703`)

Per panel, in each of four in-plane directions (forward = part `up`, backward, left, right), rays are cast against
all colliders of the vessel's parts (layers Default, TransparentFX, Local Scenery, Disconnected Parts; plus Ignore
Raycast while dragging in the editor, `AU:...RaycastMask`):

- Chordwise (forward/backward): 5 rays from points along the mid-chord line at 10, 30, 50, 70, 90 % of the span,
  each of length `MAC` (`WI:533-564`).
- Spanwise (left/right): 5 rays from the 50 %-span mid-chord point, offset chordwise by -0.4, -0.2, 0, 0.2, 0.4 of the
  local chord (taper-interpolated), each of length `b_2` (`WI:566-606`).
- Small surfaces (`nonSideAttach`): 1 ray per direction from 0.7 MAC behind the root, length MAC (chordwise) or b_2
  (spanwise) (`WI:608-628`).

For each ray, hits are sorted by distance; the first hit on any vessel part reduces that direction's *exposure*
(starts at 1) by 0.2 (1.0 for the single small-surface ray). Among hits that are wing parts, the one whose normal is
most parallel (`|n . n_hit|`, ties broken by +0.01) is recorded as that ray's neighbour (`WI:630-703`).

Each ray's neighbour gets influence `0.2 * |n . n_neighbour|` (1/5 per ray); duplicates are summed
(`WI:439-471`). So a wing fully covering the 5 rays with parallel normals has influence 1.

#### 5.F.2 Upstream effects (`WI:753-928`)

Each evaluation, with `f` in part coordinates: `fy = f.y` (chordwise), `fx = f.x * attachSign` (spanwise). The
"upstream" list is the forward list if `fy > 0` else the backward list, weighted by `fy^2`; plus the right list if
`fx > 0` else the left, weighted by `fx^2`. For each upstream neighbour `i` (not shielded), with weight
`w_i = influence_i * direction^2`, accumulate (unnormalised sums):

- `c_up = sum c_eff,i w_i`, `b_up = sum b_eff,i w_i`, `S_up = sum S_i w_i`
- `CLa_up = sum CL_alpha_raw,i w_i`, `stall_up = sum s_i w_i`, `cosL_up = sum cosSweep_i w_i`,
  `amax_up = sum alpha_max_raw,i w_i`, `Cd0_up = sum dCd_wave,i w_i`, `I = sum w_i`
- `dalpha = sum (alpha_this - alpha_i sgn(n . n_i)) w_i` (the neighbour's AoA at its own body velocity; sign
  aligned if its normal is flipped)

The neighbour's values are whatever it last computed: the result depends on update order **(order dependence)**.

Blends applied to this panel when `I > 0` (`WAM:1409-1427`): lift slope (B.2), sweep cosine
`cosL = clamp(cosL (1 - I) + cosL_up, 0, 1)`, stall angle (C.1), upstream stall added to stall (C.2), wave drag (D.2).

Failure loads for a rear panel are scaled by `S / (S + S_up)` because the flap effect is all booked on the rear
panel (`WAM:1061-1062`).

#### 5.F.3 Aspect-ratio factor from neighbours (`WI:2714-2754`)

Covered fraction at the tip and at the root, weighted by flow direction:

- chordwise flow, `fy > 0`: `tipExp += leftExposure fy^2`, `rootExp += rightExposure fy^2` (left and right swapped
  if `fy < 0`); spanwise flow, `fx > 0`: `tipExp += backExposure fx^2`, `rootExp += forwardExposure fx^2` (swapped
  if `fx < 0`). The exposures are the raycast values of F.1 (1 = nothing there, 0 = all five rays hit).
- `tipCov = 1 - tipExp`, `rootCov = 1 - rootExp`, `m = tipCov + rootCov`.
- `ARFactor = 1 + m` if `m < 1`, else `2(2 - m) + 8(m - 1)`.

So a free panel has factor 1 (AR = semispan/chord, i.e. half the full-wing AR); a panel whose root is against a
fuselage or another panel gets 2 (the full wing's AR); with both ends covered it climbs to 8 (an end-plated wing).
Without wing groups, `effective_AR = AR_t,eff * ARFactor` (`WI:1094-1096`).

#### 5.F.4 Whole-wing aspect ratio (this fork; on by default, `FARDebugAndSettings.cs:754`)

`SpanChainedAR` (`WI:1090-1105`) replaces `AR_t * ARFactor` with a measured whole-wing value when the panel belongs to
a "wing group" (a control surface takes the group of the wing it hangs on).

Grouping (`WI:1119-1475`), all in the vessel root part's frame:

- Panels join if *linked*: normals within 30 deg (`|n_a . n_b| >= 0.866`), and their outlines touch: either centres
  within `h = 0.2 + 0.25 min(chord)` of each other's plane and no separating axis with a 0.05 m gap (overlap), or a
  sampled point of one outline lies within 0.05 m of the other's outline and within `h` of its plane (`WI:1794-1904`).
  Outlines are the convex hull (Andrew's monotone chain) of the part's mesh vertices projected on its plane, with the
  control surface's movable section put back at rest (`WI:1591-1665`).
- A "sliver" (`b_2 < 0.08 MAC`) only links if in contact over at least half its chord (`WI:1126`, `WI:1668-1680`).
- Shielded panels (voxel exposure < 0.1 S) do not lift and are not members, but can *bridge* a gap along the span
  between members on the same side of the centreline (`WI:1382-1466`, `WI:1526-1538`).
- Wing panels and control surfaces are grouped separately; a control surface is "on" a wing if it touches it along at
  least 50 % of its own span (hinged), or is joined edge to edge with one that is (`WI:1130`, `WI:1686-1740`,
  `WI:2429-2465`).

Measurement (`WI:1987-2155`), along the vessel's flow axis `f` (the root part axis along which most wing area has its
chord, voted by area, `WI:1950-1977`), span axis `s = n x f`:

- Project all member planform corners to (u along f, v along s). Sort span stations; between each pair, sample 4
  sub-stations; at each, the merged chord coverage of members (interval union), or of bridges if no member covers.
  Integrate span `B2` and area. Fit the mid-chord line u(v) by chord-weighted least squares; its slope magnitude is
  the whole wing's `tan Lambda_half` (`WI:2074-2110`).
- Area is rescaled to FAR's panel areas (`area *= sum S_i / sum trapezoid areas`). Overlap share
  `max(0, 1 - memberArea/trapezoidArea - 0.03)` gives the lifting area `LiftArea = sum S_i (1 - overlap)`
  (`WI:2111-2119`).
- End exposures (`WI:2583-2669`): an end is covered (0) if a non-wing part attached to a member lies beyond it (the
  fuselage at the root, a pod at the tip); otherwise exposure = 1 - (fraction of the end chord covered by other parts'
  mesh bounding boxes just beyond the end, within 0.05 m and the plane height band).
- Root on body: if not straddling the centreline and a body holds one end, the tip-to-tip span is
  `2 |v_tip - c_body|`; if that exceeds the measured span and no other lifting panel lies between root and centre,
  the wing is "rooted on body"; the body strip area between the roots is integrated along the root edge
  (`WI:2134-2152`, `WI:2211-2281`), else approximated as `chord_root (tipToTip/2 - span)`.
- Aspect ratio (`WI:2474-2484`), with `A = Area + ControlArea`, covered ends `cMin, cMax` (= 1 - exposure):
  - straddles the centreline: `B2^2 / A * (1 + 0.25 (cMin + cMax))`
  - root on body: `TipToTip^2 / (2 (A + BodyStrip)) * (1 + 0.25 cTip)`
  - otherwise (half wing): `B2^2 / A * (1 + cRoot + 0.5 cTip)` (the covered root doubles it, like ARFactor)
- Body lift factor (`WI:1360-1361`): `F_body = (LiftArea + ControlArea + BodyStrip_if_rooted) / (PanelArea +
  ControlArea)`, used as the multiplier in B.2 (slender-body carry-over: the panels carry the lift of the body
  strip between roots; overlapping panels lift once).
- A group is used only if it has more than one panel, or one panel rooted on the body at the mirror centreline
  (`WI:1111-1112`); otherwise the classic `AR_t * ARFactor` applies.

Caching: groups are keyed by a per-vessel generation counter that is bumped when the vessel's shape or shielding
changes (`WI:387-437`); panel shapes cache their hull until the mesh or planform changes (`WI:1164-1226`).

#### 5.F.5 Flap / camber effect from an upstream panel (`WI:814-845`, `WI:118-157`)

Only when `M < 1` (`MachCoeff = clamp(1 - M^2, 0, 1)`).

- Flap chord ratio `E = c_this / (c_this + c_up)`.
- Flap effectiveness (thin-aerofoil): `tau(E) = 1 - (theta - sin theta)/pi` with `theta = acos(2E - 1)`, tabulated at
  E = 0, 0.1, ..., 0.9, 1 as a smooth curve (`tau(0)=0`, `tau(0.1)=0.395`, `tau(1)=1`).
- Moment per lift of a flap: `dCm/dCl(E) = (sin 2theta - 2 sin theta) / (8 (pi - theta + sin theta))`, tabulated
  at the same stations.
- `WingFrac = min(1, b_this / b_up)`, `FlapFrac = min(1, b_up / b_this)`.
- `dCl = tau CLa_up dalpha (S FlapFrac + S_up WingFrac) / S - FlapFrac CLa_up dalpha` (the second term removes the
  lift the rear panel already makes at its own angle).
- `ACweight = tau CLa_up dalpha (S FlapFrac + S_up WingFrac)/S * MachCoeff` (the whole flap lift, for weighting the
  AC shift).
- `dx_flap = (dCm/dCl + 0.75 (1 - E)) (c_this + c_up)`.
- `ClIncrementFromRear = dCl * MachCoeff`.

The increment is booked entirely on the rear panel (the flap), whose own AoA already contains its deflection.

#### 5.F.6 Biplane interference (`WI:329-335`, `WI:473-531`)

Two rays from the wing centroid along `+n` and `-n` (length `b_2`). For each hit wing at distance `d`:
`v = 1 - (1 - d/b_2) |n . n_hit|`, keep the minimum per direction (1 if none).
`ClInterferenceFactor = 0.5 v_up + 0.5 v_down`, multiplying `Cl` (and the reported slope) at the end.

#### 5.F.7 Voxel shielding (`WAM:287-351`)

From the voxel model each wing gets projected areas on its two faces (`kN`, `kP`); `exposed = min`, `total = max`,
averaged across symmetry counterparts. `isShielded = exposed < 0.1 S`. A shielded panel produces no force at all
(`WAM:955`, `WAM:1099-1102`). A shielded control surface counts as unshielded when deflected more than 5 deg
(`CS:796-807`). Shielded panels are skipped as upstream neighbours (`WI:902-903`).

---

### 5.G Control surfaces

#### 5.G.1 Mapping of inputs to deflection (`CS:820-954`)

Per surface, geometric "location" coefficients are computed when the vessel changes, from the part normal `n_p`,
the vessel reference axes (`forward`, `right`, `up`; in the editor the root part's) and the direction `d` from the CoM
to the part:

- `Pitch = (n_p . forward) sgn(d . up)`
- `Yaw = -(n_p . right) sgn(d . up)`
- `Roll = (n_p . forward) sgn(d . -right) + (n_p . right) sgn(d . forward)`
- `BrakeRudder = n_p . forward`, `BrakeSide = sgn(d . right)`
- `AoAsign = sgn(up_p . up)` (surface mounted backwards)

(KSP's vessel `forward` is the belly-down axis and `up` the nose; these signs encode "a horizontal surface behind the
CoM pitches", "a vertical one behind yaws", "a horizontal one off to the side rolls".)

Desired control deflection (deg):

    d_ctrl = maxdeflect * 0.01 * ( Pitch * pitch * pitchaxis + Yaw * yaw * yawaxis + Roll * roll * rollaxis
                                    + BrakeRudder * max(0, BrakeSide * yaw) * brakeRudder )
             + alpha_undeflected_deg * pitchaxisDueToAoA * 0.01        (only if V > 5 m/s)
    d_ctrl *= AoAsign * dynamicFactor
    d_ctrl  = clamp(d_ctrl, -|maxdeflect|, |maxdeflect|)

`pitchaxis` etc. are percentages (-100..100, default 100; `pitchaxisDueToAoA` -200..200, default 0)
(`CS:79-117`). `pitch, yaw, roll` are the stick in [-1, 1].

Dynamic deflection (optional, `CS:956-966`): `factor = clamp( (V0/V)^k / (rho/rho_SL), minControl, 1 )`, defaults
`V0 = 200 m/s`, `k = 2`, `minControl = 0.1` (`CS:195-223`), applied only when `rho > 0.01`.

#### 5.G.2 Flaps and spoilers (`CS:903-917`, `CS:647-660`)

- Flap: 4 settings 0..3 (default 2 in the field, but forced to 0 unless `isFlap`); desired
  `d_flap = maxdeflectFlap * flapLocation * level / 3`. `flapLocation = sgn(n_p . vessel forward)` for mirror
  symmetry or no symmetry, else `sgn((p_part - p_parent) . n_p)`.
- Spoiler: `d_flap = maxdeflectFlap * spoilerLocation` while braking (`spoilerLocation = -flapLocation` for mirror
  symmetry), else 0. Bound to the Brakes action group by default (`FARAction.cs:70-78`).
- A surface is flap or spoiler, not both.

There is no separate flap lift/drag increment: a flap is just a panel at a larger incidence, plus the camber
increment of F.5 if it is behind a wing.

#### 5.G.3 Deflection rates (`CS:998-1060`)

- Stick part: first-order lag, `d += clamp(dt (d_des - d)/tau, -0.6|err|, 0.6|err|)`, snap when `|err| < 0.01`;
  `tau = 0.25 s` (`FARAeroData.cfg`, `ctrlSurfTimeConstant`).
- Flap/spoiler part: constant rate `max(|maxdeflectFlap|, |d|)/tau` deg/s, snap when `|err| < 0.1`;
  `tau = 10 s` for flaps, `0.75 s` for spoilers.
- Total `d = d_flap + d_ctrl`. On scene start it is set directly.

#### 5.G.4 How deflection changes lift (`CS:1065-1100`, `CS:968-983`)

The panel's effective normal is rotated about its span axis by `d * ctrlSurfFrac` (deg -> rad), and the panel's AoA
is computed against that normal; so the whole panel area acts as if its incidence changed by `ctrlSurfFrac * d`. For
a full-flying surface (`ctrlSurfFrac = 1`) that is exact; for a wing with an integral aileron it is a crude
effectiveness factor (there is no `tau(cf/c)` here; that only enters via F.5 when the surface is a separate part
behind a wing).

#### 5.G.5 Control authority reported to KSP's SAS (`CS:516-536`)

Max moment = `r_AC x (FinalLiftSlope * liftDir * maxdeflect * pi/180 * q S)`, in vessel axes, times
`pitchaxis * Pitch * 0.01` etc., absolute; same magnitude both ways.

---

### 5.H Aerodynamic structural failure

- Templates `FARAeroStress.cfg`: `wingStress`: `YmaxStress = 70`, `XZmaxStress = 40`; `ctrlSurfStress`: 140 and 60.
  The config says the units are kPa on projected area (a code comment says MPa; kPa is consistent with kN forces).
  Other (body-part) templates: structural 500/100, crewed 500/300, rocket tank 500/30, aircraft tank 500/50, SRB
  500/105.
- Wing limits (`WAM:906-923`): `Y_max = 70 S`, `XZ_max = 40 S` (kN), times `massMultiplier^p`.
- Control surface limits (`CS:680-699`): `Y_max = Y_wing (1 - f) + 140 S f`, `XZ_max = XZ_wing (1 - f) + 60 S f`,
  `f = ctrlSurfFrac` (each with the mass multiplier power).
- Check every physics frame in flight (`WAM:1060-1083`): force scaled by `S/(S + S_up)` (F.2); component along the
  panel normal vs `Y_max`, in-plane magnitude vs `XZ_max`, both times `failureScale * (1 + 1000 * submergedPortion)`.
  `failureScale` is 1 above water; under water it is `max(depth, 1) * 814.51 * 0.05` (`AU:600-609`). Because force
  is `q S C`, this is equivalent to `q * Cn > 70 kPa` (normal) for a wing: dynamic-pressure based.
- On failure: the part is decoupled from its parent (not destroyed), a flight-log entry is written, the vessel gets an
  `AerodynamicFailureStatus` message, and an explosion effect is played if enabled (default on)
  (`FARDebugAndSettings.cs:741-745`).
- Mass constants **(bug?)**: `FARAeroData.cfg` sets `massPerWingAreaSupported = 0.04 t/m^2` and
  `massStressPower = 0.85`, but these load into `FARAeroData` statics (`Settings/FARAeroData.cs:33-37`) and nothing
  copies them to the `FARAeroUtil` fields the wing code reads, which therefore take their fallbacks `0.05` and `1.2`
  (`AU:78-79`, `AU:347-353`). I found no other assignment.
### 5.J Heating, water, and other per-wing behaviour

- No wing-specific thermal model in the wing code; the only temperature use is the external (or shock) temperature for
  the Reynolds number (`WAM:1203-1214`, `BA:129-149`). Heating is FAR's part-level/voxel concern.
- Water (`WAM:974-1057`): density is blended with the ocean (`oceanDensity * 1000 * submerged`); the force is split
  into drag and lift parts; the water share of drag is scaled by `min(submergedDragScalar, 1)` and lift by stock's
  scalars; wing lift is cut by a factor that is a quadratic near 0 and 1 submersion and 0.01 in between; extra water
  drag is fed to the part module (`hackWaterDragVal += 5 |F_drag,water| / (m |v|)`).
- Numerical damping (`WAM:1278-1282`): the force is scaled down so that one physics step cannot change the part's
  momentum by more than 67 %: `F *= min(1, 0.67 m V / (|F| dt))`. This also applies in editor evaluations (using the
  flight rigid-body mass).
- Mass model: A.6.

---

### 5.K Per-frame cost and caching

Rebuilt only on vessel change (`OnVesselPartsChange`, editor attach/detach, re-voxelisation):

- Neighbour raycasts: 4 directions x 5 rays (1 for small surfaces) + 2 interference rays per panel (`WI:250-338`).
- Exposure factors from the voxel model and shielding (`WAM:287-345`).
- Wing groups: generation counter per vessel; panel hull from mesh vertices cached per part until its mesh or planform
  changes; groups built lazily on first use (`WI:387-437`, `WI:1164-1226`, `WI:1367-1475`).
- Geometry constants: area, sweep perpendiculars, centroid, stress limits (`WAM:876-924`).
- Prandtl-Meyer tables per body (`AU:726-751`); flap curves once (`WI:107-157`).

Per physics frame, per unshielded panel (`WAM:951-1116`): centroid transform, point velocity, AoA (1 asin), effective
geometry and sweep (a few dot products and sqrt), lift slope (1 sqrt), neighbour sums over a handful of upstream
panels (each reading the neighbour's AoA: one more asin), stall update, Oswald (cheap polynomials), the Mach-regime
branch (supersonic: 2 oblique-shock cubics + 2-4 PM table lookups and powers), AC computation, failure check,
`AddForceAtPosition`. No raycasts and no allocations in steady state. Per-wing persistent state: stall fraction,
control deflections (current and desired, stick and flap separately), deflected normal, and the last-computed
neighbour-visible values (raw slope, stall, cos sweep, raw alpha_max, wave Cd0, effective c and b).

---

### 5.L Approximations, hacks, magic numbers, and suspected bugs

Magic numbers: critical Cl 1.6; stall ramp gains 10 and 25 per rad; post-stall Cl factor 0.769 and Cd factor 3;
stall AC shift 0.75/1.6; supersonic stall angle 60 deg; transonic beta^2 floor 0.19 (M 0.9); supersonic beta floor
sqrt(0.44) (M 1.2); diamond half angle 0.05 rad; wave drag constant 0.009216 and DATCOM 0.8, 1.1, 0.025; LE-factor
fit constants 1.57, 0.28, 0.25, 1.43, 0.375; Oswald constants (Nita-Scholz) and k_F = 0.974008; skin friction
x1.08 roughness, x1.1 thickness, x2 faces; Cd_max table; AR clamp 0.25..30; ARFactor up to 8; 0.2 exposure per ray;
shielding threshold 0.1 S; control surface unshields beyond 5 deg; AC offsets 0.25/0.10 MAC and the 0.85..1.4
transonic schedule; numerical damping 0.67; mass 0.05 t/m^2 (effective), stress power 1.2 (effective).

Comments / quirks noted in the source:

- The class summary calls the model "Prandtl lifting line theory" with "placeholder" transonic handling (`WAM:58-62`).
- `ShockWaveCalculation` clamps `sinBeta` and throws the result away (`WAM:1720`).
- `CalculateAoAmax` uses the previous evaluation's blended slope (`WAM:1397-1399`).
- Own stall angle is not weighted by `1 - I` when upstream wings exist (`WAM:1413-1427`).
- The flap increment is multiplied by this panel's `|sin alpha|` (`WAM:1526-1527`, `WAM:1575`).
- Leading-edge sweep conversion uses `2/AR_t` with `AR_t` = half the full AR (`WAM:1843-1846`).
- `Cd_max` is discontinuous at M = 1 (`WAM:1855-1866`).
- Upstream sums are not normalised by total influence; partial overlap shrinks `c_up`, `b_up` in F.5.
- Interaction results depend on evaluation order (neighbours' last state), in flight and in the editor.
- Configured `e`, `S` are overwritten (`WAM:878`, `WAM:1298`).
- Config values for mass per area and stress power never reach the code that uses them (H).
- Products of inertia not converted to kg m^2 (`SDC:221-223`); control-surface location set with an undivided CoM
  sum (`SDC:133`).
- Rate-derivative units and sign unclear (I.3).
- Trim solves only for Cl, not Cm = 0.
- `PrecomputeCenterOfLift` swallows all exceptions ("FIX ME!!! Yell at KSP devs", `WAM:674-679`).
- Editor skin friction defaults to 0.005, "roughly double the true value at sea-level Reynolds numbers" (`WAM:603-614`).
- `FARCenterQuery` comments: the force-weighted mean position "doesn't mean much" unless forces are parallel
  (`FARCenterQuery.cs:99-100`).
- Control-surface animation notes from DaMichel on KSP zeroing the transform after load (`CS:895-900`).
- The "whole-wing AR" extension (F.4) is large heuristic geometry (gaps 0.05 m, heights 0.2 + 0.25 chord, 30 deg
  coplanarity, 3 % overlap allowance, hinge share 50 %, sliver ratio 0.08, centreline margin 0.05 m, root/tip
  "near" 0.02 span + 0.05 m); for a Nova port with explicit wing definitions, the AR, sweep and body-strip numbers
  would better be authored or computed from the designed planform than inferred from meshes.

## 6. Stability analysis in the editor

### 6.1 InstantConditionSim: one static evaluation (`ICS:173-375`)

Inputs: alpha, beta, phi (deg), alphaDot, betaDot, phiDot (deg/s, treated as body rates), Mach, pitch input, flap
setting, spoilers.

- Reference frame: SPH: forward = z, up = y; VAB: forward = y, up = -z (`ICS:186-203`).
- Unit wind vector `v = forward cos a cos b + right (sin phi sin a cos b + cos phi sin b) - up (cos phi sin a cos b -
  sin phi sin b)`; lift-down axis `-forward sin a + right sin phi cos a - up cos phi cos a`; side axis `v x liftDown`
  (orthonormal by construction) (`ICS:222-246`).
- Angular velocity `omega = forward (phiDot - sin a betaDot) + right (cos phi alphaDot + cos a sin phi betaDot) + up
  (sin phi alphaDot - cos a cos phi betaDot)` (`ICS:248-250`).
- For each wing: evaluate once at `v` (updates interactions), set control-surface state (pitch input, flaps,
  spoilers), then evaluate again at `v + omega x (AC - CoM)` (normalised), density 2 so q = 1/1000 and force * 1000
  is `C * S` (`ICS:256-313`). Accumulate `Cl = -F.liftDown`, `Cy = F.side`, `Cd = -F.v`; moment `M = -(r x F)`:
  `Cm = M.side`, `Cn = M.liftDown`, `C_roll = M.v`. The order of panel evaluation therefore matters for interaction
  (each sees neighbours' last state).
- Body (voxel) aerodynamics: every `FARAeroSection` adds its force via its prediction path at the same unit velocity
  (Reynolds per length 10000 and skin friction 0.005 by default) into a `FARCenterQuery`; its force and torque about
  the CoM are added (`ICS:317-344`). Wings appear to be voxelised too (they are only excluded from choosing the
  vehicle's main axis, `FARAeroComponents/VehicleAerodynamics.cs:495-503`), so wing parts contribute to body cross-
  section/wave drag as well as to their own panel force **(unsure; not traced through the voxel code)**.
- Reference values: area = sum of counted wing areas (control surfaces always counted); MAC and span = area-weighted
  means of the panels' *effective* `c_eff` and `b_eff` (so "span" is a mean panel semispan, not the wingspan); with
  no wings: max body cross-section, body length, span 1 (`ICS:346-360`). Normalisation: `Cl, Cd, Cy /= area`,
  `Cm /= area*MAC`, `Cn, C_roll /= area*span`.
- Static sweeps (`SweepSim.cs`): Mach sweep at fixed AoA; AoA sweep up then back down (without resetting stall, so
  the second branch shows the hysteresis); L/D plotted as `0.1 Cl/Cd` (scaled for the graph).

### 6.2 Trim (`SDC:310-345`)

- Effective gravity `g_eff = mu/r^2 - u0^2/r` (centrifugal relief) (`SDC:311-313`).
- Required `CL = m g_eff / (q S)` with `q = rho u0^2/2`, `u0 = M a` (`SDC:250-251`, `SDC:314`).
- Secant method on `alpha` for `Cl(alpha) - CL_req = 0`, starting points 0 and 10 deg, tolerances 1e-4, limits
  [-90, 90] deg (`SDC:319-327`, `ICS:407-416`). Elevator input 0 in trim (trim is by AoA, not by Cm = 0: the analysis
  linearises about an untrimmed-in-pitch condition **(note)**). If not converged, uses alpha = 0. The output flags
  "<" or ">" when the achieved Cl differs by more than 10 %.

### 6.3 Derivatives (finite differences, all one-sided forward) (`SDC:375-516`)

Nominal at the trim alpha. `q, S, c (MAC), b (span), m, u0, I` as above. All perturbation runs recompute the full
static model.

| derivative | perturbation | formula |
|---|---|---|
| Zw | alpha + 2 deg | `-(qS/(m u0)) (dCl/da + Cd)` |
| Xw | same | `-(qS/(m u0)) (dCd/da - Cl)` |
| Mw | same | `(qSc/(Iy u0)) dCm/da` |
| Zu | Mach + 0.05 | `-(qS/(m u0)) (M dCl/dM + 2 Cl)` |
| Xu | same | `-(qS/(m u0)) (M dCd/dM + 2 Cd)` |
| Mu | same | `(qSc/(Iy u0)) M dCm/dM` |
| Zq | alphaDot = -0.05 | `-(qSc/(2 m u0)) dCl/dq*` |
| Xq | same | `-(qSc/(2 m u0)) dCd/dq*` |
| Mq | same | `(qSc^2/(2 Iy u0)) dCm/dq*` |
| Z_de | pitch input 0.1 | `-(qS/m) dCl/de` |
| X_de | same | `-(qS/m) dCd/de` |
| M_de | same | `(qSc/Iy) dCm/de` |
| Y_beta | beta + 2 deg | `(qS/m) dCy/db` |
| L_beta | same | `(qSb/Ix) dCroll/db` |
| N_beta | same | `(qSb/Iz) dCn/db` |
| Yp, Lp, Np | phiDot = -0.05 | `qSb/(2 m u0)`, `qSb^2/(2 Ix u0)`, `qSb^2/(2 Iz u0)` times dC/dp* |
| Yr, Lr, Nr | betaDot = -0.05 | same scalings, dC/dr* |

`da`, `db` are 2 deg in radians. The rate perturbations are `-0.05` "deg/s" at unit airspeed but the difference is
divided by `+0.05` (no degree conversion, no sign flip), and then scaled as if it were a derivative with respect to
the non-dimensional rate `q c/(2V)`. I could not reconcile these units: by my reading the rate derivatives are off by
a factor of about `(c/2)(pi/180)` and possibly by sign relative to a textbook `Mq` **(unsure: verify numerically
before porting; better to implement textbook non-dimensional rate derivatives directly)**. The Rodhern comments
explain the sign changes on Zq, Xq, Ze, Xe to align them with Zu, Xu (`SDC:391-393`, `SDC:429-430`, `SDC:447-448`).

Mass properties (`SDC:98-226`): CoM and mass from part masses (resources and physicsless children folded into their
physical parent, `AU:442-465`); inertia from parallel-axis terms plus each rigid body's principal inertia rotated by its
inertia-tensor quaternion; axes mapped x <- part z, y <- part x, z <- part y. `Ix, Iy, Iz` are converted from t m^2 to
kg m^2 (x1000) but `Ixy, Iyz, Ixz` are not **(bug: products of inertia are 1000x too small)**. The control-surface
state is set inside the first loop with the CoM accumulator before it is divided by the mass **(bug?)** (`SDC:133`).

The GUI shows each derivative in green/red against an expected stability sign (`StabilityDerivGUI.cs:443-454`):
Zw -, Zu -, Xu -, Mw -, Mq -, M_de +, Y_beta -, Yr +, L_beta -, Lp -, Lr +, N_beta +, (Nr presumably -); others
unsigned. It also shows reference area, MAC, span, moments and products of inertia, u0, trim Cl, Cd and AoA.

### 6.4 Linear time simulation (`SDS:48-246`, `RK:48-151`)

Longitudinal, state `x = [w, u, q, theta]` (m/s, m/s, rad/s, rad):

    w' = Zw w + Zu u + (Zq + u0) q
    u' = Xw w + Xu u + Xq q - g theta
    q' = Mw w + Mu u + Mq q
    theta' = q

(no `g sin` term in w', no M_wdot; the control column [Ze, Xe, Me] is built but not used.)

Lateral, state `x = [beta, p, r, phi]` (rad, rad/s):

    beta' = (Yb/u0) beta + (Yp/u0) p + (Yr/u0 - 1) r + (g cos(alpha0)/u0) phi
    p'    = L'b beta + L'p p + L'r r
    r'    = N'b beta + N'p p + N'r r
    phi'  = p

with primed derivatives `L' = (L + (Ixz/Ix) N)/(1 - Ixz^2/(Ix Iz))`, `N' = (N + (Ixz/Iz) L)/(1 - Ixz^2/(Ix Iz))`
(`SDS:64-82`). `alpha0` (trim AoA) stands in for the pitch angle (level flight).

Integration: classical RK4 with fixed step (default dt 0.01 s, end time 10 s), aborting on NaN/Inf
(`RK:72-147`, `StabilityDerivSimulationGUI.cs:72-81`). Initial conditions entered in the GUI (w, u in m/s; q, theta,
beta, p, r, phi in degrees, converted to radians). Plotted values are converted back to degrees and clamped to +-50.

### 6.5 Other editor outputs (brief)

- `PerformanceEnvelopeCalculator.cs`: per (Mach, altitude) cell, trims L = W by AoA (fixed-point passes including the
  lift component of thrust), finds the throttle for T = D from an engine deck, and derives top speed, ceiling and
  endurance from the grid; also flags engine over-temperature (`:21-36`, `:97-150`).
- Flight `StabilityAugmentation.cs`: simple PID loops on roll angle (wing leveller kP 0.5, kD 1, kI 0.5), sideslip
  (kD 1), AoA (kD 1), an AoA limiter (kP 0.25 outside -10..20 deg), and a dynamic-pressure input scaler
  `min(1, q_ref/q)` with `q_ref = 20 kPa`; a PID output is `-(kP e + kD de/dt + kI int e)`, clamped to [-1, 1], and
  suppressed while the pilot gives input (`:162-286`, `:330-370`).

## 7. Atmosphere and flow inputs; heating

### 7.1 Gas properties (`FARAtmosphere.cs`)

FAR uses KSP's own atmosphere: the body's pressure curve and its temperature (base curve plus latitude and time
offsets). These can be replaced by delegates registered by other mods (`FARAtmosphere.cs:163-450`). Properties:
- density `ρ = p/(R T)`;
- speed of sound `a = sqrt(γ R T)` (`FARAtmosphere.cs:137-151`);
- `γ` and `R` from the body (also replaceable);
- wind: a delegate returning a vector, zero by default (`FARAtmosphere.cs:176-178`, `269`). It is subtracted from
  every part velocity (`APM:687`, `MFI:126-128`).

In flight the vessel module reads KSP's own `vessel.atmDensity` and `vessel.mach` (`FVA:274-283`).

### 7.2 Viscosity and Reynolds number (`AU:633-683`)

- **Viscosity.** Sutherland's law with a constant of 110 K:
  `μ(T) = μ₀ (T/T₀)^{3/2} (T₀ + 110)/(T + 110)`. The reference values are per body (`FARAeroData.cfg`):
  - most bodies: `μ₀ = 1.7894×10⁻⁵ Pa·s` at `T₀ = 288 K`;
  - Eve and Duna: `7×10⁻⁵` at 194.5 K;
  - Jool: `8.638×10⁻⁶`.
- **Reference temperature** (Eckert type) for compressible boundary layers:
  `T* = T_∞ (1 + 0.58·r·(γ−1)/2·M² + 0.032 M²)`, with recovery factor `r = 0.843`.
- **Reynolds number.** `Re = ρ V ℓ / μ(T*)`.
  - For the body sections `ℓ` is the vessel length `L`, and the per-length value `Re/L` is passed on for the crossflow
    `Re_c` (`FVA:284-310`).
  - For wings `ℓ` is the panel's effective chord (§5.D.1).
  - The temperature for `Re` is `FARAtmosphere.GetTemperature`, the body's base altitude curve unless customised
    (`FVA:288`, `FVA:391-398`).
- **Pseudo-Knudsen number.** `Kn* = M/(Re + M)` (§3.2).

### 7.3 Compressible-flow helpers (`AU:371-425`, `AU:754-818`)

- isentropic stagnation ratio `(1 + (γ−1)M²/2)^{γ/(γ−1)}`;
- Rayleigh pitot formula;
- normal-shock pressure ratio and downstream Mach;
- weak oblique-shock angle from the closed-form cubic (NASA CR-187173), and the maximum-deflection shock angle;
- Prandtl–Meyer function, tabulated per body γ from Mach 1 to 250, and its inverse (`AU:190-260`).

The body model's sonic Cp uses its own γ = 1.4 closed forms instead (§3.4).

### 7.4 Heating and thermal

FAR has **no thermal model of its own**. It hooks KSP's stock thermal integrator through ModularFlightIntegrator
(`MFI:42-249`). With the default `exposedAreaUsesKSPHack = true` (`FARConfig.cfg:9`), the convective "exposed area" is
stock's drag-cube `ExposedArea`, because "stock exposed area is actually weighted by some function of Mach number,
otherwise heating is much lower" (`MFI:224-231`). To make stock's drag cubes roughly fit:
- FAR resizes every stock drag cube to the part's mesh bounds (§1.1.6);
- FAR still calls `DragCubes.SetDrag` each frame (`MFI:144-148`).

With the setting off, FAR feeds its voxel data into stock heating instead (`MFI:62-81`, `MFI:201-249`):
- the six projected areas go into stock's `AreaOccluded`;
- radiative area = the part's total exposed voxel face area;
- exposed (convective) area = the voxel projected area seen along the flow;
- sun and body areas = the voxel projected areas toward the Sun and the planet.

`exposedAreaLimited` caps the exposed area at the radiative area.

**(unsure)** In the default (hack) branch, `UpdateThermodynamicsPre` sets `radiativeArea` from stock's base routine.
The registered radiative override (FAR's total area) may still run, depending on the order in which ModularFI calls
them.

Shock temperature for wings' `Re` uses stock's formula with its `PhysicsGlobals` constants (`BA:129-149`). The
GPU "Exposure" renderer (§1.9) is off by default and feeds nothing.

## 8. Per-frame cost: what is precomputed and what is evaluated each frame

### 8.1 On structure change (asynchronous, on worker threads; at most once per 80 physics ticks)

Steps 1–5 build the body model; steps 6–7 set up the wings:

1. **Mesh gathering and transforms** (main thread). Mesh *rebuilds* happen only on events (§1.1.7–1.1.8). Otherwise only
   the stored vertices are re-transformed.
2. **Main axis** (main thread, `VA:400`).
3. **Voxelisation, interior fill and cross-section extraction** (worker). This is the dominant cost: `O(N_vox)` cells
   plus all triangles, `N_vox` = 250k for a controllable vessel.
4. **Area distribution** (worker):
   - ducting correction;
   - Gaussian smoothing and the second-derivative filter, `O(n_sect · m · passes)`;
   - the sonic Cp, which is an `O(n_sect²)` convolution, done once at Mach 1.2;
   - critical Mach;
   - building and baking the curves of every section (6 + 6 + 3 Hermite knots), and merging sections.
5. **Hand-over.** The voxel grid is freed in flight (`VA:447-453`). The new section and module lists are swapped in
   on the next `FixedUpdate` (`FVA:226-255`, double buffer `VA:204-244`).
6. **Wing set-up**, triggered by the swap:
   - shielding from voxel areas;
   - neighbour raycasts (20 + 2 per panel);
   - wing groups (convex hulls, cached per part);
   - stress limits (`VA:246-276`; §5.K).
7. **Editor**: the same, plus a hash of part positions that suppresses re-voxelising when nothing moved (§1.6.2).

### 8.2 Every physics frame, per vessel in atmosphere (`FVA:222-316`)

1. **Once per vessel:** Mach, `Re` (one Sutherland evaluation), `Cf` and `Kn*`.
2. **Per part:** its velocity and angular velocity in its own frame.
3. **Per section** (typically tens to about 200):
   - three Hermite curve evaluations, done once per section;
   - then, per part in the section, about 30 flops, 2 square roots and 1 or 2 short table lookups (the crossflow
     curves).
4. **Intake ram drag.**
5. **Per part:** the q-scaling and `AddForce`/`AddTorque`, and the stress check (§9).
6. **Per unshielded wing panel**, separately in the wing module's `FixedUpdate`, about a few hundred flops: one
   `asin`, the neighbour sums, and in supersonic flight two oblique-shock cubics plus Prandtl–Meyer lookups (§5.K).

No raycasts, voxel work or allocation happen per frame in steady flight.

### 8.3 Predictions

`SimulateAeroProperties` (`FVA:318-458`) evaluates the same sections and wings at an arbitrary velocity and altitude
for trajectory predictors and the editor. The wings are iterated up to `MaxPredictionPasses` times until no wing's
Cl, Cd or stall changes, so the result does not depend on the interaction order (`FVA:460-512`). The last result is
cached against model, atmosphere and modifier versions (`FVA:455-457`).

## 9. Aerodynamic structural failure

Structural failure is on by default (`allowStructuralFailures = true`, `FARDebugAndSettings.cs:741`). There are two
paths.

### 9.1 Body parts (`APM:357-369`, `APM:415-421`, `APM:698-743`; `Settings/FARAeroStress.cs:84-...`; `FARAeroStress.cfg`)

**Stress template.** Chosen from the part's crew and resources. The first matching template wins and later ones can
override it, in config order (stress values in kPa):

| template | Y max | XZ max | selected when |
|---|---|---|---|
| structural | 500 | 100 | default |
| crewed | 500 | 300 | the part has crew |
| rocket fuel tank | 500 | 30 | any stack-priority-flow resource |
| aircraft fuel tank | 500 | 50 | only LiquidFuel, Kerosene or AvGas |
| SRB | 500 | 105 | only solid fuels |

Parts with ablator skip this and keep the structural template.

**Limits.** With `A = (total exposed voxel face area)/6`, a crude mean projected area:
- `F_Y,max = A·Y_max`;
- `F_XZ,max = A·XZ_max`;
- unlimited if `A ≤ 0.1 m²`, or for parachutes and ablative parts (`APM:357-369`).

**Check.** Every unpacked physics frame, after the q-scaling, on the part's voxel-body force only (wing panel forces
are checked separately). The part fails if:
- the part-local `+y` component exceeds `F_Y,max·(1 + 1000·submerged)` (signed: only tension or compression along +y
  is tested, not −y); or
- the in-plane (x,z) magnitude exceeds `F_XZ,max·(1 + 1000·submerged)` (`APM:698-704`).

The limit is effectively a dynamic-pressure × coefficient threshold: `q·C·S_ref > stress·A`.

### 9.2 Wings and control surfaces

See §5.H.
- Wing limits are 70 kPa (normal) and 40 kPa (in-plane), times `S`.
- Control-surface limits are 140 and 60, blended by `ctrlSurfFrac`.
- Both are scaled by `massMultiplier^1.2`.
- The checked force is scaled by `S/(S + S_upstream)`.

### 9.3 On failure (`APM:706-743`)

- A procedural fairing is deployed.
- Otherwise every child is decoupled, last first, and the part decouples from its parent. Parts are not destroyed.
- A flight-log line is written and the vessel is sent `AerodynamicFailureStatus`.
- If `aeroFailureExplosions` is on (the default), an explosion effect scaled by `0.0005·area` is played.
- Under water the limits are scaled by `max(depth, 1)·814.5·0.05` (`AU:589-609`).

## 10. Known approximations and weaknesses

### 10.1 Stated in FAR's own comments

- Sub-voxel fill is "always full in flight direction" (§1.10).
- Degenerate triangles are dropped silently.
- There is a TODO on off-axis sweep-plane limits.
- Collider meshes "do not contain all the triangles".
- The voxel count is hard-coded ("TODO: have this grab from a config file").
- The section rotation velocity has "some transform issue here, needs investigation" (`AS:346`).
- Roll damping is "just an approximation for now" (`AS:438`).
- Hypersonic drag is "used as a proxy for effects due to flow separation" (`VA:1280`).
- The wing model is described as lifting line with "placeholder" transonic handling (`WAM:58-62`).
- The editor's `Cf = 0.005` is "roughly double the true value at sea level".
- `FARCenterQuery`'s mean point "doesn't mean much" unless the forces are parallel.
- `fractionTransonicDrag` in the difficulty presets is "not used anywhere in the code" (`FARDifficultyPresets.cfg:10`;
  confirmed by grep).

### 10.2 Found by reading: body model (this document)

1. The subsonic and transonic body skin friction is divided by the section count `N`, but the Mach-2 knot is not
   (§3.2) **(bug? high impact if real)**.
2. A postfix decrement makes the sonic linear-theory blend weight `−1/(1+FR/2)` instead of something that goes to 1 at
   high fineness. This contradicts its comment (§3.4) **(bug?)**.
3. The `|A''|` clamp in the sonic Cp is a no-op: it is passed an infinite limit (§3.4).
4. The Mach-2 knot slope differs from `d(1/β)/dM` while the Mach-5 and Mach-10 slopes match it (§3.1).
5. The sonic Cp's constant is about `√π/2` of Whitham's (our algebra, §3.4) **(unsure)**.
6. Supersonic pressure drag is computed once at Mach 1.2 and extrapolated by `1/β`, not recomputed per Mach.
7. Body pitch damping vanishes at α = 0 and lacks the `1/V` of a rate derivative. Roll damping is quadratic in rate
   (§4.2).
8. The rotation velocity term has a doubtful sign and is taken about the part origin (§4.1) **(unsure)**.
9. The section merge test looks inverted (§2.3).
10. Potential normal force on shrinking sections is zeroed (a deliberate separation model). Section area changes are
    clamped to 10 % of the neighbouring area and 1 % of the length (§4.1).
11. The flatness ratio and flat normal feed body lift directly, so the voxel-side bugs (§1.10 items 1–4) bias the
    lift of non-round and non-Y-axis bodies.
12. Wing parts are counted twice in a sense: their voxels contribute body pressure, wave drag, potential lift and
    friction, and the panel model adds lift and profile drag on top.

### 10.3 Found by reading: voxelisation

See §1.10.

### 10.4 Found by reading: wings and the stability analysis

See §5.L, from the wing notes. Highlights:
- the config's `massPerWingAreaSupported` and `massStressPower` never reach the code that uses them;
- products of inertia are 1000× too small;
- the units of the rate derivatives are unclear;
- the leading-edge sweep correction is twice the textbook value;
- the flap increment is multiplied by `|sin α|`;
- the stall angle of a rear panel is roughly doubled;
- `Cd_max` is discontinuous at Mach 1;
- a shock clamp is a no-op;
- results depend on the order in which panels are evaluated.

### 10.5 Advice for Nova, from what FAR does

- **Keep the overall structure.** Precompute a per-section table of Mach-dependent axial-force curves and per-section
  normal-force constants when the structure changes, then evaluate cheaply per frame. It fits Nova's server well:
  structure changes are events, and per-frame work is O(sections × parts).
- **Rewrite the parts we suspect, with clearly stated physics:**
  - skin friction as `Cf·FF·S_wet`;
  - wave drag from the von Kármán integral or the near-field Cp at the actual Mach;
  - rate damping as proper derivatives;
  - the flatness ratio from principal second moments without the 4th root.
- **Wing geometry.** Nova's hand-authored part definitions can state span, chord, taper, sweep and the body strip
  directly. Most of FAR's raycast and convex-hull geometry inference (§5.F) then becomes unnecessary.
