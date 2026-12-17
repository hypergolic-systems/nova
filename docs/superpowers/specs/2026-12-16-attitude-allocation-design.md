# Attitude control and actuator allocation

Date: 2026-12-16. Branch: `attitude` (`.worktrees/attitude`).

## Intent

A Nova vessel flies as one machine. Whatever asks for a turn or a
translation (the player's stick and translation keys, or SAS holding an
attitude) asks the vessel as a whole, and one allocator decides how hard
each actuator works to deliver it: every RCS nozzle, every reaction wheel,
every engine's gimbal, and later the engines' own throttles (in the manner
of Throttle Controlled Avionics). No actuator answers the stick on its own.
Cheap actuators are used first; RCS propellant is spent only for what they
cannot give.

Today nothing in the new design turns a vessel: RCS and reaction wheels are
inert components, gimbal is an unused attribute, and the server ignores the
attitude and translation input KSP already sends. Stock's modules are
stripped from every defined part, so stock does not turn it either.

## Goals

- RCS thrusters fire and burn propellant (ENG-19), reaction wheels give
  torque and draw power from their stores (POW-22), gimbals swivel engines'
  thrust (ENG-17): all three through one allocator on the server.
- The vessel's attitude authority (the most torque it can give on each axis,
  each way, now) is the server's and is published: to KSP for SAS, to the UI.
- SAS holds attitude. Its on/off state and mode are the server's; the loop
  that closes it runs in KSP.
- RCS on/off is the server's. Stock's T and R keys and the UI's SAS and RCS
  lamps become commands to the server (issue #127).
- The player's share of the demand spends stored commands; SAS's does not
  (CMD-4). With no authority the player's share is dropped and SAS's is
  still served (CMD-5).
- Propellant and power accounting agree with what was applied: the impulse
  KSP applies is the impulse the server burned propellant for.

## Non-goals (now; designed for, left to do)

- **Engine roles and throttle trim.** TCA's per-engine roles (main,
  balanced, maneuver, manual) and the differential throttle they drive.
  The allocator's problem is built so that an engine's throttle can become
  one more variable with its own bounds and cost; nothing in this work
  sets it. Roles would be configuration in the craft document, keyed by
  part id, like a tank loadout.
- **SAS modes beyond hold**: prograde, retrograde, normal, radial, target,
  manoeuvre. The mode is a field from the start, with one value.
- Attitude for vessels other than the active one, and for vessels on rails.
- Aerodynamic control surfaces.

## Anti-goals

- Any actuator responding to input outside the allocator.
- Bridging stock's SAS or stock's `ITorqueProvider` into Nova's design.
- KSP deciding what is spent: the client applies what it is sent and
  reports kinematics, nothing more.
- A second rule for which tank a thruster draws from: RCS reaches tanks by
  the engines' rule (`world::tank_feeds_stage`).

## Constraints

- The server core is synchronous and deterministic; the allocator is a
  pure function of the vessel and the demand. Same bytes on any number of
  workers.
- A local server answers within a frame. The laptop answers 3 to 4 frames
  late; attitude there will be worse, and that is accepted.
- Part modules render from current server state and hold no gameplay state.
- Attach-node and transform facts come from KSP (`ReportPartGeometry`);
  Nova's numbers come from Nova's definition files.

## Approaches

**A. The allocator is the server's (chosen).** KSP sends a demand each
frame; the server allocates and answers in the same `FrameOutput` with
every actuator's setting. Every actuator waits the same one frame. The
server knows what is available (starved engine, empty wheel store, empty
hydrazine tank, no command authority) when it allocates, accounts exactly
for what it sends, and the whole thing is testable without KSP.

**B. The allocator is KSP's (a port of the old C# solver).** RCS, wheels
and gimbals answer in the same frame, but engine throttles would still go
to the server and thrust would follow a frame later: a mix of fast and
slow actuators. KSP would decide how fuel is spent and report it after the
fact, against the architecture's rule that the client decides nothing that
is spent. Rejected.

**C. A Rust allocator shared with KSP as a native library.** Same decisions
as A at B's latency, but it puts native code into the KSP mod (issue #26)
and two copies of the vessel's state in play. Rejected.

The owner's reasoning for A: a local server's one-frame latency is not
likely to cause oscillation, and the loop can be tuned for it.

## Design

### The demand (KSP → server, every frame)

`Controls` for the active vessel carries two demands, kept apart:

- the player's: pitch, yaw, roll and translation, each -1..1 (what it
  carries today);
