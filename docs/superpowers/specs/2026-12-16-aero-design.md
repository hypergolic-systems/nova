# Aerodynamics: the server's model, KSP's forces

## Intent

Nova replaces stock's aerodynamics with a model of the depth of Ferram
Aerospace Research (FAR): drag from the whole vessel's shape with the
transonic drag rise and the area rule, body lift, wings with real planforms,
stall and interaction, control surfaces, flaps and spoilers, stability
analysis in the editor, and parts broken by aerodynamic load. The rules are
`specs/design/aero.md` (AERO-); the ownership is `specs/architecture.md` D27
and §5.8.

The payoff is the "deep engineering" play style of `specs/game-design.md`
§2: a craft's shape becomes something worth designing, and a capable
spaceplane something worth building.

## Decision

**The server analyses; KSP applies the forces.** This is the split FAR makes
inside itself (an expensive analysis when the shape changes, a cheap
evaluation each physics frame), drawn across Nova's process boundary:

```
 KSP (once per install)              nova-server (on every change of shape)          KSP (every physics frame)
 ─────────────────────               ─────────────────────────────────────          ─────────────────────────
 which meshes make each    ───────►  read those meshes from KSP's .mu files;
 part, and where, per                voxelise the vessel from its parts' meshes
 variant and state                   and poses; area distribution; shielding;
 (ReportPartGeometry)                wetted areas; wings from definitions
                                     ─► aerodynamic model: per part, coefficient  ──► evaluate in KSP's flow at
 Nova definitions ([wing],           tables against Mach, α, β (and Re), with        each part, with control
 [parachute], [aero])      ───────►  the point each acts at                         deflections; AddForce
                                     ─► editor analysis (AERO-19)                     ─► loads past strength break
                                                                                         the part (a break-up event)
```

- The server never steps aerodynamics per frame: it builds a model when the
  shape changes and sends it. KSP never works out aerodynamics: it evaluates
  what it was sent, in the server's air (each body's atmosphere is the
  server's, architecture D28), and applies it.
- The model is deterministic: the same parts, poses and definitions give the
  same model, on any number of worker threads.
- The same evaluator, in Rust, serves the editor's analysis and the scripted
  client, so flight-level tests have aerodynamics without KSP. The C#
  evaluator is a port of it, checked against shared cases.

### Alternatives rejected

**FAR itself, Harmony-patched to Nova's rules** (fed from Nova's TOML instead
of its ModuleManager patches, its persistent fields and part-menu controls
patched out, deflections from the server). It would give validated
aerodynamics soonest. Rejected because:

1. The server could not see it. The editor's analysis in Nova's UI, the
   scripted client and any later aerodynamics off rails would need a second
   model that disagrees with FAR, or KSP reporting FAR's results, which no
   vessel KSP has not loaded could have.
2. FAR is maintained and moves; KSP does not. Harmony patches against FAR's
   internals would follow its releases for good, as a hard dependency.
3. Its caches and threads would have to be shown to survive reconcile (part
   trees reused on quickload and revert) and to run under the headless
   harness's null graphics device.
4. GPLv3 against Nova's MIT licence: not a problem in practice, but friction.

**Aerodynamics on rails** (aerobraking and aerocapture under warp from the
same model) is not a requirement: with no physics, a craft that would tumble
or break up in the air would aerobrake whole on rails. AERO-5 leaves a vessel
on rails without drag; `architecture.md` §13 item 4 stays open.

## FAR as reference, not dependency

