# KSP as a networked viewer: notes from the viewer spike

Date: 2026-12-17. Code: branch `viewer-spike` (not merged): crate
`server/viewer-spike` (with its `FINDINGS.md` and the full results table)
and `plugins/Nova.ViewerSpike`. A companion to the `rapier-spike` branch:
that one asks whether the server can simulate rockets, this one whether
KSP can draw a simulation that runs elsewhere, accurately and smoothly,
with the server on the same machine and over a real network.

These notes are about how to get it right and fast. They are written to
stand on their own if the branch is deleted.

## The answer

- **Local server: yes, at no visible cost.**
  - The drawn vessel matched the server to float rounding. Measured in
    KSP, after every other script had run in the frame, stock's own
    latitude, longitude and altitude agreed with the server's truth to
    0.3 mm vertically.
  - That held through 505 floating-origin shifts, the switch from
    rotating to inertial frame, and 4.5 km/s at 272 km.
  - The view is 11–13 ms behind the server. Input reaches the screen in
    16–25 ms, roughly what stock KSP takes (20–40 ms, an estimate).
- **Remote server: feasible**, with the network techniques below.
  - Without prediction the view is correct and smooth but late: RTT plus
    40–60 ms from input to screen.
  - With client-side prediction for the vessel the player flies, the input
    shows in the frame it is pressed. At 100–200 ms RTT, with loss and
    reordering, the prediction stayed within 0.001° and 13 mm of what the
    server computed later.
  - That exactness holds only while the client's model of the vessel
    matches the server's, as it did by construction in the spike.

## Setup that was measured

- **Server:** a toy rigid-body simulation, one body per vessel.
  - Body-centred inertial f64, +Z north: Nova's protocol frame.
  - A fixed 50 Hz tick with 4 integration substeps.
  - A point-mass planet that turns, thrust along body +Z, torque from stick
    input, and a launch clamp standing in for the ground.
- **Network:** UDP, with a proxy that adds one-way delay, half-normal
  jitter, loss and reordering. The profiles:
  - local;
  - LAN: 2 ms RTT;
  - good: 40 ms RTT, 3 ms jitter, 0.5 % loss;
  - typical: 100 ms RTT, 10 ms jitter, 1 % loss, reordering;
  - bad: 200 ms RTT, 30 ms jitter, 3 % loss, reordering.
- **The vessel's motion:** a hostile pilot. Full-scale stick steps every
  0.4 s on three axes, spinning the vessel up to several rad/s. That is
  harder on interpolation and prediction than any real pilot.
- **The viewer:** a C# core with no KSP references, run headless by a mono
  bench and inside KSP by a stock-only addon.
- **The analyzer:** scores every drawn frame against the server's truth
  log, on the shared CLOCK_MONOTONIC:
  - pose error at the UT drawn;
  - how far that UT is behind the server's live UT;
  - pacing of the playout clock;
  - frame-to-frame change of the error (a "pop");
  - the input path.

## Techniques, in order of what they bought

### 1. Interpolate in the server's frame, with derivatives

- Each snapshot carries, per vessel:
  - position as f64;
  - velocity, acceleration, attitude and spin as f32.
- f64 positions are required: an f32 at 600 km resolves only 6 cm.
- Draw between the two snapshots around the render time:
  - **Position:** cubic Hermite with the velocities at both ends.
  - **Attitude:** a cubic Hermite on the rotation vector relative to the
    first snapshot, with the inertial spins as end tangents. This is exact
    for constant spin.
- Linear plus slerp is measurably worse: 3–16 mm against under 0.1 mm,
  mostly from orbital curvature and thrust.
- Hermite is C1 at each snapshot. Moving to the next segment, or into
  extrapolation from the newest snapshot, has no seam.

### 2. A playout clock in server time, with an adaptive delay

The viewer draws at `render τ = wall + playOffset`. `τ` is server time,
tick × dt, which is not UT. UT is interpolated from the snapshots, so time
warp needs no special case.

- **Baseline:** the earliest arrival seen, a leaky maximum of `server time
  − arrival time`. It describes the least-delayed path. It is forgotten at
  1 ms/s, so it follows clock drift and route changes.
- **Delay target:** one snapshot interval, plus the 99th percentile over
  the last 3 s of how late each arrival was against the baseline, plus
  1 ms. Locally this is about 21 ms behind the earliest arrival, and 11 ms
  behind live on average.
- **Approach:** never jump to a new target. Run the clock up to 2 % fast or
  slow, at a gain of 2/s, and snap only when more than 250 ms off.
  - Pacing error stayed under 0.35 ms per frame.
  - At orbital ground speed that shows as up to 0.7 m per frame of smooth
    speed change, never a jitter.
  - 0.5 % would make even that invisible, at the cost of slower
    convergence after a change of network.