- SAS's: pitch, yaw, roll, each -1..1, from Nova's SAS loop.

Each axis value is a fraction of the vessel's published authority on that
axis in that direction. All vectors are in the root part's axes (the frame
`Kinematics.rotation` describes); KSP converts from its control point.

### The allocator (server)

Inputs: the vessel's parts at their rest poses, the centre of mass from
rest poses and the server's masses, and each actuator's state now. Output:
a setting per actuator.

Actuators (one variable each, or several):

| Actuator | Variables | Bounds now | Cost |
|---|---|---|---|
| Gimbal | deflection on its two axes | its full range; its torque is its engine's thrust now times the lever, so none when the engine is off or starved (ENG-17) | none |
| Reaction wheel | torque on each vessel axis | its rated torque per axis; scaled down when its store is empty and the bus cannot keep up (POW-22) | power |
| RCS nozzle | throttle 0..1 | zero if RCS is off, the part is starved, or the vessel's RCS is unreachable | propellant |
| Engine throttle (later) | throttle | from its role | from its role |

The problem: deliver the demanded torque and force as closely as the bounds
allow, with no stray torque or force, and among the ways that do, the one
of least cost, in strict order gimbal, wheel, RCS. When the demand cannot
be met, the delivered torque keeps the demand's direction and is scaled
down (so a saturated turn does not swing the craft off the axis asked
for). The player's share and SAS's share are allocated as one demand; the
split only decides what is spent on commands.

**The target is the vessel's whole torque** (owner's decision). The main
engines' own thrust, where its line misses the centre of mass (a lopsided
stage, a centre of mass drifting as tanks drain), makes a torque nobody
asked for. Before the demand, the allocator cancels it with gimbals and
then wheels only, never RCS: with the stick centred a gimballed engine
stands off centre to cancel its own lean, and the craft burns straight
without SAS. What gimbals and wheels cannot cancel is left; SAS, if on,
fights it like any other disturbance, with RCS if it must. The demand is
served from what the cancelling leaves.

Settled with the builder check (my calls unless marked):

- **Gimbals are torque only.** The sideways push of a swivelled nozzle is
  not counted as stray force; only RCS translates. (The old allocator did
  the same.)
- **Fractions are read against the server's own authority now**, not
  against what KSP last heard: each axis value is a fraction of that
  axis's authority in that direction at the frame's UT. Full translation
  is the most force the vessel can give in that direction. KSP's copy of
  the authority only sets SAS's gains and feeds the UI, so it is sent when
  it changes by more than a few per cent, at a capped rate (gimbal
  authority follows throttle).
- **Authority includes RCS while RCS is on**, as stock does.
- **A gimbal's angle range is never scaled**; its torque grows with its
  engine's thrust (ENG-17: authority proportional to thrust).
- **Rotation and translation are scaled separately** when both cannot be
  met, rotation first: the largest scale of the torque demand, then, with
  that fixed, the largest scale of the force demand, then least cost.
