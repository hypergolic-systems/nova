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

## The principle this establishes

**The server computes every force a part makes or feels; KSP adds the
contact forces and integrates.** Thrust, gimbal, RCS, wheel torque, and in
time gravity, drag, lift and heating are the server's, from its models.
Collisions, the ground and the joints between parts are KSP's, and KSP's
rigid-body physics integrates the sum. This work builds the actuator side
of the principle; gravity and aerodynamics are separate work, filed as
issues and recorded as a decision in `specs/architecture.md` (D27, below).

A force that changes sharply with the state (aerodynamic forces at speed,
gravity with position) may be sent as a value and its rate of change with
attitude or velocity, evaluated by KSP at the state it actually has, the
way KSP already evaluates the server's mass ramps at its own UT. Actuator
forces in this work are plain values, computed for the predicted state
(below).

## Goals

- RCS thrusters fire and burn propellant (ENG-19), reaction wheels give
  torque and draw power from their stores (POW-22), gimbals swivel engines'
  thrust (ENG-17): all three through one allocator on the server.
- SAS is the server's: its on/off state, its mode and the loop that closes
  it. The server runs it from the kinematics KSP reports, predicted forward
  to the frame its answer will be applied in.
- The vessel's attitude authority (the most torque it can give on each axis,
  each way, now) is the server's and is served to the UI.
- RCS on/off and the vessel's control point are the server's. Stock's T and
  R keys and the UI's SAS and RCS lamps become commands to the server
  (issue #127).
- The player's input spends stored commands; SAS spends none (CMD-4). With
  no authority the player's input is dropped and SAS still holds (CMD-5).
- Propellant and power accounting agree with what was applied: the impulse
  KSP applies is the impulse the server burned propellant for.

## Non-goals (now; designed for, left to do)

- **Engine roles and throttle trim.** TCA's per-engine roles (main,
  balanced, maneuver, manual) and the differential throttle they drive.
  The allocator's problem is built so that an engine's throttle can become
  one more variable with its own bounds and cost; nothing in this work
  sets it. Roles would be configuration in the craft document, keyed by
  part id, like a tank loadout. Filed as an issue.
- **SAS modes beyond hold**: prograde, retrograde, normal, radial, target,
  manoeuvre. The mode is a field from the start, with one value; the
  others need only a target direction from the server's own trajectory and
  targets. Filed as an issue.
- **Choosing the control point** ("control from here"): the server holds
  it and defaults it; a command to change it is an issue.
- Attitude held on rails. The server can do it later with nothing in KSP
  changing.
- Autopilot mods (kOS, MechJeb) flying a Nova vessel: they write stock's
  control state after fly-by-wire, which Nova does not read.