- **Extra delay.** One more interval of delay (+20 ms) took extrapolation
  to zero on every network profile. Attitude error at a keyboard step then
  stayed under 0.005°, against up to 0.07° without it. It is the cheapest
  knob between latency and accuracy.

### 3. Stamp arrivals on a receive thread

Stamped when the frame loop polls the socket instead, every packet looks up
to a frame late. The jitter estimate then grows by a frame, and so does the
delay. Locally, stamping on a blocking receive thread took the view from
25 ms to 11 ms behind live. A frame-polled game client should do this.

### 4. Extrapolate when late, and correct only what was drawn

- Past the newest snapshot, extrapolate with its acceleration and spin,
  capped at 0.5 s.
- When new data contradicts a pose that was *drawn*, carry the difference
  as an offset that decays with a 60 ms half-life, instead of popping.
- **Pitfall from the spike:** apply the correction only if the previous
  frame actually drew an extrapolated pose. A first version compared
  extrapolations that were never drawn with the interpolation that replaced
  them, and invented 9 cm errors.

### 5. Do not render "the newest" without prediction

- Delay 0 with extrapolation always on saves 30–95 ms. It costs 0.5–1.4°
  of attitude error and 0.15–0.24° pops whenever the stick moves.
- Prediction (below) gets the latency back without the error.

### 6. Client-side prediction for the vessel the player flies

Draw the vessel ahead of the newest arrival by the lead (RTT + jitter
percentile + one input interval). Integrate forward from the newest
snapshot, using the inputs the server has not applied yet and a model of
the vessel's response that the server sends.

Each refinement below removed a measured error. Attitude error at 100 ms
RTT under the key program:

| model | error |
|---|---|
| linear response (angular acceleration per unit stick) | 1.1° median |
| rigid-body rotation (Euler's equations, gyroscopic term included; server sends torque per unit stick and principal moments) | 0.07° median, 0.36° p99 |
| + tick-tagged inputs with a server input buffer | 0.001° except when an input packet was lost |
| + each input packet repeats the previous three | 0.001° max |

Why each step mattered:

- **Gyroscopic coupling.** Once the vessel spins at a few rad/s, `ω × Iω`
  outweighs the controls. A model without it was 15 times worse.
- **Agree when an input applies; never estimate it.**
  - The client names the server tick an input is for: `ceil((wall +
    baseline + lead) / dt) + 1`. The server holds the input in a buffer and
    applies it on that tick. This is Overwatch's input buffer.
  - Estimating the apply time from the RTT instead left about 0.4° of
    misprediction from tick quantisation alone (2.5 rad/s² × 20 ms over a
    0.15 s horizon).
- **Lost inputs.**
  - Repeat the last few inputs in every input packet; the server ignores
    sequence numbers it has applied or holds.
  - The lead needs one input interval of slack, so that the repeat arrives
    before its tick.
- **Inputs are state; events are counters.** The latest input wins. A
  press such as staging is a monotonic count, so loss and duplication
  change nothing.

Prediction corrects itself through the offset of §4. In Nova the client
cannot model everything the server does: SAS, the actuator allocation,
aerodynamics, contacts. Each mismatch shows as a correction decaying over
about 60 ms. That argues for a compact linear model of the controlled
vessel sent from the server: inertia, actuator authority, SAS mode and
gains. The server keeps the full allocation. Gravity should be computed
in the client too (it knows μ); holding it constant across the prediction
is where the remaining 4–13 mm came from.

### 7. Flag discontinuities

A vessel hitting the ground changes velocity in one step. Interpolating
across it showed 6.5 cm for one frame. The server should mark a vessel's
snapshot as a cut, a teleport bit, so the viewer does not interpolate
across it. The same applies to staging, docking and decoupling: anything
that changes the structure or the reference point.

### 8. Tick and snapshot rate

- Locally the latency is set by the tick, not the network: behind live is
  one snapshot interval plus about 1 ms.
- 100 Hz ticks and snapshots would halve it. 144 fps rendering took input
  to screen to 15 ms.
- 25 Hz snapshots added 20 ms of delay and up to 0.25° of extrapolation
  error.

## KSP side: making the active vessel a puppet

**Posture: packed (on rails) for good.** This took no Harmony patch, only
public settings, each frame:

- `OrbitPhysicsManager.HoldVesselUnpack(2)`, with `vessel.GoOnRails()` once;
- `vessel.precalc.updateOrbit = false`, so that `OrbitDriver` never moves it;
- `vessel.precalc.railsSetPosRot = false`, so that stock's landed pose is
  not restored.

The alternative, unpacked with kinematic rigidbodies, keeps more stock code
live, and each piece has to be fought:

- Krakensbane's frame velocity freezes at the orbital speed after unpack.
- `CollisionEnhancer` teleports parts out of terrain.
- `OrbitDriver.TrackRigidbody` flips a stale velocity every tick.

That is where Longeron spent its effort.

**Placement:**

- Do it in `Update`, early (`[DefaultExecutionOrder(-10000)]`):
  `vessel.SetRotation(rot, setPos: false)`, then
  `vessel.SetPosition(world, usePristineCoords: true)`. That places every
  part rigidly from its root-relative `orgPos` and `orgRot`.
- `FlightCamera` is parented to the vessel and follows in `LateUpdate` with
  no lag.
- Then write `orbit.UpdateFromStateVectors(rel.xzy, vel.xzy, body, UT)` and
  `orbitDriver.pos`/`vel`, so that map view and navball follow.

**The frame rule, which is what Longeron fought without:** never carry a
world position across frames. Each frame:

1. Interpolate or predict in the server's inertial frame at the viewer's
   render UT.
2. Turn the result to body-fixed coordinates at that UT.
3. Turn it back by the angle at which KSP draws the planet this frame. That
   angle is set by `Planetarium.GetUniversalTime()`, which steps only in
   `FixedUpdate`. In code: `Rz(meridian(UT_scene) − meridian(UT_render))`.
4. Convert with Nova's `Frames` mapping (`Planetarium.Zup`, the xzy swap)
   and add `body.position`, read fresh.

What this buys:

- Floating-origin and Krakensbane shifts cannot leave the vessel behind,
  since both move `body.position`.
- The vessel sits exactly on the ground as drawn, whatever KSP's clock says
  relative to the server's.
- Using the stale meridian instead would misplace it by up to 3.5 m at the
  equator in the rotating frame (below 100 km on Kerbin).
- Only the meridian difference enters, so the absolute convention cancels.

**Verification.** In `LateUpdate`, after every other script, read the
vessel back. Compare its pose relative to its body with what `Update` wrote,
and compare stock's own `GetLatitude`, `GetLongitude` and `GetAltitude`
with the server's truth at the drawn UT. In every run:

- nothing had moved the vessel;
- north and up errors were under 0.4 mm;
- east showed a constant 9–13 mm offset, a constant angle of about 1.6e-8
  rad, probably meridian rounding. It was not chased.

**What packing gives up:**

- `FlightInputHandler` skips a packed vessel, so there is no
  `OnFlyByWire` and no stock SAS. The raw `FlightInputHandler.state` is
  still read, which is all Nova sends. The runs used scripted input, so
  keyboard input reaching a packed vessel's `state` is unverified.
- No stock aero FX.
- The situation stays as it was. The server would set `Landed` and
  `Splashed`.
- `Vessel.CheckKill` can destroy a non-landed vessel below terrain. It never
  fired in the runs, but a puppet should be exempt.

**Rendering rate.** No stock code turns on rigidbody interpolation for
parts (prefabs not checked), so stock draws a vessel's pose as of the last
50 Hz physics step. A viewer that interpolates to the render time can be
smoother than stock at high refresh rates. The planet still steps at the
physics rate, which is invisible at the distances involved.

## Numbers worth remembering

| | local | 100 ms RTT | 200 ms RTT |
|---|---|---|---|
| behind live, interpolated | 11 ms | 89 ms | 188 ms |
| input to screen, interpolated | 16–25 ms | 157 ms | 316 ms |
| input to screen, predicted | about a frame | about a frame | about a frame |
| attitude error, interpolated, p99 | 0.001° | 0.035° (0.002° with +1 interval) | 0.007° |
| attitude error, predicted, max | 0.001° | 0.001° | 0.001° |
| position error, interpolated | < 1 mm | < 1 mm | < 1 mm |

**Bandwidth:**

- A snapshot is 42 bytes plus 80 per vessel, or 132 with the prediction
  fields. One vessel at 50 Hz with UDP/IP headers is about 10 KB/s.
- Quantising would bring a vessel to about 40 bytes: smallest-three
  attitude, f32 positions from a per-snapshot f64 anchor, 16-bit velocities.
- Input is about 150 bytes at 50 Hz up.
- Neither is a constraint for a remote server.

## Not covered by the spike

- More than one vessel; time warp in KSP (the protocol carries a rate);
  SOI changes.
- Structure changes while puppeted; landed situations; part animation from
  server state; IVA; EVA kerbals (physics-driven in stock).
- **Smoothness by eye.** The dev box renders KSP at about 0.5 fps on
  llvmpipe. The realistic test is the owner's Mac against a server on the
  dev box over Tailscale (about 70 ms RTT): a real GPU and a real remote
  network at once.
- None of this changes the settled decision that KSP owns rigid-body
  physics in the bubble. It and the Rapier spike are the evidence for
  revisiting it.
