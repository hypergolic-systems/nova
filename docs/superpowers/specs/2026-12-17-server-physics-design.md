# The server owns physics: design

Date: 2026-12-17. Worktree and branch: `server-physics`.

Prior work, to be read before building:
- `rapier-spike` branch: `server/rapier-spike/FINDINGS.md` and its code (the
  rigid vessel, joint loads, contact split, SAS, legs). Its `vendor/` holds
  the forked `parry3d-f64` and `rapier3d-f64`.
- `docs/research/2026-12-17-ksp-as-networked-viewer.md` (on `main`) and the
  `viewer-spike` branch (`server/viewer-spike`, `plugins/Nova.ViewerSpike`):
  KSP as a puppet viewer, interpolation, the playout clock, prediction.

## 1. Intent

nova-server simulates the rigid-body physics of every vessel in physics range,
on Rapier, and owns the game clock. KSP becomes a client that draws the
server's world, sends the player's input and the ground's shape near the
vessels, and simulates nothing.

Why (owner, in conversation):
- The feel wanted is KJR's: rigid LEGO-style rockets that hold together until
  a joint is overloaded, not stock's wobble (memory
  `physics-goal-enjoyable-not-stock`). The rapier spike showed a vessel as one
  rigid body with joint loads solved on the side gives that, stably, at about
  60 µs a step for 202 parts.
- Control loops (SAS, the actuator allocation) run in the same step as the
  physics they control, with no round trip to predict across.
- The split of work between KSP (integrating, contacts, joints) and the server
  (every force) is awkward and complex. Owning the whole step simplifies it,
  at the price of a more elaborate sync engine between server and viewer.
- Remote servers are planned for, from the start.

## 2. Goals, non-goals, anti-goals

Goals (this piece of work):
1. Physics in nova-server on Rapier (the fork): every materialised vessel a
   rigid body; every force the server computes today (thrust, gimbal, RCS,
   reaction wheels, gravity, aerodynamics, parachutes) applied in the server's
   own step; contact with the ground and between vessels.
2. The server is the master clock: it ticks, pauses and warps; KSP follows.
3. Joint loads every step and breakage from them; crash destruction on impact.
   Joint stress is visible to the player (the per-joint gauge, §5.6).
4. KSP as a client: every materialised vessel a packed puppet placed from the
   server's stream (viewer spike), with an adaptive playout clock and Hermite
   interpolation, and client-side prediction of the vessel the player flies.
5. A real-time channel over UDP for snapshots and input, beside the TCP
   control channel.
6. Terrain streamed from KSP to the server around each materialised vessel,
   and launch-site scenery, with a below-terrain backstop.
7. Specs updated to the new ownership, and GitHub issues filed for what is
   deferred, with the spikes' notes.

Non-goals (issues filed, §9):
- Landing legs, wheels, docking, EVA (crew events are unimplemented today).
- Planet generation on the server (later: the server will own terrain).
- Snapshot quantisation, interest management for large fleets.

Anti-goals (a failure even if it works):
- A mode or abstraction that lets KSP own physics again. The old path is
  deleted, not kept behind a switch (no migration code, no compatibility).
- Wobble: joints are never simulated as springs in the motion.
- Physics that depends on frame timing, thread count or network arrival: the
  core stays a deterministic function of its inputs.
- KSP's own physics, joints, colliders or `CheckKill` acting on a puppet.

## 3. Constraints

- `CLAUDE.md` working rules hold: the core (`core.rs`) is synchronous and
  deterministic, no IO, no wall clock; nothing a peer sends may make it panic;
  the result is the same bytes on any number of worker threads (D26).
- Native code is Rust. Rapier and parry are used from the vendored, forked
  copies (spike commits `6c2505e`/`2d597a3` parry: largest-quad support face;
  `6cdbdae`/`606aba9` rapier: one-sided motor bound). Pristine copy and each
  fix as separate commits, so they can be sent upstream.
- Rapier with `enhanced-determinism`, f64. Settings found necessary by the
  spike: `num_solver_iterations = 8`, `normalized_max_linear_velocity =
  f64::MAX`.
- KSP 1.12.5 / Unity 2019.4 / .NET 4.8 on the client; no new native plugin in
  KSP.
- No backwards compatibility for saves, crafts or protocol.

## 4. Approaches considered