- Trim: left out of the input until Nova designs it.
- Gravity, drag, lift and heating as server forces (D27's other half).
- Aerodynamic control surfaces.
- Joint stiffening (a KJR-like approach): independent work.

## Anti-goals

- Any actuator responding to input outside the allocator.
- Bridging stock's SAS or stock's `ITorqueProvider` into Nova's design.
- KSP deciding anything: it reports input and kinematics, applies what it
  is sent, and integrates.
- A second rule for which tank a thruster draws from: RCS reaches tanks by
  the engines' rule (`world::tank_feeds_stage`).

## Constraints

- The server core is synchronous and deterministic; SAS and the allocator
  are pure functions of the vessel, its reported kinematics and the input.
  Same bytes on any number of workers.
- A local server answers within a frame, and that is how the game is
  played: design and tune for it. The dev laptop's server answers 3 to 4
  frames late; attitude there may be softer but must stay stable.
- Part modules render from current server state and hold no gameplay state.
- Transform facts come from KSP (`ReportPartGeometry`); Nova's numbers come
  from Nova's definition files.

## Approaches

Where the allocator runs:

**A. The server's (chosen).** KSP sends input and kinematics each frame;
the server allocates and answers in the same `FrameOutput` with every
actuator's setting. Every actuator waits the same one frame. The server
knows what is available (starved engine, empty wheel store, empty hydrazine
tank, no command authority) when it allocates, accounts exactly for what
it sends, and the whole thing is testable without KSP.

**B. KSP's (a port of the old C# solver).** RCS, wheels and gimbals answer
in the same frame, but engine throttles would still go to the server and
thrust would follow a frame later. KSP would decide how fuel is spent and
report it after the fact. Rejected.

**C. A Rust allocator shared with KSP as a native library.** Same decisions
as A at B's latency, at the price of native code in the KSP mod (issue
#26) and two copies of the vessel's state. Rejected.

Where SAS runs, once A is chosen:

**In KSP (first proposed).** KSP's reading of the attitude is fresher, but
nothing moves until the server answers, so the loop has the same round trip
either way. KSP would work from a copy of the authority it was last sent,
need the orbit and targets sent back for every mode but hold, and send the
SAS share separately for CMD-4. Rejected.

**On the server (chosen, the owner's proposal).** The same latency, with
the authority and inertia current, modes from the server's own trajectory,
CMD-4 internal, prediction over the frames in flight, SAS possible on any
vessel, and the whole loop testable with the scripted client. D23 is
revised.

## Design

### Which vessels are controlled (owner's decision)

Attitude control needs the vessel to be in control in POW-20's sense: some
pod, cockpit or probe core has its avionics fully powered. This settles the
attitude part of POW-20's open question (what being out of control takes
away), for every vessel, the active one included.

- The active vessel, in control, takes the player's input and runs SAS if
  it is on.
- Any other vessel in the physics bubble, in control and with SAS on, runs
  SAS hold, the cancelling of its engines' own torque, and the allocator,
  exactly as the active vessel does.
- A vessel that is out of control, or not active with SAS off, has its
  gimbals centred, its wheels idle and its RCS silent: a dropped solid
  booster tumbles, and debris does nothing.
- The command store is separate (CMD-5): an empty store drops the player's
  input and nothing else; SAS still holds.

SAS state is saved per vessel, so a vessel left holding attitude keeps
holding when the player switches away, for as long as it stays powered.

### What KSP sends (every frame, `FrameInput`)

- **The player's input** for the active vessel (`Controls`, as now): pitch,
  yaw, roll and translation, each -1..1, in the control point's axes. It
  is read from stock's raw input state (`FlightInputHandler.state`, before
  fly-by-wire), without trim. Stock's SAS (`VesselAutopilot`) is patched
  off.
- **Kinematics** for each vessel in the bubble (as now): the root part's
  attitude and angular velocity, the velocity of the centre of mass.
- **Actuator poses**: for each vessel, the pose of every part that carries
  an actuator (engine, RCS, wheel) and of the control point, as position
  and rotation in the root part's axes, as flexed now. The server uses
  these for lever arms and thrust lines, so a long stack's bent engine
  steers by where its nozzle actually points. Only those parts, to keep
  the frame small.
- **`applied`**: the sequence number of the `FrameOutput` whose settings
  KSP applied during the physics step this frame ends. With it the server
  knows which of its answers are still in flight, and what was actually
  applied.

### When an answer takes effect, and how it is booked (my call)