- **A wheel's pitch, yaw and roll torques are about the vessel's axes**
  (the root part's), as stock applies them, however the part is mounted.
  The output's `wheel_torque` is in those axes.

Solver, my call: a small linear program on the existing HiGHS wrapper,
solved lexicographically (first the largest achievable scale of the
demand, then the least cost at that scale), linearising gimbal deflection
about the thrust axis. An LP gives sparse solutions (the fewest nozzles
firing) and exact priorities, which the old quadratic program only
approximated with weights. The builder may replace it with a hand-written
solver if a benchmark shows HiGHS is too slow per frame; the invariants
below are the contract either way.

### The output (server → KSP, every frame the setting changes)

`PartOutput` already has `gimbal`, `rcs_throttles` and `wheel_torque`
(today always zero); they are filled in. `rcs_throttles` is one entry per
nozzle, in the order of the nozzles `ReportPartGeometry` reported. Gimbal
is the deflection in the engine's gimbal transform's axes; KSP poses the
transform and applies thrust along the deflected axis. Wheel torque is
about the vessel's axes; KSP applies it to the part's rigid body.

`VesselOutput` gains the vessel's authority: torque on each axis, each way,
newton-metres. Sent when it changes (a stage, starvation, a wheel store
emptying, RCS switched), not every frame.

### Geometry (KSP → server, at install)

`PartGeometry` gains, per part, in the part's own axes:

- the RCS nozzles: position and thrust direction of each active thruster
  transform named by the definition's `thruster_transform` (order fixed:
  KSP's `FindModelTransforms` order);
- the engine's thrust transforms (position, direction) and the gimbal
  transform named by `[engine.gimbal] transform`, its pivot.

Per variant where a variant moves them, as for bounding boxes.

### SAS (KSP)

Nova's own loop in `Nova.Client`, in `FixedUpdate`, for the active vessel
when the server says SAS is on: hold the attitude it had when SAS was
switched on (or when the player last let go of the stick), from KSP's
attitude and angular velocity and the authority the server published.
Its output is the SAS share of `Controls`. Its gains are tuned for one
frame of latency. Mode `hold` only, for now.

### Switches (server)

Vessel state, saved: `sas` (on/off), `sas_mode` (`hold`), `rcs` (on/off).
Changed by a topic operation (the UI's lamps) and by a control-channel
command (stock's T and R keys, patched, as the editor's undo keys are).
Served on a vessel topic and sent to KSP with the authority.

### Accounting

- **RCS** parts are solver consumers, reaching tanks by the engines' rule
  (ENG-19). The nozzles' throttles set the part's demand.
- **Wheels** draw from their stores and recharge as POW-22 says.
- **Commands**: the player's share costs the probe's input cost times its
  magnitude for as long as it is held (CMD-4); SAS's costs nothing. The
  magnitude is the largest axis of the player's input, rotation and
  translation together (my call). A share dropped for lack of authority
  (CMD-5) costs nothing.
- **Exactness**: the server only sends settings it accounts for. RCS and
  wheel demand change frame to frame, unlike throttle. My call: set the
  solver process's demand whenever the allocation changes and re-solve the
  vessel's group; benchmark it (`benches/`). If that is too slow, the
  server holds each allocation for a fixed short window and sends the held
  settings, so accounting stays exact at the cost of control resolution.
  Never a debit outside the solver (it would be a second drain rule).

### Specs and protocol this changes

- New `specs/design/control.md` (prefix `CTL-`): the demand, the allocator's
  rules and priorities, authority, SAS and its switches, engine roles as
  intent. `README.md` lists it.
- `engines.md` ENG-17 and ENG-19 point at it; `command.md` CMD-4 and CMD-5
  name SAS's share.
- `architecture.md` §5.1 and D23: the server allocates; KSP closes the SAS
  loop on the server's authority. `roadmap.md`'s command-and-control entry
  is settled.
- `nova_control.proto` (version bump): `Controls` SAS share; `PartGeometry`
  nozzles and thrust/gimbal transforms; `VesselOutput` authority and
  switches; commands for SAS and RCS switches. `nova_topics.proto`: the
  switches and authority on a vessel topic, the switch operations.
- `defs.rs`: `rcs` and `reaction_wheel` leave `INERT_COMPONENTS`,
  `engine.gimbal` leaves `UNUSED_ATTRIBUTES`.
- Porting issues: #47 (ENG-19), #45 (ENG-17), #127, #159 closed by the
  work; a new issue for engine roles and throttle trim, and one for SAS
  modes beyond hold.

## Invariants (tests cite rule ids)

- Within authority, the vessel's whole torque (engines included) and the
  RCS force equal the demand.
- With no demand, the engines' own torque is cancelled by gimbals and
  wheels as far as they can, and RCS does not fire.
- Beyond authority, the delivered torque is parallel to the torque demand,
  and the delivered force parallel to the force demand.
- No setting outside its bounds; nothing from an actuator that is off,
  starved, switched off or out of power.
- RCS fires only for what gimbals and wheels cannot give; wheels only for
  what gimbals cannot give.
- A pure translation demand gives no torque, within the vessel's ability.
- Propellant burned by RCS equals the impulse applied over specific impulse
  times g0; wheel energy drawn equals torque-time at the rated power.
- SAS's share spends no commands; the player's does; with no authority the
  player's share is dropped and SAS's served.
- The same frames give the same bytes on any number of workers.

Server tests drive the core in-process and through the scripted client
(which gains a rigid-body attitude: inertia from rest poses, torque
integrated). A KSP scenario (`nova-attitude`) flies a new fixture craft
with an RCS block and a hydrazine tank (my call: the slice stays as it is,
so the many figures tests take from it do not move): hold with wheels, turn
with RCS, translate without turning, a gimbal steering under thrust.

## Left to the builder

- The scripted client's attitude model and the SAS loop's gains.
- How the LP is posed in detail (variables per gimbal axis, slack
  formulation), within the invariants.
- Which vessel topic carries the switches and authority.
- The exact window length if the held-allocation fallback is needed.