**Who simulates.** Server physics (chosen, the owner's direction) against the
status quo (KSP integrates, the server computes forces). The status quo is
what the owner is leaving.

**Ground** (owner's choice: a):
- (a) KSP streams the ground's shape near each vessel. Correct anywhere from
  day one; the most new client work. Later the server generates planets
  itself and the stream goes away. **Chosen.**
- (b) A smooth sphere at a reported terrain height plus a pad box. Quick,
  wrong wherever there is relief, thrown away later.

**Client prediction** (owner's choice: A):
- A. A compact response model of the flown vessel, sent by the server each
  tick (mass, inertia, current force and torque, and their derivatives with
  each control and with the air); the client integrates rigid-body motion
  with its own gravity over the inputs the server has not applied yet.
  Exact while nothing new happens; the viewer spike measured 0.001° at
  100-200 ms RTT. **Chosen.**
- B. Run the server's physics in KSP as a native plugin with rollback. Exact
  everywhere; a native library per platform inside Unity and cross-machine
  determinism. Too fragile for now; A leaves it possible.
- C. A rigid body with constant forces. Visible corrections whenever the
  pilot acts.

**Transport** (owner's choice: B):
- A. Everything on the TCP control channel. One lost packet stalls every
  snapshot behind it by an RTT or more.
- B. UDP for the real-time stream (snapshots down, input up), TCP for
  everything that must arrive. **Chosen.**

**Physics frame** (my call). Body-centred, non-rotating (inertial) f64, one
Rapier world per body that has materialised vessels, +Z north: Nova's
protocol frame and the viewer spike's. Terrain and scenery are kinematic
bodies turned with the planet each tick. The alternative, the body-fixed
rotating frame, keeps terrain static but puts centrifugal and Coriolis forces
on everything, and an explicitly integrated Coriolis force drifts orbits
over the hours a player can spend in physics range. Risk: the spike validated
resting contact on fixed ground only; resting on a moving kinematic pad must
be tested first (§7, step 1). If it fails (my call on the exit): fix it in
the Rapier fork first; failing that, a body-fixed frame for landed and slow
vessels only, with the inertial frame everywhere else.

## 5. Design

### 5.1 Ownership after this change

Spec changes (`specs/architecture.md`, with `CLAUDE.md`'s summary):

| Was | Becomes |
|---|---|
| D3: KSP owns rigid-body physics in the bubble | The server owns it: every materialised vessel is a rigid body in the server's physics; KSP draws |
| D19: physics-decided structure changes are client events | Every structure change is the server's: staging, breakage, crash destruction; all reach the client as directives |
| D27: the server computes forces, KSP adds contacts and integrates | The server computes every force and the contacts, and integrates |
| D28: KSP evaluates the aero model | The server evaluates it in its step; the model is no longer sent to KSP for forces |
| §6: KSP is the time master | The server is: it ticks at a fixed step and sets pause and warp; KSP follows its clock |
| §8: a save asks KSP for kinematics | The server has them; saves need nothing from KSP |
| §3 table: position, velocity, attitude, joints, contacts, collisions, breakage are KSP's | All the server's; KSP owns rendering, input, the editor's assembly, the ground's shape (until the server generates planets) |

New decisions to record (numbering continues after D29): the server owns
physics and the clock; KSP is a viewer with prediction; real-time UDP
channel; terrain streamed from KSP; joint loads and breakage by the rigid
vessel model.

`CLAUDE.md`'s settled-decision bullets that say KSP owns physics are rewritten
in the same commit. Porting issues are filed or closed for every gap the spec
change opens or makes moot (CLAUDE.md's spec rule).

### 5.2 Server physics

A new crate `server/nova-physics` (pure, no IO, no protobuf), adapted into the
core by `server/nova-server/src/physics.rs`, as `nova-aero` is by `aero.rs`.
It carries what the spike proved:

- **One rigid body per vessel**, one collider per part on it (spike
  `rigid.rs`). Part colliders: convex hulls of the part's collider meshes,
  which the server already has from the `.mu` files and KSP's assembly report
  (`meshes.rs`, `meshes::choose`, collider set). Parts with no collider mesh
  are not collidable.
- **Mass properties** from each part's wet mass (the resource simulation's
  mass ramp, evaluated at the tick's UT) at its position, and each part's
  inertia from its hull at uniform density scaled to its mass. Recomputed when
  a mass changes (every tick during a burn; cheap).
- **Forces each tick**, applied at their points: engine thrust along the
  thrust transforms (`ReportPartGeometry`), gimbal deflection, RCS nozzles,
  wheel torque, gravity from the ephemeris (point mass per body, at the
  centre of mass), aerodynamics from `nova_aero::eval` per part at its state
  and the server's air, parachute canopies. SAS and the allocation run in the
  same tick with no answer delay (the prediction across delay in
  `attitude::sas::predict` is no longer needed for the server's own loop; it
  is reused for the client's response model, §5.4). SAS feeds on the
  vessel's rate from its angular momentum (spike finding: the root part's
  rate locks into flex modes; moot when rigid, but the law should take the
  vessel's rate).
- **Booking** is exact: what the server applied in a tick is what the
  resource simulation books (CTL-22 becomes trivial: no `applied` sequence).
- **Spawn**: gravity eased in over the first second of a new rigid body on
  the ground (spike), so a launch does not start with a contact transient.
- **Physics step**: dt 0.02 s, Rapier's 8 solver iterations. Physics warp up
  to 4x by stepping more ticks per real second (never a larger dt).

**Joint loads and breakage** (spike `rigid.rs` `loads`, `compliance.rs`,
`flight.rs`), every tick for every vessel:
- Inverse dynamics over the part tree: each joint's force and moment from the
  subtree's mass times acceleration minus the known forces on it, moments
  about the vessel's centre of mass.
- The contact total is the vessel's motion minus every known force, never the
  solver's impulses (spike finding: Rapier's contact impulses read 2.3x the
  weight on a trimesh). Its split among touching parts by minimum
  complementary energy (`compliance.rs`, the grouped assembly, ~0.85 ms worst
  case for 202 parts lying down).
- Strength: KJR's rule, `max(1500·area^1.5 or 6000·MOI^1.5, min stock
  breakingForce) × 50 × 1000` N, split into force (tension, shear) and torque
  (bending, torsion); compression excluded. Attach node sizes come from KSP's
  report. Each part's `breakingForce`, `breakingTorque` and `crashTolerance`
  are transcribed once from stock's `PART` configs into every Nova
  definition as designed data (owner's decision), the way dry masses were
  left as stock's; new strict keys in `defs.rs` (units in the names).
- Break when the load smoothed over 40 ms exceeds strength; the gauge shown is
  smoothed over 0.1 s. A broken joint splits the vessel (§5.5).
- Crash: a part whose first contact speed exceeds its `crashTolerance` is
  destroyed (§5.5).

**Contacts between vessels**: all vessels of a body share one Rapier world, so
they collide. Loads from another vessel are part of the contact total and are
split the same way.

**Leaving and entering physics.** A vessel is in the physics world while it is
materialised and warp is at most physical. Rails warp, or leaving range, puts
it on rails inside the server (the trajectory code that today answers
`OnRails`); returning creates its body from the trajectory's state. Landed
vessels on rails are held as today.

### 5.3 The clock

- The core ticks. A new core input `Input::Tick` (today the debug channel's
  clock) is fed by a pacer in the network layer at 50 Hz × the physics warp,
  from the wall clock. One tick advances physics one step of 0.02 s; above
  physics warp a tick moves UT by 0.02 s × rate with every vessel on rails.
  The core never reads the clock; a late pacer slows the game, it never
  skips steps.
- Each tick is numbered; tick number × 0.02 s is server time, which the
  real-time channel carries (UT is interpolated from snapshots: warp needs no
  special case in the viewer).
- Pause and warp are commands (`SetWarp`, `SetPaused`), like `ToggleSas`:
  stock's warp keys and UI are patched into them; `WarpLimit` and
  backpressure (§6 of the spec) act on the server's own rate.
- The server is the master clock in every scene (my call): outside flight
  there is no physics, a tick only moves UT and the trajectories, and the
  tracking station's and space centre's warp are the same commands. The
  clock runs while a control client is connected and unpaused (or the debug
  channel's `Run` with no KSP), and holds when the control client is gone, as
  the world does today.
- The resource groups advance with the clock as they do now (per tick for the
  bubble, background batching above 50x unchanged).

### 5.4 The real-time channel (UDP)

The control channel's `Welcome` gives the UDP port and a session key; the
client's first datagram names the key. Packets from anything else are
dropped. Messages are protobuf in `proto/nova_realtime.proto` (new, normative).

Server to client, every tick (`Snapshot`):
- tick, server time, UT, epoch, warp rate;
- per materialised vessel: id, the structure revision it describes, position
  f64 (body-centred inertial), velocity, acceleration, attitude, spin (f32),
  and a `cut` flag when the motion is discontinuous (a contact impulse above a
  threshold, a split, a new body): the viewer does not interpolate across it;
- for the vessel the player flies, the **response model**: mass, principal
  inertia and axes, centre of mass, the force and torque acting now with the
  controls as they are, the derivative of force and torque with each control
  axis and throttle (from the allocation the server just solved, so SAS and
  the gimbal/wheel/RCS split are in it), the aero force's derivatives with
  attitude and velocity, and a `contact` flag;
- the last input tick the server applied (for prediction's replay).

Client to server (`Input`), at the client's frame rate, at least 50 Hz:
- the control sample (pitch, yaw, roll, translation, throttle; the active
  vessel), tagged with the server tick it is for, `ceil((wall + baseline +
  lead) / dt) + 1` (viewer spike §6), repeating the previous three samples;
- the session key and epoch.

The server keeps an input buffer per tick and applies the sample for each
tick at that tick; a sample that arrives after its tick is dropped (the next
one carries on). The latest input wins; events are not on this channel:
staging and every other discrete act stays a TCP command.

Event-driven outputs that are not motion (mass ramps for display, engine
throttle and gimbal for effects, deploy and chute ramps, SAS/RCS lamps, joint
gauges) stay on the TCP control channel as `FrameOutput`-style deltas, keyed
by tick instead of by input sequence. `FrameInput`'s kinematics, poses,
`applied`, events and snapshots are removed.

### 5.5 Structure changes

Every change is the server's and reaches the client as a directive carrying
the result, as `Separate` does today:
- staging: unchanged on the server (`world::decoupler_cuts`), now also
  splitting the Rapier body;
- breakage: the same directive, with the reason, the joint, and the pieces;
- crash: a directive destroying parts (and the vessel when nothing is left);
  crew in destroyed parts die (existing rule).
The `VesselSplit`, `PartDestroyed`, `VesselDestroyed`, `OnRails`, `OffRails`
and `SituationChanged` client events are removed; the server derives
situation (landed, splashed, flying) from contacts and altitude.

Each new piece's body gets the parent's velocity at its own centre of mass
and its angular velocity; the snapshot after a split is marked `cut`.

### 5.6 Joint stress for the player

Each joint's gauge (force and torque, as a share of strength, 0.1 s
smoothing; `flight.rs` `gauge`) is served on a topic `VESSEL_STRESS`
(event-driven, at a capped rate while it changes, only joints above 10 %).
KSP draws it as stock's thermal-style bars on the part (Longeron's
mechanism), auto-hidden below 10 %, two bars (force, torque). This is the
owner's stated presentation; if drawing the bars in KSP proves large, it is
split into its own issue and the topic still ships.

### 5.7 KSP as a viewer

Builds on `plugins/Nova.ViewerSpike` (`Core/Viewer.cs`, `Clock.cs`,
`Math.cs`, `Addon/ViewerSpikeAddon.cs`), brought into `Nova.Client`:

- **Every materialised vessel is a packed puppet**: `HoldVesselUnpack`,
  `GoOnRails` once, `precalc.updateOrbit = false`, `railsSetPosRot = false`.
  Placed early in `Update` by the frame rule (viewer notes, "KSP side"):
  interpolate in the server frame at the render time, to body-fixed at that
  UT, back by KSP's drawn meridian, `Frames` mapping, plus `body.position`.
  `Vessel.CheckKill` and any other stock code that would move or destroy a
  puppet is kept off it (a patch if needed).
- **Playout**: Hermite position, Hermite rotation-vector attitude, adaptive
  delay (baseline leaky max, p99 jitter over 3 s, ±2 % rate, snap past
  250 ms), receive-thread timestamps, extrapolation capped at 0.5 s, decaying
  correction only of what was drawn (all viewer spike §1-4).
- **Prediction** of the flown vessel: from the newest snapshot, integrate
  Euler's equations (gyroscopic term included) and translation with the
  response model and the client's own gravity (it knows μ) over the inputs
  after the server's last applied tick, to now + lead. While the response
  model's `contact` flag is set the vessel is drawn from the playout instead.
  Corrections decay with a 60 ms half-life.
- **KSP's UT** is set to the render UT each frame, so the planets, map view
  and navball follow the server's clock; the orbit display is fed from the
  drawn state (viewer notes).
- **Removed from the client**: applying thrust, gimbal, RCS, wheel torque,
  mass and aerodynamic forces (`FrameExchange.cs` force paths, `Aero/
  AeroForces.cs`, `AeroEval.cs`, `Air.cs` for forces, `Models.cs`), stock
  drag/lift patches that only existed to keep stock's forces off a live
  vessel, the kinematics and pose reports, breakage and crash detection,
  the snapshot for saves. `Nova.AeroCases` and `just aero-cases` go with
  `AeroEval.cs`. What stays: part effects drawn from server state (engine
  plumes from throttle, deploy animations, chutes drawn), the editor, ghosts,
  the map view, input capture, the install and geometry reports.
- **Terrain streaming** (§5.8).

The scripted client (`tools/scripted-client`) loses its point-mass physics
(`physics.rs`) and becomes a viewer stand-in: it speaks the UDP channel
(snapshots, tick-tagged input) and the control channel, and can run the
prediction in Rust for tests.

### 5.8 Terrain and scenery from KSP

- **What the server needs**: the ground a vessel can touch before the next
  patch could arrive: its bounds swept along its velocity, widened by
  `a_max·T²/2`, over a horizon of the round trip plus a margin (owner, in
  conversation). In flight this is usually nothing.
- **Terrain** as KSP's own PQS quads (owner, 2026-12-18, replacing height
  samples): for the region the server asks for, the client sends the
  triangles stock draws and collides with at the body's finest subdivision
  level: each quad's vertices (body-fixed, f64) and its triangulation, as
  `PQ` builds them. The server's ground is then exactly the ground the player
  sees wherever stock has drawn its finest mesh; a smooth sampling of the
  height function differs from it by metres (up to ~5 m near KSC). Where
  stock has not built finest-level quads (far from the camera), the client
  builds the same quads by the same rule (the quad's place on the body's
  cube-sphere at that level, vertex heights from the PQS), so the answer does
  not depend on where the camera is. Where stock has built a finest-level
  quad, the client sends stock's own stored vertices, single precision about
  the quad (owner, 2026-12-18): the ground the server collides with is what
  is drawn there, at the price of depending on what the camera has built
  (stock's storage differs from the exact quad by 0.5 mm to 6.5 cm from
  build to build). The server keeps the first version of a quad it
  receives and does not ask again when stock rebuilds it. The server keeps
  quads as triangle-mesh colliders on the body's kinematic ground, keyed by
  quad.
- **Cached by vessel** (owner, 2026-12-18): the server keeps the quads near
  each of its vessels for as long as the vessel is near them, whatever the
  camera does, so a vessel far from the camera still collides with the
  finest-level ground. A quad is evicted only when no vessel's region needs
  it. Because quads are a fixed lattice, a quad once received is never asked
  for again while kept.
- **Saved** (owner, 2026-12-18): the quads kept for vessels on or near the
  ground go into the save with the world, and come back with it on a load,
  quickload or revert, so a landed vessel's ground is there the moment it is
  loaded and its physics starts settled, with no wait for KSP to send it.
- **Scenery**: launch sites' and KSC's static colliders (the pad, runway,
  buildings) as triangle meshes in body-fixed coordinates, sent once per site
  at install or on first approach, with the facilities' upgrade levels that
  distinguish its geometry.
- **Scenery cached** (owner, 2026-12-18): the server keeps each site's
  scenery in a cache in its data directory, written outside the core (the
  network layer) when KSP sends one that differs from what it has, and
  loaded when the server starts, so a landed vessel on a site's buildings
  is in the physics on them from the first tick with no round trip to KSP.
  The extraction is once, at runtime, over the protocol: never a build
  step, and nothing extracted from KSP's files is checked in or shipped. A
  Scenery from KSP that differs from the cache (a building upgraded,
  another install) replaces it. Should the cache be missing or stale, a
  vessel found inside scenery that arrives after it is lifted out by its
  penetration, and one resting on it is not moved.
- **Asking**: the server sends `TerrainWanted(body, region, spacing)`; the
  client answers when it can. Until a region has arrived the server holds a
  vessel that would reach it (or, in flight far above, simply has nothing to
  hit there). A launch waits for its pad's patch.
- **Backstop** (owner): the client reports a vessel it finds substantially
  below its own terrain as `BelowTerrain(vessel)`; the server destroys it as a
  high-speed penetration.

### 5.9 Saves, quickload, revert, scenes

The world holds every vessel's kinematic state, so a save is immediate.
Reconcile still builds and reuses part trees in KSP; a vessel's position now
comes from the stream from its first snapshot, never from KSP. Leaving the
flight scene and returning works as today; the clock goes on in every scene
(§5.3).

## 6. What is left to the builder

- How the response model's derivatives are taken from the allocation (finite
  differences over the LP or its active set) and how the aero derivatives are
  linearised, within §5.4's content.
- Thresholds: the `cut` impulse threshold, below-terrain distance, the patch
  size, eviction distance.
- Where in `Nova.Client` the viewer code lives and how it is split.
- Exact wire layout of `nova_realtime.proto`.
- Whether KSP's `FlightCamera`, map view and navball need more than the
  viewer spike's placement (it found they follow).

## 7. Order of work (for the plan)

The work lands as **one merge** (owner's decision): the `server-physics`
branch merges to `main` when the rewritten KSP harness suites (`harness-nova`,
`-fleet`, `-editor`, `-aero`, `-full`, `-failures`, `-attach`) and the Rust
tests pass. `main` and the laptop loop keep the current game until then.

1. Rapier and parry forks into the workspace (`server/vendor/` or similar,
   pristine then fixes). `nova-physics` crate with the rigid vessel, forces,
   joint loads, compliance split, breakage, crash; first test: a rocket at
   rest on a kinematic pad turning with Kerbin.
2. Spec rewrite (§5.1) and issues (§9), early, so the code follows the spec.
3. Core: the tick, the clock commands, vessels into and out of the physics
   world, forces from the existing models, booking, structure changes from
   breakage and crash. Tested through the protocol (core in-process).
4. `nova_realtime.proto`, the UDP channel in `net.rs`, the input buffer,
   snapshots, the response model.
5. Scripted client as a viewer stand-in; end-to-end flights (launch from a
   flat synthetic pad patch, ascent, staging, a break, a crash) in
   `tests/flight.rs`; prediction accuracy measured in Rust.
6. KSP client: puppets, playout, prediction, UT following, force code
   removed, terrain and scenery streaming, backstop, the stress bars.
7. Harness scenarios rewritten for the new model (launch from KSP's pad,
   attitude, aero, chutes, fleet, editor launches; a placement check reading
   stock's lat/lon/alt back as the viewer spike did).

## 8. Testing

Invariants, in the repo's style (`CLAUDE.md`, no change-detector tests):
- at rest on the pad: support equals weight, no drift (spike: |ω| ~1e-14);
- in orbit with no forces but gravity: energy and the orbit agree with the
  server's Kepler propagation over many orbits within a stated bound;
- determinism: the same inputs give the same bytes, on any worker count;
- joint loads: a stack in free fall carries no load; at rest the joint over
  each part carries the weight above it; the contact split matches the
  closed-form rigid beam on a Winkler foundation (spike's `winkler_check`);
- breakage: a topple or hard landing breaks the joint the spike's numbers say;
  a gravity turn with crosswind on the spike's big craft breaks nothing;
- prediction: drawn pose within a bound of the server's later truth under the
  viewer spike's key program at 100 and 200 ms RTT with loss;
- the client: placement read back in `LateUpdate` matches the server within a
  millimetre-scale bound (viewer spike's check), through floating-origin
  shifts.

## 9. Issues to file (with pointers)

- Landing legs: `SolverLegs` design from the rapier spike (joint to the
  ground re-anchored at the ray hit each step, push-only motor via the fork's
  `min_force`, stroke as a rigid limit, friction as capped velocity motors,
  no grazing cutoff; results and pitfalls in its FINDINGS "Landing legs").
- Wheels: the same constraint family (Jolt's VehicleConstraint), not built.
- Rapier fork: accumulate joint impulses over the step (last substep × n
  overstates spikes).
- Docking (merging two bodies; the `VesselsDocked` path).
- EVA kerbals as server bodies.
- Planet generation on the server (replaces terrain streaming).
- Buoyancy and splashdown.
- Snapshot quantisation and interest management (viewer notes, bandwidth).
- Terrain for vessels far from the camera if PQS sampling is coarse there.
- The response model near the ground (prediction is off in contact).