The exchange stays non-blocking: KSP applies an answer in the first
physics step after it arrives. When Unity runs several steps back to back
(on load, in physics warp, under the harness's time scale) even a local
answer lands one to three steps late, and the delay varies. Accounting
does not depend on it: before advancing the world to a frame's UT, the
server sets each RCS part's and wheel's demand for the step just ended
from the answer KSP says it applied (`applied`), booked from the previous
frame's UT. Propellant and charge are drawn for what was applied, over the
step it was applied in, whatever the delay. If a tank runs dry within a
step the solver gives what it has, as for engines today, and the next
answer cuts the nozzles.

### Prediction

KSP applies an answer when it arrives; the server computes it for the step
it expects that to be. From the frame's kinematics (UT N), the answers in flight
(`applied` up to the newest sent) and the vessel's mass properties, it
steps the vessel's rotation forward to the UT the new answer will be
applied at: one frame on a local server, the measured number of frames
otherwise (the server learns it from `applied`). The flex shape is held as
last reported. Mass properties are the server's: masses from the
simulation, inertia from the actuator poses and the rest poses of the
other parts. Torques the server does not model (aerodynamics, contact) are
not predicted; SAS's integral action takes them out.

### SAS (server)

Vessel state, saved: `sas` (on/off), `sas_mode` (`hold`), `rcs` (on/off),
`control_point` (a part id; by default the vessel's first command part in
part order, my call). The control point's axes are the part's reference
transform as stock defines it (`controlTransformName` where the part has
one: cockpits, radial probe cores, docking ports), reported by KSP in the
part's geometry; the server tells KSP which part to control from (a
directive), so stock's navball and input axes agree with the server's. Changed by topic operations (the UI's lamps) and by
control-channel commands (stock's T and R keys, patched as the editor's
undo keys are). Served on a vessel topic with the authority.

Hold: the attitude when SAS is switched on, or when the player last let go
of the stick. While the player gives input on an axis SAS lets that axis go
and recaptures it on release, as stock's does (my call). Its output is a
torque demand added to the player's; the gains come from the vessel's
inertia and its authority now, so the same loop suits a probe and a
lander. The controller's form (PID or a time-to-stop law) is the
builder's, held to the invariants below.

### The allocator (server)

Inputs: the vessel's parts at their reported poses, the centre of mass
from those poses and the server's masses, each actuator's state now, and
the demand (the player's input plus SAS's output). Output: a setting per
actuator.

| Actuator | Variables | Bounds now | Cost |
|---|---|---|---|
| Gimbal | deflection on its two axes | its full range; its torque is its engine's thrust now times the lever, so none when the engine is off or starved (ENG-17) | none |
| Reaction wheel | torque on each vessel axis | its rated torque per axis; scaled down when its store is empty and the bus cannot keep up (POW-22) | power |
| RCS nozzle | throttle 0..1 | zero if RCS is off or the part is starved | propellant |
| Engine throttle (later) | throttle | from its role | from its role |

**The target is the vessel's whole torque** (owner's decision). The main
engines' own thrust, where its line misses the centre of mass (a lopsided
stage, a centre of mass drifting as tanks drain, a flexed stack), makes a
torque nobody asked for. Before the demand, the allocator cancels it with
gimbals and then wheels only, never RCS: with the stick centred a
gimballed engine stands off centre to cancel its own lean, and the craft
burns straight without SAS. What they cannot cancel is left; SAS, if on,
fights it like any other disturbance, with RCS if it must.

Then the demand: deliver the demanded torque and force as closely as the
bounds allow, with no stray torque or force, and among the ways that do,
the one of least cost, in strict order gimbal, wheel, RCS. When the demand
cannot be met it is scaled down along its own direction, so a saturated
turn does not swing the craft off the axis asked for. Rotation and
translation are scaled separately, rotation first: the largest scale of
the torque demand, then with that fixed the largest scale of the force
demand, then least cost.

Further rules (my calls, from the builder check):

- **Gimbals are torque only.** The sideways push of a swivelled nozzle is
  not counted as stray force; only RCS translates.
- **Input is a fraction of authority now**: each axis of the player's input
  is a fraction of that axis's authority in that direction at the
  predicted UT. Full translation is the most force the vessel can give in
  that direction.
- **Authority includes RCS while RCS is on**, as stock's does.
- **A gimbal's angle range is never scaled**; its torque grows with its
  engine's thrust (ENG-17).
- **A wheel's pitch, yaw and roll torques are about the vessel's axes** as
  stock applies them, however the part is mounted.

Solver, my call: a small linear program on the existing HiGHS wrapper,
solved lexicographically (cancel, then torque scale, then force scale,
then cost), with gimbal deflection linearised about the thrust axis. An LP
gives sparse solutions (the fewest nozzles firing) and exact priorities.
The builder may replace it with a hand-written solver if a benchmark shows
HiGHS too slow per frame; the invariants are the contract either way.

### What the server sends (`FrameOutput`, when a setting changes)

`PartOutput` already has `gimbal`, `rcs_throttles` and `wheel_torque`
(today always zero); they are filled in. `rcs_throttles` is one entry per
nozzle, in the order `ReportPartGeometry` reported them. Gimbal is the
deflection in the gimbal transform's axes; KSP poses the transform and
applies thrust along the deflected axis. Wheel torque is about the
vessel's axes; KSP applies it to the part's rigid body. KSP applies these
as they are; it computes nothing.