FAR's code is GPLv3 and is not copied; its mathematics is free, and it is
studied for what it computes and why: the study is
[`2026-12-16-aero-far-study.md`](2026-12-16-aero-far-study.md), our own
words and equations with `file:line` citations into FAR at commit
`79eb411b`, and no code. FAR is also the **oracle**: a harness install with
FAR and ModuleManager flies and analyses the same craft as Nova, and Nova's
coefficients are checked against FAR's (as `stock-census` checks Nova's
delta-v against stock's). FAR is also the **gameplay reference**: KSP's
parts are made to look good, not to satisfy the area rule, and craft are
built like LEGO, so the air treats a craft as if it were well faired
(AERO-1), and FAR's magnitudes are tuned for that. Where FAR's
arithmetic shapes what a player feels, Nova keeps it, even where a textbook
would differ; Nova departs from FAR only for clear bugs with no gameplay
purpose (a discontinuity, a jump, a NaN, a sign that makes physics push the
wrong way, a result that depends on evaluation order or on how the craft
lies in the voxel grid). Each departure is a design decision written down
(the implementation plan's audit), not a tolerance widened.

## FAR's algorithms

FAR runs two models side by side (study, "Overall architecture"):

- **Bodies, every part included.** The vessel is voxelised (a cell size
  from its bounding volume over a voxel budget: 250,000 for a controllable
  vessel, 20,000 for debris; partial fill per face), sliced along one main
  axis, and each slice's cross-sectional area is smoothed (Gaussian) and
  differentiated (a noise-robust filter) along the axis (study §1, §2). Per
  slice it builds, once per change of structure:
  - axial force curves in Mach (Hermite, knots at the critical Mach, 1, 2,
    5, 10, 35): skin friction (Reynolds on vessel length, laminar and
    turbulent laws, a DATCOM form factor), subsonic pressure and base drag,
    a near-field slender-body wave drag at Mach 1 (Whitham's F-function
    from the area's second derivative), falling as 1/β toward Newtonian
    drag (§3);
  - normal force by a slender-body term where the area grows into the flow
    (Jorgensen) and a viscous crossflow term (Allen–Perkins), scaled by the
    slice's flatness; moments by Newtonian coefficients and damping (§4).

  Each slice's force is shared among the parts with exposed faces in it and
  applied where the slice's centroid is preserved. Shielding is emergent: a
  part with no exposed voxel face makes no force (§1.4).
- **Wings, on top.** Each panel is a lifting surface from its config
  (`b_2`, `MAC`, taper, mid-chord sweep): DATCOM/Helmbold lift slope
  subsonic, shock-expansion supersonic with a blend from Mach 0.8 to 1.4,
  stall with hysteresis, Oswald induced drag, DATCOM wave drag, a moving
  aerodynamic centre; neighbours found by raycasts change each other's
  lift slope, stall, sweep and wave drag (§5).
- **The editor** trims by angle of attack, takes stability derivatives by
  one-sided finite differences of the static model, and integrates linear
  longitudinal and lateral models (§6).
- **Per frame**, per vessel, a handful of curve evaluations per slice and a
  few hundred flops per wing panel; everything else is rebuilt off the main
  thread at most once per 80 physics ticks (§8).
- **Heating**: none of its own; it hands areas to stock's thermal model
  (§7.4).
- **Failure**: a part's load (in effect q times its force coefficient)
  against a stress template per part type; a failed part is decoupled
  (§9).

The study also lists what reads as wrong in FAR (§10.2–§10.4), among them
subsonic body skin friction about N times too small (N the slice count), a
transonic blend whose weight has the wrong sign, a sign-reversed rotation
term, and doubled sweep corrections. Each is judged by what a player feels:
the small subsonic friction, the transonic blend and the doubled sweep
correction shape FAR's flight and are kept; the reversed rotation term,
which drives a rotation instead of damping it, is fixed. The plan's audit
gives the verdict on every one.

## The model

Nova keeps FAR's structure and FAR's tuning (above), writing its own code
from the study's statement of FAR's arithmetic:

- **Shape.** Voxelisation of the vessel from the parts' meshes (KSP's model
  files, assembled as KSP reports) and poses, on a budget of voxels per
  vessel (FAR's figures as the starting point): the triangles rasterised as a
  surface shell, the outside air flooded in from the edges, the rest solid,
  with partial fill at the surface and each part's exposed area measured on
  its triangles. Ownership of a voxel by part, so that each
  part's exposed area is known; a part with no exposed face is shielded
  (AERO-3). Opened cargo bays and shed fairings change the reported
  assembly of their parts (their states), not a rule.
- **Sections.** The main axis, slices, area, centroid and flatness per
  slice, smoothing and the second derivative of the area as in FAR. The
  smoothing (a Gaussian of 1.5 % of the length) is what makes joints and
  small steps cheap (AERO-1).
- **Drag.** Skin friction as FAR has it: its laminar and turbulent laws on
  a reference-temperature Reynolds number, the form factor, the wetted area,
  and its small share below Mach 1 (AERO-6); pressure and base drag with
  FAR's clamps on small area changes (AERO-7); the sonic drag from the
  near-field slender-body pressure at Mach 1.2 and its fall as 1/β toward
  Newtonian drag, as FAR computes them (AERO-8). The critical Mach number
  from fineness as FAR has it.
- **Body lift.** Slender-body normal force and viscous crossflow per slice,
  with flatness (AERO-9); moments and damping as FAR has them.
- **Wings.** From `[wing]` (span, root and tip chord, sweep, incidence;
  `part-data.md` §9.2), not guessed from the mesh: FAR's wing model, the
  DATCOM/Helmbold lift slope, the shock-expansion supersonic lift on FAR's
  4.8 % section, stall with hysteresis
  (AERO-11), induced drag with an Oswald factor (AERO-12). A wing is also
  a body: its voxels give its share of skin friction and volume wave drag,
  and its definition gives lift. A whole wing's aspect ratio is found from
  the panels' joints in the vessel's structure (the part tree, which the
  server has), not by raycasts.
- **Interaction.** Downwash and shielding between wings from their
  positions in the vessel's frame (AERO-12), worked out in the build.
- **Coefficients.** For each part, tables against Mach, α and β, with the
  Reynolds dependence of skin friction kept as a separate factor, and the
  point each force acts at; a model is a set of these and nothing else, so
  the evaluator is small (a table look-up and a sum).
- **Stability (AERO-14, AERO-19).** The static model evaluated by the
  server: trim, the centre of pressure, the static margin over the stages,
  derivatives by central differences, and the linear longitudinal and
  lateral modes from them.
- **Loads (AERO-17).** Each part's load against its strength (definition),
  evaluated with the forces; a part past it breaks off.

## Protocol

- **`InstallCheck`** names, for each simulated part, that its shape is
  wanted (with its variants and its shape-changing states: deploy
  animations at their ends, cargo bay doors, a fairing's panels).
- **`ReportPartGeometry`** gains `PartMeshes`: per variant and state, which
  meshes make the part and where each sits in it. A mesh is named by its
  model file (its GameData URL), the object inside that model and the
  component (a renderer, a skinned renderer, a mesh, box, sphere or capsule
  collider), with the map from the mesh's space to the part's axes, so
  `rescaleFactor`, `MODEL` nodes, ModuleManager's edits, variants and
  animation poses are as KSP loaded them. Every active mesh is reported,
  colliders and renderers alike; inactive objects (other variants) and
  jettisoned shrouds are left out. A mesh with no file (made at run time, or
  skinned and baked in the state's pose) is sent as triangles. Which
  meshes make the part and where is a fact KSP owns, like an attach node:
  the client reports, it does not decide.
- **The meshes are read by the server** from KSP's `.mu` files in GameData,
  whole (no simplification). It chooses colliders or renderers per part by
  FAR's rule (study §1.1.3). A file it cannot read it asks KSP for, and KSP
  sends that mesh's triangles. With no KSP the server assembles each part
  from its `PART` config (`MODEL` nodes, `rescaleFactor`, the base variant)
  and reads the same files.
- **The air is the server's** (owner, 2026-12-16; architecture D28).
  `BodyDef` carries no atmosphere: each body's (pressure and temperature
  against altitude as curve keys with tangents, its depth, the gas's molar
  mass and ratio of specific heats) is Nova's data, a file per body,
  stock's transcribed from the game. The server sends the tables to the
  client once, when it connects and when the body table changes
  (`SetAtmospheres`), and the client evaluates them at each part's altitude
  with the server's arithmetic, so a frame's forces need no answer from
  the server.
- **`AeroModel`**, per vessel: for each part, its coefficient tables, its
  reference point and area, its standalone coefficients (as if alone in the
  flow) and its strength; for each control surface, its deflection
  derivatives. Carried by `Reconcile` and `Separate` for the vessels they
  make, and by an `SetAeroModel` directive after any other change of shape.
  A part between two shapes (a ramp) interpolates between the models of its
  two ends.
- **`PartOutput`** gains control-surface deflection, flap position and
  spoiler state.
- **Events**: an aerodynamic break-up is a break-up (`PartDestroyed` or a
  split) as any other; nothing new.

## KSP's side

- Stock's drag and lift are off for simulated parts: `ModuleLiftingSurface`,
  `ModuleControlSurface` and `ModuleDragModifier` are stripped from their
  prefabs, and stock's drag (`FlightIntegrator.UpdateAerodynamics`, drag
  cubes) is not applied to them. Which patch does it is for the
  implementation plan (`PhysicsGlobals.ApplyDrag` is global and would also
  stop drag on parts Nova does not simulate).
- Stock's part-thermal model reads drag cube areas (`part.exposedArea`,
  `radiativeArea`, the convection area in `FlightIntegrator`). Until heating
  is decided (AERO-18), the client writes those areas from the server's
  model (each part's wetted and exposed area) so that stock's heating sees
  the same shape as Nova's drag. Stock's heating keeps reading KSP's own
  atmosphere (the same curves, with stock's day and latitude temperature
  offsets) until AERO-18 is decided.
- Each physics frame, for each simulated part: the velocity of the part
  relative to the air (KSP's surface velocity at the part), the density,
  speed of sound and viscosity of the air there (the server's atmosphere at
  the part's altitude, never KSP's), so Mach,
  Reynolds, α and β in the part's frame; evaluate its tables; apply the
  force at its point. The cost is a table look-up per part, as FAR's is.
- A control surface's transform is rotated to the deflection it is sent,
  for the picture only; its force is in its tables.

## The server's side

- A new module, `server/nova-server/src/aero/` (or a crate `nova-aero` if
  the evaluator is shared with the scripted client, which it is):
  voxelisation, the area distribution, drag, body lift, wings, the model and
  its evaluator, the stability analysis.
- Rebuilt when a vessel's shape changes (AERO-4); the build is a worker
  pool task, keyed by vessel like a resource group's advance, merged in id
  order.
- The editor's analysis (AERO-19) is a preview like delta-v: recomputed when
  the document's revision changes, served on `EDITOR_CRAFT` (or a topic of
  its own), never per frame. In flight, AERO-20's figures are computed by
  the server from the frame's kinematics and the model, on a vessel topic.
- Rebuilds are rate-limited as FAR's are (study §1.6): a shape change marks
  the vessel, and the build runs at most once per interval of simulated time.
- Candidate crates: `nalgebra` (already in the tree through `nova-sim`) for
  the geometry; `parry3d` for triangle and box queries if the voxeliser
  wants them; the voxeliser, the area distribution and the aerodynamics are
  Nova's own (no crate does them).

## Validation

- **Analytic shapes**, no FAR needed, where FAR's arithmetic is the
  textbook's: a flat plate's skin friction against FAR's laws; an unswept
  wing's lift slope against lifting-line theory; a cylinder's area
  distribution against πr². These are invariants as `solver-spec.md` §8
  asks: properties, not example outcomes.
- **Forgiveness** (AERO-1): a stack with a slightly narrower tank in
  it has nearly the drag of a smooth one; the same stack with a flat top
  instead of a nose cone has at least twice it.
- **Invariants of the model**: a craft symmetric about a plane makes no side
  force or rolling moment at zero sideslip; adding a part entirely inside a
  fairing changes nothing (AERO-3); three tanks stacked equal one long tank;
  coefficients are continuous across Mach 1 and across stall entry; the
  model is the same bytes on any number of workers.
- **Against FAR**, on a harness install with FAR: FAR is the magnitude
  reference on stock craft. Per craft (a rocket and a simple spaceplane),
  CdA against Mach, CLα, the centre of pressure and the static margin agree
  with FAR's within a gameplay tolerance (drag within a quarter, lift slope
  within a fifth, the centre of pressure within a twentieth of the length).
  A figure outside it is a bug in Nova or a departure the owner decides.
- **In flight**: a KSP-in-the-loop scenario flies a craft on Nova's model and
  checks its deceleration against the model evaluated by the server for the
  reported state; the scripted client flies the same craft through the
  same model.

## Phases

| Phase | Delivers | Flight changes |
|---|---|---|
| 1 | Part meshes: KSP's assembly reported, its `.mu` files read by the server; each body's atmosphere in Nova's data; vessel voxelisation and area distribution; drag and body lift; the editor's analysis (drag against Mach, area distribution, centre of pressure, static margin). Stock's aerodynamics still flies. | none |
| 2 | Wings from `[wing]` definitions (lift slope, stall, induced drag, interaction); the model sent to KSP and evaluated there, stock's drag and lift off; the scripted client on the same model; parachutes from `[parachute]`. | yes |
| 3 | Control surfaces through the server's attitude allocation; flaps and spoilers as server settings; aerodynamic loads breaking parts; AERO-20's flight figures. | yes |
| Later | Heating from the same flow (AERO-18), if decided. | |

Phase 1 is all Rust, testable with no KSP, and checked against FAR before
anything that flies depends on it.

## Open questions

1. Heating (AERO-18): the server's flow, or KSP's thermal model fed the
   server's areas?
2. Shape budget: how many triangles a part may have (meshes are read
   whole), and what voxel count per vessel (FAR's: 250,000 for a controllable vessel,
   study §1.2) keeps a rebuild of a thousand-part station under the time a
   staging event can wait?
3. Shapes for parts changing shape continuously (a robotic hinge):
   recomputing per change, or excluded.
4. Whether a part's aerodynamic strength is written into each unit when it
   is built (AERO-17, `game-design.md` §5.2).
5. Topics for AERO-19 and AERO-20 (`topic-protocol.md`), and their
   presentation (`ui-design.md`).