### Geometry (KSP → server, at install)

`PartGeometry` gains, per part, in the part's own axes: each active RCS
thruster transform named by the definition's `thruster_transform`
(position, thrust direction; KSP's `FindModelTransforms` order), the
engine's thrust transforms and its gimbal transform's pivot, and a command
part's control reference transform. Per variant
where a variant moves them, as for bounding boxes.

### Accounting

- **RCS** parts are solver consumers, reaching tanks by the engines' rule
  (ENG-19). The nozzles' throttles set the part's demand.
- **Wheels** draw from their stores and recharge as POW-22 says.
- **Commands**: the player's input costs the probe's input cost times its
  magnitude for as long as it is held (CMD-4): the largest axis of the
  input, rotation and translation together (my call). SAS costs nothing.
  Input dropped for lack of authority (CMD-5) costs nothing.
- **Exactness**: what is booked is what KSP applied, over the step it
  applied it in (above). RCS and wheel demand change frame to frame, unlike
  throttle, so the vessel's group re-solves whenever they change; benchmark
  it (`benches/`). If that is too slow, the server holds each allocation
  for a fixed short window, at the cost of control resolution. Never a
  debit outside the solver (it would be a second drain rule).

### Specs and protocol this changes

- New `specs/design/control.md` (prefix `CTL-`): input, SAS and its modes,
  the control point, the allocator's rules and priorities, cancelling the
  engines' own torque, authority, engine roles as intent. `README.md`
  lists it.
- `engines.md` ENG-17 and ENG-19 point at it; `command.md` CMD-4 and CMD-5
  name SAS; `power.md` POW-20's open question loses its attitude part
  (throttle and staging, and crewed pods, stay open).
- `architecture.md`: D23 revised (SAS and allocation are the server's; KSP
  reports and integrates); new D27 (the principle above); §3 ownership
  (attitude control, actuator forces), §5.1 per-frame exchange (actuator
  poses, `applied`, prediction). `roadmap.md`'s command-and-control entry
  settled.
- `nova_control.proto` (version bump): `FrameInput.applied`; actuator poses
  per vessel; `PartGeometry` nozzles, thrust/gimbal transforms and control
  reference transforms; a directive naming the control point; commands for
  the SAS and RCS switches. `nova_topics.proto`: switches, mode,
  control point and authority on a vessel topic, the switch operations.
- `defs.rs`: `rcs` and `reaction_wheel` leave `INERT_COMPONENTS`,
  `engine.gimbal` leaves `UNUSED_ATTRIBUTES`.
- Issues: #47 (ENG-19), #45 (ENG-17), #127, #159 closed by the work; new
  ones for engine roles and throttle trim, SAS modes beyond hold, choosing
  the control point, gravity as a server force, aerodynamics as server
  forces.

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
- SAS hold, from a disturbance within authority, settles without sustained
  oscillation at one frame of latency, and stays stable at four.
- Propellant burned by RCS equals the impulse applied over specific impulse
  times g0; wheel energy drawn equals torque-time at the rated power.
- SAS spends no commands; the player's input does; with no authority the
  input is dropped and SAS holds.
- A vessel out of control (POW-20) does nothing: gimbals centred, nothing
  fires, the player's input ignored. A vessel other than the active one
  acts only while in control and with SAS on.
- Accounting is exact under any answer delay: the propellant and charge
  drawn over a step are those of the settings KSP reports it applied.
- The same frames give the same bytes on any number of workers.

Server tests drive the core in-process and through the scripted client,
which gains a rigid-body rotation (inertia from rest poses, the server's
torques integrated, a configurable answer delay of one to four frames). A
KSP scenario (`nova-attitude`) flies a new fixture craft with an RCS block
and a hydrazine tank (my call: the slice stays as it is, so the many
figures tests take from it do not move): SAS hold with wheels, a turn with
RCS, a translation without turning, a gimbal steering under thrust.

## Left to the builder

- SAS's control law and gains, within the invariants.
- The scripted client's rotation model.
- How the LP is posed in detail (variables per gimbal axis, slack
  formulation), within the invariants.
- Which vessel topic carries the switches and authority.
- The exact window length if the held-allocation fallback is needed.
