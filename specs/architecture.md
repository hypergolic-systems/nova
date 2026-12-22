# Nova architecture: simulator server, KSP client

Status: **draft for review**. Decisions marked *Decided* were agreed in the architecture review; everything else is a proposal. Open questions are collected at the end.

The solver is specified separately in [`solver-spec.md`](solver-spec.md), and the UI's channel in [`topic-protocol.md`](topic-protocol.md).

## 1. Summary

Nova becomes two programs:

- **`nova-server`** — a standalone Rust process that owns the game world and its clock: every vessel, the rigid-body physics of the vessels in physics range, resources, component state, comms, science, crew, career state, trajectories of vessels on rails, and all saves and craft files.
- **The KSP mod** — a client and a viewer. It draws the server's world, predicting the vessel the player flies, captures player input, sends the shape of the ground near the server's vessels, and hosts the stock editor's assembly tools. It simulates nothing and holds no gameplay state.

The UI (Dragonglass + Svelte) talks to the server directly for telemetry and player operations.

```
                 topics + ops (WebSocket)
      UI  <------------------------------------+
   (CEF/Svelte)                                |
                                               v
   KSP mod  <----- control channel ------> nova-server
   (client)     (TCP, protobuf)            (Rust: world, clock, physics,
            <----- real-time channel ----->  solvers, comms, science, saves)
                (UDP, protobuf: snapshots
                 down, input up)
     |
     v
   Unity: rendering the server's vessels,
   prediction of the flown one, input,
   the ground's shape, editor assembly
```

## 2. Decisions

| # | Decision | Status |
|---|---|---|
| D1 | The simulator is a separate process; KSP is a client of it. | Decided |
| D2 | The simulator is written in Rust, building on `server/nova-sim` from the `rust-simulator` branch. | Decided |
| D3 | The server owns rigid-body physics: every materialised vessel is a rigid body in the server's physics (D30), and KSP draws it (D31). This is hardcoded; the protocol does not model physics authority, and nothing hands a vessel's physics to KSP. | Decided (revised 2026-12-17) |
| D4 | The server owns saving, loading, quickload, revert, and vessel construction from a definition. KSP's save functionality is a no-op. | Decided |
| D5 | The editor's craft is a server-side document. Part configuration lives only on the server; assembly stays in KSP's editor and is reported to the server. | Decided |
| D6 | Quickload and revert reconcile the live scene against the server's desired world. An existing part tree whose structure matches is reused, never rebuilt. | Decided |
| D7 | Nova replaces all stock behaviour modules, action groups and career state. | Decided |
| D8 | Classic fuel lines are out. A tank feeds the engines of its own stage and can be marked as feeding particular other stages; a tank that staging discards earlier drains first. Pipe rate limits are wanted if feasible. (`solver-spec.md` §3.5.) | Decided |
| D9 | Eclipses are resolved against the planetary system a vessel is in: the planet it orbits, or whose moon it orbits, and every moon of that planet. A vessel orbiting the Sun is never eclipsed (`design/power.md` POW-65). | Decided |
| D10 | Closed-loop life support with many resources is in scope; scale target is a station of about a thousand parts. | Decided |
| D11 | The server owns all orbital mechanics, including sphere-of-influence crossings. | Decided |
| D12 | Vessels that are not materialised appear in KSP as ghost vessels: stock `Vessel` objects that are never loaded, with no part objects (§7, "Ghost vessels"). Stock's own map view and tracking station show them; Nova does not replace either. | Decided |
| D13 | The server mints part ids, in the editor as well as in flight; the client attaches them to the KSP parts it creates. | Decided |
| D17 | The topic channel is protobuf from a single schema shared by Rust and TypeScript. | Decided |
| D18 | The mod sets KSP's own part and vessel ids from the server's, so Dragonglass's in-game topics and the server's topics use the same ids. Part ids are therefore 32-bit. | Decided |
| D14 | The Nova mod starts and stops the server. Dragonglass is a UI layer and does not manage it. | Decided |
| D15 | Telemetry is subscription-based and event-driven: the server sends a value, its rate and a timestamp when the rate changes, and the UI interpolates in between. | Decided |
| D16 | Every vessel's orbit is the server's: on rails its trajectory, under physics the osculating orbit of its state in the server's physics, in f64. KSP's own recomputed orbit is never used. | Decided (revised 2026-12-17) |
| D19 | Every change to a vessel's structure is the server's: staging, later undocking and action groups, and what its physics decides (a joint broken by its load, parts destroyed in a crash). The server makes the change in its own world first and sends it to the client as a directive carrying the resulting vessels; the client carries it out and works nothing out (§5.5). | Decided (revised 2026-12-17) |
| D20 | What a part is to the simulation is defined in Nova's own files, in Nova's own format (TOML), each naming the KSP part it is for: Nova's parts, stock's and third parties' alike. The server reads them. KSP sends no simulation data; it reports what only it has: which parts it loaded, their attach nodes, the bodies and launch sites (§5.6). There is no ModuleManager, and nothing of Nova's is written into KSP's `PART` configs. | Decided |
| D21 | The server chooses the active vessel, always: when the player asks to switch, and when the active vessel ends. KSP follows and never keeps a choice of its own. Wreckage that cannot be controlled is never flown: with nothing controllable left nearby the server ends the flight (§5.7). | Decided (revised 2026-12-10) |
| D22 | Which vessels are materialised is the server's decision, by distance from the active vessel; a change is a new desired world (§7). | Proposed |
| D23 | SAS, its modes and actuator allocation are the server's, run in the same physics step as the motion they control: KSP reports the player's input and nothing else. The server shares every turn and translation asked of a vessel among its gimbals, reaction wheels and RCS thrusters (`design/control.md`), applies the settings in that step, and books what it applied (§5.1). | Decided (revised 2026-12-17) |
| D24 | ModuleManager may be installed, for loading other mods. Nova does not use it for its own data (D20 stands). | Decided (2026-12-10) |
| D25 | The unit of resource simulation is the **resource group**: the vessels joined by logistics links (anything that carries a resource from one vessel to another). A group is one solver problem, one simulation, one clock. It is not the physics bubble: being near each other does not couple resources. A group with any vessel materialised or watched by a UI is advanced every tick, as a whole (§6). | Decided (2026-12-10) |
| D26 | Resource groups are advanced in parallel on a fixed pool of worker threads, one per physical core, by fork-join: the main thread hands out groups, waits, and merges the results in group-id order. The simulations stay owned by the main thread, and the result is the same, bit for bit, on any number of threads. The core remains a deterministic function of its inputs (§6). | Decided (2026-12-10) |
| D27 | The server computes every force a part makes or feels and every contact, and integrates. Thrust, gimbal, RCS and reaction-wheel torque, gravity, drag, lift, parachutes and heating are the server's, from its models; collisions with the ground and between vessels are its physics' (D30). Every force is computed for the state the vessel has in the step it acts in. | Decided (revised 2026-12-17) |
| D28 | Under D27, the server works out each vessel's aerodynamics: from its parts' shapes (KSP's models, assembled as KSP reports) and the figures in Nova's definitions, it builds the vessel's aerodynamic model whenever the vessel's shape changes, and evaluates it in each physics step at the state each part has, in the server's air (D29). The model is not sent to KSP for forces. No aerodynamics mod is a dependency (§5.8, `design/aero.md`). | Decided (revised 2026-12-17) |
| D29 | The server owns each body's atmosphere: pressure and temperature against altitude, the atmosphere's depth, the gas's molar mass and ratio of specific heats are Nova's data, one file per body in Nova's own format, stock's transcribed from the game. KSP reports none of it. The server's aerodynamic forces are evaluated in it, never in KSP's own atmosphere (§5.8). The owner's direction is that the server becomes the authority on the bodies as a whole; the rest of a body (§13 item 5) is a plan of its own. | Decided (2026-12-16) |
| D30 | The server's physics: each materialised vessel is one rigid body, one collider per part, simulated on Rapier (forked, vendored under `server/vendor/`, f64, `enhanced-determinism`), deterministic like the rest of the core (D26). A vessel never wobbles: its joints are not simulated as springs in the motion (D34). The frame is body-centred and non-rotating, f64, +Z north, one physics world per body with materialised vessels; the ground and scenery turn with the body, as a frame of their own and not as bodies, and a vessel's contacts with them are Nova's own (§5.9). The step is 0.02 s. The server is the master clock in every scene: it ticks at that step, physics warp is more ticks per second (never a longer step), and pause and warp are its to set (§5.1, §5.9, §6). | Decided (2026-12-17) |
| D31 | KSP is a viewer: every materialised vessel is a packed puppet placed each frame from the server's stream, interpolated on an adaptive playout clock, and KSP's UT follows the server's. The vessel the player flies is drawn ahead of the stream by client-side prediction, from a response model the server sends each tick, over the player's inputs the server has not yet applied (§5.11). | Decided (2026-12-17) |
| D32 | Motion travels on a real-time channel of its own, UDP: snapshots from the server every tick, the player's input from the client every frame, each tagged with the server's tick. Everything that must arrive stays on the control channel (§4, §5.1). | Decided (2026-12-17) |
| D33 | The ground's shape near the server's vessels comes from KSP until the server generates planets: KSP's own terrain quads at the body's finest subdivision, the triangles stock draws and collides with (where stock has built the quad, its vertices as drawn; built by stock's rule elsewhere), wherever the server asks, kept by the server while a vessel needs them and saved with the world; and each launch site's scenery as meshes, which the server caches in its data directory so that a new server has it from its first tick. A vessel the client finds deep below its ground is destroyed by the server (§5.10). | Decided (2026-12-18) |
| D34 | Joints are loaded and break by the rigid vessel's model: each tick the server works out every joint's force and moment from the motion of the parts beyond it and the known forces on them, splits the vessel's contact load among its touching parts by least complementary energy, and breaks a joint whose smoothed load passes its strength (KJR's rule, from each part's strength in its definition). A part that meets something faster than its crash tolerance is destroyed. Joint stress is shown to the player (§5.9). | Decided (2026-12-17) |
| D35 | Nova's physics engine is its own, evolved from the Rapier fork into an engine for spacecraft: it keeps what Nova's vessels need and is specialised where they differ from the general case (one rigid body per vessel, contacts of a vessel's hulls against its body's ground, scenery, the sea and other vessels, a body's rotating ground as a frame of its own, planet-scale f64 positions, gravity per body, joint loads worked out beside the motion), and drops general machinery Nova does not use. It changes by replacing pieces behind `nova-physics`'s interface, each held to the same invariants (rest, loads, splits, determinism) as what it replaces. | Decided (2026-12-18) |
| D36 | The client predicts the flown vessel with the server's own physics code, built as a native library and called from KSP's Mono, so prediction and the server's step are one source and agree bit for bit for the same inputs (§5.11). | Decided (2026-12-18) |
| D37 | Engines and thrusters are drawn by Waterfall, which Nova requires (with an effects pack for the parts installed, WaterfallRestock with ReStock); stock's own engine effects are not driven. Waterfall's controllers that read stock's engine, RCS and gimbal modules or KSP's air are Nova's on every part Nova draws, fed from the server's output and its air (§5.12). Waterfall plays no sound: Nova.Client plays the clips the parts' configs name, from the same output. | Decided (2026-12-18) |

## 3. Ownership

| State | Owner | Notes |
|---|---|---|
| Resources, component state, hysteresis, thermal state | Server | |
| Comms network, science, archive | Server | World-level; no longer tied to the flight scene. |
| Crew roster, career state, game clock history | Server | KSP holds a mirror where stock needs one (portraits, EVA). |
| Vessel structure (part tree, attachments, staging, configuration) | Server | The server changes it itself (staging a decoupler, a joint broken, parts destroyed in a crash) and tells the client the result (D19, §5.5); the editor reports assembly. |
| Part and resource definitions (dry mass, command, tanks, batteries, electrical devices, engines, decouplers) | Server | Nova's definition files (D20, §5.6). KSP's `PART` config has the model and rendering, and the title. |
| Attach nodes | KSP | From the compiled prefabs, per variant; reported at start. With no KSP the server uses nodes extracted from one earlier (§5.6). |
| The active vessel | Server | Chosen by rule when the active vessel ends; a switch the player asks for is a command the server grants (D21, §5.7). |
| Celestial bodies, launch sites | KSP | Stock's are baked into game assets, not config files; the client reports them at start. Their atmospheres are the server's (D29). Whether Nova owns the rest of a body's definition is open (§13 item 5). |
| The ground's shape near the server's vessels, and launch sites' scenery | KSP | Its terrain quads, built by stock's rule and sent when the server asks, until the server generates planets (D33, §5.10). |
| Each body's atmosphere | Server | Nova's data, one file per body (D29); the server's aerodynamic forces are evaluated in it (§5.8). |
| Craft definitions | Server | The document open in the editor (§9). Fixture crafts remain for tests and development. |
| Trajectory of every vessel on rails, including SOI crossings | Server | Patched conics in f64, worked out ahead of the clock. A vessel goes on rails inside the server (rails warp, out of physics range) from its state in the server's physics, and returns to physics from its trajectory's state. The client sets a ghost's orbit from the server (`SetOrbit`), and stock's own change of body is switched off for it. |
| Which vessels are materialised | Server | By distance from the active vessel (D22, §7). |
| Flight plan: maneuver nodes and predicted patches | Server | KSP's map view renders orbits supplied by the server. |
| Position, velocity, attitude of every materialised vessel | Server | A rigid body in the server's physics (D3, D30); sent to the client every tick on the real-time channel, and saved with the world. |
| Attitude control: SAS, its mode and hold attitude, the RCS switch, the control point, sharing work among actuators | Server | Run each tick in the physics step it acts in (D23, §5.1; `design/control.md`). Switched by topic operations and by KSP's keys as commands; saved per vessel. |
| Forces a part makes or feels: thrust, gimbal deflection, RCS nozzle thrust, reaction-wheel torque, gravity, drag, lift, parachutes, heating | Server | Applied in the server's own physics step (D27). |
| A vessel's aerodynamic model (its shape as the air meets it, its coefficients) | Server | Built from the parts' shapes and their definitions when the shape changes, and evaluated by the server each step (D28, §5.8). |
| Contacts, collisions, joint loads, breakage, crash destruction | Server | Its physics and the rigid vessel's model (D30, D34, §5.9); the results reach the client as directives (§5.5). |
| Player input (stick, translation, throttle) | KSP | Read before fly-by-wire and sent on the real-time channel, tagged with the tick it is for; stock's SAS is switched off. The SAS and RCS switches, staging and every other discrete act are commands to the server. |
| Player operations from the UI (toggles, loadouts) | Server | Sent by the UI directly; never routed through KSP. |
| Universal time, pause and warp | Server | The server ticks in every scene and sets pause and warp; KSP's UT follows the server's (D30, §6). |
| Save files (`.nvs`) and craft files (`.nvc`) | Server | |

**Rule for part modules:** a module renders from current server state and never from transitions. A solar panel is shown extended because the server says it is extended. This is what makes part-tree reuse safe (§7) and is the test for whether logic belongs in the client: if it would be wrong after a reused tree receives its next state frame, it belongs on the server.

## 4. Processes and channels

**Lifecycle.** The Nova mod starts `nova-server` as a child process at game start and stops it at exit.

- The server binds two loopback ports of its own choosing and announces them, with a random token both channels require, as one JSON line on standard output: `{"nova_server":{"control":"127.0.0.1:41873","topics":"ws://127.0.0.1:38211/topics","token":"…","log":"…","build":"…"}}`. That line is the only thing it writes there.
- The parent starts it with a pipe on standard input and keeps the pipe open. End of file on it means the parent has died, and the server exits. It also exits on `Goodbye`, on SIGTERM or SIGINT, and when the control connection has been gone for longer than a linger time.
- On connect the two exchange `Hello` and `Welcome` carrying the protocol version and build id; a mismatch is a `Reject`, shown to the player as a hard error. `Welcome` also gives the real-time channel's port and a session key. There is one control client at a time.
- If the server dies, the client pauses the game and reports it; recovery is restart and load, never silent continuation. If the client's connection drops, the world is kept and the clock held.

`nova-server --dev` runs standalone for development: fixed ports (47600 and 47601), no token, and it does not exit on its own.

`nova-server --debug` relaxes the game's rules for test flights. Off by default. Each relaxed rule is named, the server's log says at its start which are, and the exception is stated with the rule it is to:

- *Immortal crew*: kerbals do not die (`design/crew.md` CREW-5).

It is apart from the development commands (`--dev-commands`): those add tools and change no rule, so that tests which use them play by the real rules; `--debug` changes rules and adds no tool. Neither switches the other on. The rules are part of the server's configuration, given when the core is made: a black-box journal holds them and its replay follows them. They are not part of a save, which is the same kind of save whichever rules it was played by.

**Control channel (KSP ↔ server).** TCP on 127.0.0.1 (not a Unix-domain socket: Unity's Mono has plain sockets on every platform KSP runs on). Each message is a 4-byte little-endian length followed by that many bytes of protobuf (protobuf-net's `PrefixStyle.Fixed32`); a length above 16 MiB closes the connection. It carries everything that must arrive: commands, client reports, directives (reconcile, structure changes) and the parts' state as it changes. [`proto/nova_control.proto`](../proto/nova_control.proto) is the normative definition; §5 is a summary of it.

What the player does goes ahead of what is being uploaded: a command reaches the server about as soon as the link allows, whatever else is being sent. The client sends in four lanes, the first that has anything first, in order within each: commands and everything not named here; terrain; logs and development answers; the parts' geometry and scenery. A large message goes in pieces, and the client keeps the socket's send buffer small, since what the system has been handed cannot be overtaken either. What a command depends on is never overtaken by it: the commands that make a vessel or a craft wait for the parts' geometry reported before them. The rule, message by message, is `proto/nova_control.proto`, "What may overtake what". Pieces are put together in the network layer; the core and the black box have whole messages only.

**Real-time channel (KSP ↔ server, D32).** UDP, carrying protobuf ([`proto/nova_realtime.proto`](../proto/nova_realtime.proto), its normative definition): snapshots of motion from the server every tick, the player's input from the client every frame (§5.1). The client's first datagram names the session key `Welcome` gave; a datagram with another key, from another timeline (epoch), or that does not parse is dropped. Nothing on it needs to arrive: a lost snapshot is covered by the next, and every input packet repeats the samples before it. One lost packet never holds up the ones behind it, as it would on TCP. The key travels in clear, as the control channel's token does: anyone who can see the traffic can send input and redirect the snapshots, so the channel is trusted only on loopback or a private tunnel (#221).

**Topic channel (UI ↔ server).** WebSocket carrying protobuf, generated for Rust and TypeScript from one schema ([`proto/nova_topics.proto`](../proto/nova_topics.proto), D17) and specified in [`topic-protocol.md`](topic-protocol.md). Topics are cut per vessel subsystem (all tanks on a vessel is one topic), not per part. Operations from the UI go to the server on this channel, including game-level ones: quicksave, load, revert, switch vessel.

**Debug channel (development tool ↔ server).** Development only: the server listens for it only when development commands are on (`--dev`, `--dev-commands`), and announces it as `"debug"` beside the other two, in the announcement and in `<data dir>/server.json`. TCP with the control channel's framing, carrying [`proto/nova_debug.proto`](../proto/nova_debug.proto), which is its normative definition; `tools/nova-dbg` speaks it. Any number of peers, none of which keeps the server alive. It looks into the server (read-only), sends control-channel commands as KSP would (not KSP's own reports), drives the clock when no KSP is attached, and reaches into the attached KSP through the control channel: C# evaluated in the game (`DevEval`) and screenshots (`DevScreenshot`), relayed by the network layer outside the core. Nothing on it is part of the game.

**Black box (development only).** With development commands on, the server keeps a journal from every load on (a new game, the resume on entering a game, a load, a quickload, a revert): a header holding everything the load starts from (the save's bytes, the catalogue's sources, the configuration, the core's state a load does not reset, and the hash of the executable) and then every input the core is given, with its time. Replay restores a core from the header and feeds those inputs through `handle`, the load first. It rests on two properties of the core: it is deterministic, the same inputs giving the same outputs on any number of worker threads, and `handle` is its only entry point, so whatever reaches the core is an input a journal holds. Anything that would make a run depend on more than its inputs (such as the history of what was put into the physics engine: a load builds the ground again in a fixed order) is made to depend on them alone. Only the executable that recorded a journal replays it. A replay can stop at a point and answer the debug and topic channels; what it is sent there goes through `handle` off the record, and the replay goes on from it. It writes what each subsystem computes as timestamped records through a tracer that only a replay holds and the core never reads, so tracing changes nothing.

**Subscriptions.** The UI subscribes to the topics it is displaying; the server sends nothing for topics with no subscriber and never sends whole-world snapshots.

**Event-driven frames.** The simulation's state is already "value, rate, time of last change" (§6 of the solver spec), so that is what goes on the wire:

- A quantity that evolves between events is sent as its value, its rate, the UT they apply from, and its bounds. The server sends a new frame only when the rate changes, which is when the solver produces a new result. The UI computes the current value from its own clock.
- State following a local trajectory (thermal approach, slew, decay) is sent as the trajectory's parameters, on the same basis.
- The clock itself is a topic: UT, warp rate, and the wall-clock instant they apply from. It is sent on change, and the UI extrapolates UT.
- Quantities driven by the player frame to frame (throttle, attitude demand, live thrust) are the exception. They are sent at a capped rate while they are changing and not at all while they are steady.

A vessel with nothing happening therefore produces no traffic, however many parts it has. This replaces the old mod's behaviour of every part emitting three topics at 10 Hz (issue #19).

## 5. Protocol

A summary. [`proto/nova_control.proto`](../proto/nova_control.proto) is the normative definition, with field-level detail and the choices it had to make.

### 5.1 The tick (flight)

The server ticks (§6): each tick advances the world by one physics step of 0.02 s. In a tick it takes the player's input for that tick, runs attitude control, computes every force, steps its physics, works out the joints' loads and what breaks or is destroyed (§5.9), and books what was applied in the resource simulation. Ticks are numbered; tick number times the step is *server time*, which the real-time channel carries.

`Snapshot` (server → client, real-time channel, every tick):
- the tick, server time, UT, the epoch, and the warp rate;
- for each materialised vessel: its id, the structure revision it describes, position (f64, in the body-centred non-rotating frame), velocity, acceleration, attitude and spin, and a `cut` mark when its motion is discontinuous (a contact impulse past a threshold, a split, a new body), across which the viewer does not interpolate;
- for the vessel the player flies, its *response model* (§5.11): mass, principal inertia and axes, centre of mass, the force and torque acting now with the controls as they are, the derivatives of force and torque with each control axis and the throttle (from the allocation the server has just solved, so SAS and the share among gimbals, wheels and RCS are in them), the aerodynamic force's derivatives with attitude and velocity, whether the vessel is in contact with anything, and whether an actuator's supply limits, or may limit before the client's prediction reaches past the tick, what it gives (a reaction wheel's store empty or nearly so, a tank running dry under RCS or an engine);
- the last tick whose input the server applied.

`Input` (client → server, real-time channel, every frame and at least 50 times a second): the control sample for the flown vessel (pitch, yaw, roll and translation, each -1 to 1 in the control point's axes, read from stock's input before fly-by-wire and without trim; the throttle), tagged with the tick it is for, `ceil((wall + baseline + lead) / dt) + 1` (§5.11), and with the vessel it was read for, with the previous three samples repeated; the session key, the epoch, and the client's clock, which each snapshot echoes with the tick the packet arrived in, so that the client measures its lead. A sample for another vessel than the one flown is dropped. The server keeps the samples by tick and applies each at its tick; a sample that arrives after its tick is dropped, and the next carries on. The latest sample wins. Discrete acts (staging, the SAS and RCS switches, everything else) are commands on the control channel, never input.

**Parts' state** that is not motion goes on the control channel as it changes, keyed by tick (`PartUpdates`): each part's mass as a ramp in UT (for display), thrust fraction and gimbal deflection (for effects), deploy and parachute state, the SAS and RCS switches and the control point, joint stress (§5.9). A vessel is restated in full after a reconcile, a split or a dock. A steady burn sends nothing.

**Attitude (D23, D27).** For each vessel it controls (`design/control.md` CTL-1 to CTL-3) the server runs SAS and shares the demand among the vessel's gimbals, wheels and RCS nozzles in the tick, and applies each actuator's setting in that tick's step. SAS reads the vessel's rotation from its rigid body. Nothing is predicted across a delay: the answer and the motion are the same step.

**Booking.** What the server applied in a tick is what the resource simulation books for it: propellant and charge are drawn for the thrust, RCS impulse and wheel torque of that step, never as a debit outside the solver. A tank or wheel store that runs dry within a step gives what it has, and the next tick's allocation drops the actuators it no longer supplies.

**Epoch.** Every load, quickload, revert and new game puts the server's world on a new timeline with a new epoch, carried by `Reconcile`, by every snapshot (and by the topic channel's clock). Input from an earlier epoch is dropped; a snapshot from an earlier epoch is ignored by the client.

### 5.2 Reports (client → server)

Carried on the control channel. Each is answered with a status.

- `TerrainQuads(body, quads)` — quads of a body's ground the server asked for: each one's place in the body's quad lattice, its vertices and its triangles (§5.10).
- `Scenery(site, meshes)` — a launch site's static colliders (§5.10).
- `BelowTerrain(vessel)` — the client finds a vessel substantially below its own ground; the server destroys it as a high-speed penetration (§5.10).
- Crew: `CrewEva`, `CrewBoard`, `CrewTransfer`.

### 5.3 Commands (client → server)

Each is answered by exactly one result, in the order they come.

Game: `NewGame`, `LoadGame(name)`, `Quicksave`, `Quickload`, `SaveAs(name)`, and `RequestScene(scene)`: the player asked to change scene, and the server grants it with `EnterScene` and `Reconcile`.

Clock: `SetWarp(rate)`, `SetPaused(paused)`. Stock's warp keys and warp controls, in every scene, are patched into them; the server sets its own rate (§6) and the client follows it.

Flight: `Launch(craft, site, crew)` (crew seat by seat; none: the server's suggestion, `design/crew.md` CREW-14), `RevertToLaunch`, `RevertToEditor`, `Recover(vessel)`, `Terminate(vessel)`, `SwitchTo(vessel)`, `Stage`, `SetSas(vessel, on)`, `SetRcs(vessel, on)` (stock's SAS and RCS keys, patched into commands as the editor's undo keys are; a press names the state the player wants, the opposite of what the last press not yet answered asked for or else of what the server last said, so one that comes late or twice cannot invert it).

- `Recover`: the vessel must be standing (landed, splashed, on its launch site) on the body the launch sites are on; it is removed, and the answer says what came back (parts, dry mass, each resource). What it is worth is open (§13 item 8). Anything else is refused. `Terminate` removes any vessel.

Development and tests: `DevPlace(craft, orbit or place on a surface)` puts a new vessel straight onto rails; `DevOverloadJoint(vessel, part, factor)` scales the strength of a joint in the server's physics so that a load breaks it (§5.5). Refused unless the server runs with `--dev`, `--dev-commands` or `NOVA_DEV_COMMANDS=1`.

Start-up: `ReportInstall(parts with their attach nodes, bodies, launch sites)`, once, at the first main menu (§5.6).

Editor (§9): `StructureChanged(everything the editor holds)`, answered with the id of every part reported; `NewCraft`, `OpenCraft(name)`, `SaveCraft(name)`, `ListCrafts`, `Undo`, `Redo`. `Launch` with no craft name launches the open document.

### 5.4 Directives (server → client)

- `Reconcile(epoch, ut, desired world)` — see §7.
- `EnterScene(scene)` — after a load or revert, and when a requested scene change is granted.
- `SetOrbit(vessel, orbit)` — for a ghost, whenever its orbit changes (a vessel leaving physics range, an SOI crossing). The client replaces KSP's orbit for it, body included.
- `Separate(id, vessel, part, reason, resulting vessels)` — the server has separated a vessel at the joint above `part` (§5.5): a decoupler staged, or a joint broken by its load (the reason says which, and names the joint). `part` is the root of the piece that leaves: for a decoupler the decoupler itself, or, where its explosive node faces away from the root, the part attached there. The client splits the puppet's part tree into the vessels listed, under their identities; each is drawn from the stream from then on.
- `DestroyParts(id, vessel, parts, resulting vessels)` — the server has destroyed parts (a crash, a high-speed penetration); the vessel ends when nothing is left of it.
- `SetActiveVessel(vessel)` — the vessel the player flies has changed (§5.7).
- `TerrainWanted(body, quads)` — the quads of the body's lattice the server needs (§5.10).
- `SetEditorCraft(craft)` — what stock's editor is to hold (§9): sent as the editor is entered and after a new craft, an opened file, an undo or a redo.
- `Notice(text)` — something the player is told now (the flight ended and why; which vessel is flown after a break-up; a background vessel crashed). Shown on screen and logged.

### 5.5 Who changes a vessel's structure

Every change is the server's (D19). The server makes it in its own world in the tick it happens: the new vessels exist, with their ids, parts, structure hashes and their own resource simulations, before anything is sent. The directive carries those identities, and the client carries it out and reports nothing back.

- **Staging** splits the vessel at the joint each decoupler cuts (`design/staging.md` STAGE-10) and its rigid body with it.
- **Breakage**: a joint whose load passes its strength (§5.9) splits the vessel there, by the same directive with the reason and the joint.
- **Destruction**: a part that meets something faster than its crash tolerance, or a vessel found below its ground (§5.10), is destroyed; the kerbals in a destroyed part die.
- Undocking, action groups and editor-defined sequences use the same directives. Docking is the server's too, when its physics brings two ports together.

Each new piece's body starts with the old body's velocity at its own centre of mass and the old body's angular velocity (a decoupler's ejection impulse then pushes the two apart along the line between their centres of mass), and the snapshot after the change marks each piece `cut`. The pieces were one body, and their hulls may overlap where the parts' did: each pair of colliders whose shapes intersect at the change does not collide until its shapes no longer intersect or move deeper into each other than they were, and for 2 s at most; pairs that do not intersect collide at once. A later change carries over only the pairs that still intersect, with the time they had left. Which piece keeps the vessel's id is decided once, by the server, as it makes the change: a vessel is its root part, so the piece holding the root keeps the id and every other piece is a new vessel; when the root part is destroyed every piece is new and the old id ends (`design/vessels.md` VES-1).

The window. A directive takes a frame or more to be carried out, and snapshots already sent describe the vessel as it was. Each snapshot names the structure revision of each vessel it describes, so the client never places a part tree from a snapshot of another structure. A directive belongs to its timeline: a load or revert drops it on both sides. A desired world names the last directive it includes, so the two are applied in the order they were sent.

The server derives each vessel's situation (landed, splashed, flying, in orbit) from its contacts and altitude.

### 5.6 What a part is

**Nova's definition files.** What a part is to the simulation is in Nova's own files: TOML, one file per part, read strictly (`server/nova-server/src/defs.rs` documents the format; units are in the key names). A definition names the KSP part it is for and says nothing KSP needs:

```toml
part = "liquidEngine3.v2"      # KSP's name for the part
dry_mass_kg = 500

[engine]
thrust_n = 60000
isp_s = 345

[[engine.propellant]]
resource = "LiquidFuel"
ratio = 0.9
```

Resources are defined the same way (`[[resource]]`). The server reads every `*.toml` under its definitions directories; in an install that is `GameData/Nova/Data` (from `data/` in the repository). A file that is wrong (it does not parse, an unknown key, an impossible number, an undefined resource, a part defined twice) is a *problem* naming file, line and column, and no game starts until it is fixed.

**Which side says what.** Each fact has one source:

| Fact | Source |
|---|---|
| Which parts are simulated; dry mass; command; tanks, battery, loads, generators, engine, fuel cell, decoupler; aerodynamic figures (a wing's planform, a canopy, a part's strength); a part's structural strength and crash tolerance (stock's `breakingForce`, `breakingTorque` and `crashTolerance`, transcribed once into each definition as designed data); resource densities and boil-off | Nova's definition files |
| Model, textures, colliders, effects | KSP's `PART` config; the server reads only the model's meshes and colliders, for a part's shape (below) and its collision hulls (§5.9) |
| A part's outer shape (per variant, and per state where the part changes shape) | The meshes of KSP's model files, read by the server; which meshes and where they sit, KSP's report; before one, the `PART` config's `MODEL` nodes |
| Temperature limits, conduction constants | KSP's report, from the compiled prefabs; the server's heating reads them (D27) |
| A part's title | KSP's `PART` config, read by the server (through stock's localisation dictionary) |
| That a part exists | KSP's report of what it loaded; before one, the `PART` configs the server read |
| Attach nodes (id, position, orientation, size; per variant where a variant moves them) | KSP's report, from the compiled prefabs; before one, the extracted file. A node's size enters its joint's strength (§5.9) |
| A part's bounding box (per variant) | KSP's report, from the prefab's renderers |
| Where a part's actuators are and which way they point (RCS nozzles, thrust transforms, the gimbal's pivot and axes, a command part's control direction; per variant where a variant moves them) | KSP's report (`ReportPartGeometry`), from the prefab's transforms, placed on the rigid vessel by the part's pose in it; how strong they are is Nova's definition files |
| A procedural part's dimensions, and everything derived from them: its attach nodes, its body, its outer shape, its mass | The server: the definition's `[shape]` and the part's configuration in the craft document |
| Each body's atmosphere (pressure and temperature against altitude, depth, the gas) | Nova's definition files (`data/Bodies`), matched to KSP's bodies by name; a body with no file has no air |
| Bodies (all but their atmosphere), launch sites | KSP's report; before one, fixtures |
| The ground's shape near a vessel, a launch site's scenery | KSP, when the server asks (§5.10); kept quads in the save; in tests, synthetic quads |

A `PART`'s `mass` is nobody's source: the server's physics uses its own, from the definition's dry mass and what the part holds, and tells KSP each part's mass for display.

**What KSP reports.** At the first main menu the client sends `ReportInstall`: the name of every part KSP loaded with its attach nodes, the bodies, the launch sites. Attach nodes cannot be had from config files alone (some are set from model transforms, some move with the part's variant), so KSP's part loader is the authority and the craft the server stacks are stacked from what it reports. The answer names the parts the server simulates, and the client takes stock behaviour off exactly those.

Nothing is compared byte for byte and nothing refuses a game because the two read different files. The one check: a definition naming a part KSP did not load is left out and reported as a *warning* naming the part and the file, in the answer and in both logs; games proceed. (Whether a hash of every config file is compared before release is open: §13 item 5.)

**With no KSP** (`--dev`, tests, UI work in a browser) the server has the definitions, the titles if it was given a GameData directory, and attach nodes from an *extracted* file: what a KSP reported, written out in the same TOML format and checked in for the stock parts the fixtures use. It is kept in step with what KSP reports.

A definition marked `stand_in = true` holds stock's numbers converted to Nova's units, not a Nova design.

**Procedural parts.** A definition with a `[shape]` table is a part whose shape the player sets (Nova's Payload part and Payload Adapter, `design/payloads.md`): it names a kind and the range and default of each dimension. The dimensions a craft gives the part are configuration, keyed by part id like any other (§9). Its geometry is the server's: from the kind and the dimensions it works out the attach nodes (which replace what KSP reported for that part), the body the payload checks measure against, its outer shape (§5.8), and the mass. KSP is sent the whole shape (`EditorPart.shape` in `SetEditorCraft`, `EditorShapes` after a change) and builds the part's mesh and colliders and places its nodes from it; it works out nothing of its own and holds no state. Origins are at the node, so a change of dimension never moves a node or another part. Neither part flies.

**Bounding boxes.** `ReportInstall` carries each part's bounding box in its own axes, and one per variant that changes it (`LoadedPart.bounds`, `VariantNodes.bounds`), for the payload's envelope check (`design/payloads.md` PAY-17).

### 5.7 The active vessel

Which vessel the player flies is the server's to say (D21). It is in every desired world (`Reconcile.active_vessel`), and between desired worlds it changes by `SetActiveVessel`: a directive of its own because a desired world restates every vessel, and one sent while a break-up is still being carried out would be compared with a scene that does not yet have the pieces' ids. The directive is sent after the structure directive that introduces the vessel it names.

- **The player asks.** Stock's ways of switching (the vessel-switch keys, the map view, the tracking station's "fly") do not switch: the client turns them into `SwitchTo`, and KSP follows when the server grants it. The UI's switch is the same command.
- **The active vessel ends** (its root part is destroyed; it is recovered or terminated). The server chooses, by this rule:
  1. a piece of *that break-up* that can be controlled (it has a command part): the most massive, then the lowest id. The break-up is the splits the server's physics made in the two seconds of UT before the vessel ended; what was staged or shed earlier in the flight is not a piece of it;
  2. otherwise the nearest materialised vessel that can be controlled and is stable (standing on the ground, or on an orbit clear of the surface and the atmosphere);
  3. otherwise nothing. Wreckage that cannot be controlled is never flown (KSP often throws it off at great speed, and there is nothing to do with it). The server ends the flight: a `Notice` saying why, then `EnterScene(TRACKING_STATION)` and its desired world, after the directives that made the break-up. The wreckage stays in the world, on rails from its last state in the server's physics.
- **KSP never keeps a choice of its own.** Every frame the client makes KSP's active vessel the server's. Stock's own pick of the next vessel after a crash is switched off.

Which vessels are pieces of which is known for the splits of the current timeline only; after a load the rule works from the vessels there are.

### 5.8 Aerodynamics

The server works out what a vessel's shape does to the air and applies it in its own physics (D27, D28; the rules are `design/aero.md`). The design and its reasoning are in `docs/superpowers/specs/2026-12-16-aero-design.md`.

- **Shapes from KSP's models.** A part's shape is its model's meshes, which the server reads itself from KSP's `.mu` files in GameData, whole. Which meshes make the part and where each sits in it is KSP's to say, since ModuleManager, `MODEL` nodes, variants and animations decide it as KSP loads the part: for each simulated part, under each variant, and for a part that changes shape (a deployable, a cargo bay's doors, a fairing) in each of its states, KSP reports every active mesh and collider by its model file, its object and component in that file, and its placement in the part's axes. The server asks for this in `InstallCheck` and KSP answers with `ReportPartGeometry`, as for solar panels. A mesh with no file is sent as triangles, and so is any mesh the server asks for because it cannot read the file. The server chooses colliders or renderers per part by one rule. With no KSP the server assembles each part from its `PART` config as KSP would. A procedural part's shape is the server's, from its dimensions (§5.6).
- **The model is the server's.** Whenever a vessel's shape changes (`design/aero.md` AERO-4), the server builds the vessel's aerodynamic model: it voxelises the whole vessel from its parts' shapes and poses, finds what the air meets and what is shielded, takes the cross-sectional area along its length and the wetted area of each part, and from these and the wings' planforms in their definitions works out, for each part, its force and moment coefficients against Mach number, angle of attack and sideslip, with the point they act at. Building it is a deterministic function of the shape and the definitions, done on the worker pool, never per frame. The editor's aerodynamic figures (AERO-19) are the same model evaluated by the server.
- **Evaluated by the server.** Each physics step the server evaluates the model in the flow at each part (velocity relative to the air; density, speed of sound and viscosity from the server's atmosphere at the part's altitude) with the control surfaces' deflections, and applies the forces at their points. The client has no aerodynamics; stock's drag and lift act on nothing, since KSP moves no vessel.
- **Until a new model is built.** A part a break-up has made part of a new vessel (D19) flies on the coefficients the model gave it alone in the airflow, which the model carries for every part, until the server's model of the new vessel is built. A part moving between shapes (a panel unfolding) flies on its model's coefficients between its two shapes, by how far it has moved.
- **Heating is the server's** (D27, `design/aero.md` AERO-18): it follows from the same model's flow (the shape the air meets, what is shielded, the Mach number) in the server's air, not from KSP's part-thermal model or KSP's atmosphere.
- **Loads break parts on the server.** The server compares each part's aerodynamic load with its strength (from the model), and an open canopy's dynamic pressure with what it can take, and breaks the part off when it passes it, as any other structure change (§5.5).
- **The air.** Each body's atmosphere is the server's (D29): pressure and temperature against altitude, as curves of keys with tangents evaluated as KSP's are, the atmosphere's depth, and the gas's molar mass and ratio of specific heats, from which density and speed of sound follow by the ideal gas law. It varies with altitude only. The server evaluates them at each part's altitude each step, so a part's air in flight is the one the editor's figures use. What else in KSP reads KSP's own atmosphere (effects, stock's readouts) keeps doing so; stock's curves are Nova's data, so the two differ only in KSP's day and latitude temperature offsets.

### 5.9 Physics on the server

Every materialised vessel is a rigid body in the server's physics (D3, D30), adapted into the core as the aerodynamics is (a pure crate, `server/nova-physics`, and its adapter in `nova-server`).

- **One rigid body per vessel**, one collider per part on it: the convex hull of the part's collider meshes (the meshes the server already reads for its shape, §5.8). A part with no collider mesh does not collide.
- **Mass properties** from each part's wet mass (the resource simulation's mass ramp at the tick's UT) at its place in the vessel, and each part's inertia from its hull at uniform density, scaled to its mass. They follow the masses as they change.
- **Forces each tick**, applied at their points: thrust along each engine's thrust transforms with its gimbal's deflection, RCS nozzles, wheel torque, gravity from the ephemeris (each body a point mass, at the centre of mass), aerodynamics and parachutes from the vessel's model (§5.8). SAS and the allocation run in the same tick and take the vessel's rotation from its rigid body.
- **The step** is 0.02 s with 8 solver iterations, and no limit on speed. Physics warp, up to 4x, is more ticks per second of real time, never a longer step.
- **Spawning on the ground.** A new rigid body standing on the ground feels its gravity eased in over its first second, so a launch starts with no contact transient.
- **Contacts with the ground.** A vessel's hulls against the ground and scenery are one problem, solved for all its points together in each of the solver's substeps: no point moves into the ground, the ground only pushes, and friction resists sliding by at most its share of the push. The answer is the least of a convex function, so it does not depend on the order of the points, shares a load evenly, and never gives a vessel energy: a vessel that touches down loses energy until it lies still, and one at rest on the ground does not move at all. Two things a rigid vessel on rigid ground would lack are put in, each from a stated measurement and neither a tuned number:
  - *An impact takes time*: 8 ms, a quarter of the period of the lengthwise vibration a launcher asks of what stands on it. Points that reach the ground within that time of the first strike with it, the later the less, so a craft that lands a few tenths of a degree off level lands on its foot and is not thrown over one edge of it. A part that was stopped that way before it touched has not struck anything and cannot crash by it.
  - *Rocking is damped*, at a fifth of critical, as footings that rock on soil are: a moment against the vessel's rocking and rolling (not its turning on the spot), in proportion to their rate and so nothing at rest. The push under the foot bears it, so it never passes what moving that push about under the foot can give. A craft whose weight has left its foot goes over as it would without.
- **Contacts between vessels.** All the vessels of a body are in one physics world and collide with each other and with the ground (§5.10).
- **Leaving and entering physics.** A vessel is in the physics world while it is materialised and the warp is at most physics warp. Rails warp, or leaving physics range, puts it on rails inside the server, on the trajectory of its state (§7); returning makes its body again from the trajectory's state at that UT. A vessel on the ground is held where it stands, turning with its body, while on rails.

**Joint loads and breakage** (D34), every tick for every vessel:

- *Loads.* Each joint's force and moment are worked out by inverse dynamics over the part tree: the mass times acceleration of the parts beyond the joint, less the known forces on them, with moments about the vessel's centre of mass. The vessel's contact load is its motion less every known force, never the physics solver's contact impulses; it is split among the touching parts by least complementary energy.
- *Strength.* KJR's rule, from the joint's section (its area and second moment of area, from the attach node's size in KSP's report) and the weaker of its two parts' stock `breakingForce` (their definitions): against force (tension and shear) `max(1500 · area^1.5, breakingForce) × 50 × 1000` N, against torque (bending and torsion) `max(6000 · MOI^1.5, breakingForce) × 50 × 1000` N·m. Compression never breaks a joint.
- *Breaking.* A joint breaks when its load, smoothed over 40 ms, passes its strength; the vessel splits there (§5.5). One load solution can overload a whole chain that the first break would unload, so along each path from a part to the root only the most overloaded joint breaks in a tick (the one nearer the load on a tie), and the next tick's loads, on the vessel as it then is, decide the rest.
- *Crash.* A part whose first contact is faster than its crash tolerance is destroyed (§5.5).
- *Stress for the player.* Each joint's load as a share of its strength, force and torque, smoothed over 0.1 s, is served on the topic `VESSEL_STRESS` (event-driven, at a capped rate while it changes, only joints above 10 %), and KSP draws it on the parts as stock draws its thermal bars: two bars, force and torque, hidden below 10 %.

### 5.10 The ground and scenery

The server's physics needs the ground a vessel can touch before more of it could arrive (D33).

- **What is needed.** For each materialised vessel, its bounds swept along its velocity and widened by its greatest acceleration over a horizon of the round trip plus a margin, where that reaches below the body's highest ground (KSP reports it with each body, and whether the body has a sea, until the server generates planets). In flight this is usually nothing. A request not answered in a moment is asked again.
- **Terrain** is KSP's own: the quads of the body's surface at its finest subdivision, the triangles stock draws and collides with. A body's quads are a fixed lattice (six faces of a cube projected onto the body, each divided in four at every level, reported with the body); the server asks for the quads of the lattice under what is needed (`TerrainWanted`) that it neither holds nor has asked for, and the client answers with each quad's vertices and stock's triangulation of it (`TerrainQuads`). Where stock has built the quad, the client sends its vertices where stock draws them (stock stores them in single precision: what is drawn there); elsewhere it builds the quad exactly by stock's rule, so a quad far from the camera is still the finest ground. The answer therefore depends a little on what the camera has built (stock's storage is centimetres off the exact quad); the server keeps the first version of a quad it is sent and does not ask again when stock rebuilds it. The server keeps each quad as a triangle mesh of the body's ground, turned with the body, while any vessel's need, widened by a margin, or a vessel standing on the ground covers it, and lets it go when none does; a quad kept is never asked for again, and a quad not asked for is refused. The quads kept are saved with the world (only those a vessel needs), each once by its place in the lattice, so a vessel on the ground after a load, a quickload or a revert stands on its ground at once. The sea is at sea level: the ground is the higher of the quads and the sea (a vertex under the sea is raised to it), and a vessel at rest on the sea is splashed.
- **Scenery**: each launch site's static colliders (the pad, the runway, buildings) as triangle meshes in body-fixed coordinates, sent once per site with the facilities' upgrade levels that distinguish the geometry. The server caches each site's scenery in its data directory (written outside the core when KSP sends one that differs from the cache, which it then replaces; loaded when the server starts), so a new server has a site's buildings from its first tick, with no round trip to KSP. The cache is made at runtime from what KSP sends, never at build time, and nothing of it is shipped. Until a site's scenery arrives, from the cache or from KSP, the server stands in a flat pad of its own; a vessel standing at the site before its launch when the scenery arrives is stood on it as a launch is (below), still before its launch. Where the cache lacks a site's scenery or holds an older one, a vessel on the ground at the site after a load stands on what the server has until KSP's scenery comes; one it finds inside the scenery then (deeper than one resting on it would be) is lifted straight out by its penetration, keeping its motion, and one resting on it or clear of it is not moved.
- **Standing.** A vessel the server places on the ground (a launch, a development placement) stands on it by its colliders when it first enters the physics; any other vessel on the ground, after rails, a load or a return to physics range, resumes exactly where it stood. A vessel on the ground leaves it only when it has touched nothing for 0.1 s: one rocking where it stands is still standing, and still before its launch.
- **Until it arrives.** The server holds a vessel that would reach ground it does not have yet; a launch waits for its pad's quads. A vessel held is still: nothing on it pushes it, so no engine burns (a solid motor included: its burn waits with its vessel) and no attitude actuator acts.
- **Backstop.** The client reports a vessel it finds substantially below its own ground, the same quads (`BelowTerrain`), and the server destroys it as a high-speed penetration.

### 5.11 KSP as a viewer

KSP draws the server's world and simulates nothing (D31).

- **Every materialised vessel is a packed puppet**: held packed, on rails in KSP's terms, with stock's own orbit updates and placement off, and placed early in each frame from the stream: interpolated in the server's frame at the render time, turned to body-fixed at that UT, and mapped into KSP's world by its drawn rotation of the body and its floating origin. Nothing of stock's (its kill checks, its unpacking, its physics) moves or destroys a puppet.
- **Playout.** Snapshots are stamped as they arrive, on a receive thread. A playout clock in server time runs behind the newest snapshot by one snapshot interval plus the 99th percentile of their lateness over the last 3 s, plus 1 ms; it trims its rate by up to 2 % (gain 2 per second) to keep that delay, and snaps past 250 ms. At physics warp the server runs more ticks a second, so server time passes at the warp rate times real time and the clock runs at that pace; a change of warp restarts its statistics as a pause does. Position is a Hermite curve through the snapshots' positions and velocities, attitude a Hermite curve in rotation vectors through their attitudes and spins; across a `cut` nothing is interpolated. A late snapshot is made up by extrapolation, for at most 0.5 s; when it arrives, only what was drawn is corrected, decaying with a 60 ms half-life.
- **Prediction** of the flown vessel. From the newest snapshot the client integrates the vessel's rotation (Euler's equations, the gyroscopic term included, stepped as the server's physics steps them: `proto/nova_realtime.proto`, `ResponseModel`) and translation with its response model (§5.1) and its own gravity, over the inputs it has sent after the last tick the server applied, to the present plus its lead, and draws that. While the response model says the vessel is in contact with anything or an actuator's supply limits it, and while SAS is on and a sample crosses zero on a rotation axis against the model's controls (SAS leaves an axis alone while it has input and steadies it when it has none, which no derivative follows), it is drawn from the playout instead. Corrections decay with a 60 ms half-life.
- **KSP's UT** is set to the render UT each frame, so the bodies, the map view and the navball follow the server's clock. The orbit KSP shows for a puppet is the server's (D16).
- **What stays in KSP**: parts' effects drawn from the server's state (plumes by Waterfall, engines' and thrusters' sounds from the parts' own configs, §5.12; deploy animations, parachutes), the editor, ghosts, the map view, input, and the reports of the install, the parts' geometry and the ground.

### 5.12 Effects

Engines and thrusters are drawn by Waterfall (D37). Nova keeps Waterfall's part module when it takes a part over, and on every part it draws (one with Nova's module) the controllers Waterfall would feed from stock's modules or KSP's air are Nova's, made from the same config nodes so effects packs load unchanged (`plugins/Nova.Client.Waterfall`):

- throttle, thrust, engine on and engine events (ignition, flameout) from the engine's share of full thrust (`PartOutput.thrust_fraction`); an engine is on while it makes thrust;
- RCS from each nozzle's throttle (`PartOutput.rcs_throttles`, nozzles in the order of `Install.RcsNozzles`);
- gimbal from the server's deflection as a share of the engine's range (`SimulatedPart.gimbal_range_deg`);
- air density and Mach from the server's air at the vessel (`VesselMotion.air_density`, `mach`, each tick), never KSP's.

Waterfall draws and plays no sound; an effects pack that brings sounds writes them into the part's `EFFECTS` for stock's engine and RCS modules to play, and those modules are gone. Nova.Client plays them itself (`Sounds.cs`):

- The clip, its volume and pitch against power, and KSP's volume setting it is under are the part's config as the install has it: the `AUDIO` nodes of the effects its stock engine and RCS modules name, read before the modules come off, or the older `sound_<clip> = <group>` keys. The particles beside them are never played. A part whose config has no such sound has none.
- The running sound follows the share of full thrust, a thruster's the hardest its nozzles fire. Both are functions of the latest output, so nothing is left sounding after a quickload, a change of scene or a vessel going on rails.
- Ignition, shutdown and flameout are changes of the engine's state (`PartOutput.engine_state`, ENG-20) on one timeline: off to anything is ignition, anything to off is shutdown, burning to flamed out is flameout. The first state seen, and the first of a new timeline, sounds nothing.
- Paused, all of it is still.

Nova.Client loads without Waterfall and refuses to run, saying so, when Waterfall or the bridge is missing.

## 6. Time

The server is the master clock, in every scene (D30). The core ticks: an input of its own (`Tick`), fed by a pacer in the network layer at 50 a second times the physics warp, from the wall clock. The core never reads a clock; a late pacer slows the game and never skips a step. One tick moves physics one step of 0.02 s; above physics warp, where every vessel is on rails, a tick moves UT by 0.02 s times the rate. Outside flight there is no physics, and a tick moves UT and the trajectories only. The clock runs while a control client is connected and the game is not paused (with no KSP, while the debug channel runs it), and holds when the control client is gone. Pause and warp are the server's (`SetWarp`, `SetPaused`, §5.3); a new timeline (a new game, a load, a quickload, a revert) starts at real time. KSP's UT follows the snapshots (§5.11), and stock's warp display shows the rate they carry. Samples are tagged for ticks a running clock would reach, so the server lets go of those it holds when the clock is paused or resumed; the client sends none while paused, and when the clock runs again it measures its offset from the server's time afresh (it also does so when every snapshot for a second arrives a pause's worth later than the old offset said, a pause it did not ask for).

- **Trajectories are ahead of the clock.** A vessel on rails has its patches worked out in advance: where it is at a UT is evaluated from the patch that holds that UT, never stepped. A tick that moves the clock by a second and one that moves it by a year arrive at the same place, so the clock can warp at any rate and the server's orbits need no catching up. Sphere-of-influence changes and impacts that a tick passes are applied in that tick, at the instants they happened, and the client learns of each: a ghost's new orbit by `SetOrbit`, a materialised vessel's from the stream, and a vessel that is gone by a new desired world.
- **Resource groups (D25).** Resources are simulated per *resource group*: the set of vessels joined by logistics links, meaning anything that carries a resource from one vessel to another (a power cable between two landed vessels, later). A group is one solver problem, one simulation and one clock, because a flow between two vessels makes their rates one problem. Vessels that are merely close are not a group: the physics bubble couples rigid bodies, not resources. Docked vessels are one vessel and need no link.
  - Simulations are kept by group id with a map from vessel to group; they are advanced, and fail, by group. A group's id is that of its lowest-numbered vessel (derived, not saved).
  - Linking two vessels merges two simulations into one, which is the rebuild docking does (a new problem, the surviving state carried over by a remap, stores put back on the segments the mirror holds); unlinking is the split. Open: what a link is in the world and in a save, the clock of a merged group when its parts had lagged by different amounts (both are brought to the world's UT first, as for any change), sunlight per vessel inside one simulation (one condition per member, each with its own schedule; cycle skipping then needs their periods to agree, which for two vessels on the same ground they do), and a failed solve stopping every member.
- **Groups in the bubble or watched** are simulated with the clock: a group with any vessel materialised, or any vessel a topic subscription is watching, is advanced every tick, as a whole.
- **Other groups may lag.** Each group has its own clock. At ordinary rates all are advanced every tick. Above 50x the unwatched background is advanced once a second of real time, each group in one span, so that the solver's cycle skipping covers whole orbits (the clock moves a tick at a time; a span of one tick is too short to skip in). Anything that reads the whole world (a save, a desired world) first brings every simulation to the clock, and a change to a lagging vessel is made after its group has caught up. `simulated_through_ut` says where the slowest is.
- **Threads (D26).** Groups are independent problems, so they are advanced in parallel. The server keeps a fixed pool of worker threads, one per physical core (`--sim-threads`). Every advance of more than one group is a fork-join on the main thread: it gives each group that has events to process to a worker, waits for all of them, and merges what they report (which parts changed, a failure, an exhausted event budget) in group-id order.
  - *Nothing mutable is shared.* A task has exclusive use of its group's simulation and of its member vessels in the world, whose mirror it refreshes itself, and reads the body table. No group reads another group's vessels. Dropping a failed group, freezing its vessels and logging happen on the main thread during the merge.
  - *The result does not depend on the threads.* One worker or forty-two, in whatever order the tasks run, the stores, change sets, clocks, messages sent and saves are the same bytes; the serial path is the same code in a loop. This is an invariant, and it is what keeps the core a deterministic function of its inputs although it uses several threads. The sockets and the core themselves are one thread.
  - *Small jobs stay on the main thread.* A group with nothing due before the target time only has its clock moved, in place. Groups are handed out only when at least two have events and their estimated work (problem size times events expected) repays the hand-over, which costs 30 to 150 µs; so a tick that advances only the flown vessel starts no task.
  - *The solver handle crosses threads.* A simulation owns HiGHS instances. The wrapper makes a handle movable between threads but usable by one at a time (`Send`, not `Sync`), which is what a task borrowing one simulation needs. HiGHS's only per-thread state is its task scheduler, which an instance looks up at each run and does not keep; every handle runs with one HiGHS thread, so a solve stays on the worker it was given to. The argument holds for the pinned HiGHS version.
  - *What a fork-join does not give.* The main thread waits for the longest task. One group that takes eight seconds to catch up (the station of `solver-spec.md` §6.5 that cannot be cycle-skipped) holds the tick for eight seconds however many cores are idle; backpressure then slows the warp, as before.
  - *Considered and left out: workers owning the background.* Background groups would live on the workers and advance while the main thread goes on ticking. It is left out because it changes what the core is. It would need: the mirror of a background vessel to be owned by its worker between hand-overs, so topics, saves and desired worlds could no longer read the world as plain data without a join or a snapshot; results to be applied at points fixed by the inputs (a UT, a tick number), not when a worker happens to finish, or the core stops being deterministic and the invariant above no longer holds; a way to interrupt a span in progress when the player changes or materialises a lagging vessel (the event budget, checked between events, could serve); the catch-up before a save to become a join; and `simulated_through_ut` and backpressure to be read from clocks the workers publish. Fork-join gets the cores used with none of that.
- **Not simulating ahead.** Running the background's resources *ahead* of the clock was the alternative. It was not taken: state anchored in the future cannot be shown, saved or materialised at the clock's UT without a rewind, and the player can leave warp at any tick. Lagging by a bounded span and catching up on demand has the same cost and no such state.
- **Backpressure.** When a simulation is more than three seconds of real time behind the clock at the current rate, the server lowers its own warp to a rate it can keep; the limit is lifted when the background is within a second and a half.
- **Events that limit warp.** The server steps its own warp down as the clock nears the next event on a materialised vessel's trajectory (an SOI crossing, atmosphere entry, an impact), as stock's warp-to does, and passes it at no more than 50x. The orbits are exact without this; it is so that the player sees the event. The client shows the rate the snapshots carry.
- **Boil-off and cryocoolers** are the old design's (`InsulationTier.cs`, `TankVolume.cs`), in the solver's terms. A tank loses its resource's boil-off times its tier's passive share whatever happens, less what its cooler keeps. Each cooler stage is a consumer on the electrical bus: the share of the loss it can keep boils off into a vent unless the stage, powered, returns it to the tank. A cooler the vessel cannot power in full therefore returns less, and the loss moves from the tier's active share toward its passive share in proportion; its class when power is short is `design/power.md` POW-18. The cooler's heat goes to the thermal model: as in the old design, a saturated heat bus throttles the cooler as a power shortage does.
- **Sunlight** follows the rails: the shadow of the body orbited (a cylinder) for a closed orbit, the horizon for a vessel on the ground, with the Sun's direction moving as the body goes round the star. The day/night schedule is periodic within a window of five degrees of that motion and is worked out again for each window, as a function of the orbit and the UT alone, so a loaded world gets the schedule the saved one had. A vessel under physics is tested every tick from its position in the server's physics. Eclipses by the other bodies of the system are resolved (D9; how: §13 item 7). Terrain and the distance from the Sun (`design/power.md` POW-10) are not modelled.

## 7. Vessel lifecycle: reconcile

The client has two construction operations:

- **Materialise:** build the parts of one vessel from a server-supplied definition, as a puppet placed from the stream (§5.11).
- **Tear down:** destroy one vessel's KSP objects.

The server never asks for these directly. It sends the **desired world** for the client's current scene: the set of vessels that should be materialised, each with its id, structure hash and kinematic state (which places it until its first snapshot). The client compares it with the live scene:

| Live versus desired | Action |
|---|---|
| Same id, same structure hash | Keep the part tree; it goes on being placed from the stream. |
| Same id, different hash | Tear down and materialise that vessel. |
| Live, not desired | Tear down. |
| Desired, not live | Materialise. |

Every lifecycle path is the server changing the desired world:

| Path | Server action |
|---|---|
| Launch | Create the vessel from the craft document at the site; add it to the desired world. |
| Load game | Load the save; send `EnterScene` and the desired world. |
| Quickload, revert to launch | Rewind to the snapshot; send the desired world. Unchanged vessels are reused. |
| Revert to editor | Restore the pre-launch snapshot; send `EnterScene(editor)`. |
| Vessel enters or leaves physics range | Add or remove it (below). |
| Switch to a vessel out of physics range | The desired world around the new active vessel, marked to be loaded as a fresh flight scene. |
| Leaving flight | The desired world for KSC, tracking station and editor contains no materialised vessels; what was materialised goes on rails from its state in the server's physics. |

That last row removes the old mod's behaviour of keeping every vessel's part objects alive in every scene.

**Deferred:** reusing the unchanged portion of a vessel whose structure differs, and pooling part objects. Measure quickload on a large save first.

**Physics range (D22).** The server decides which vessels are materialised: the active vessel and those within 2.3 km of it; a materialised vessel stays until it is 2.5 km away (22.5 km while it flies in an atmosphere, where only physics knows its path). It is the server's decision: the desired world is the server's, materialising needs the server's definition and state, and the server has every vessel's state. Each change is one `Reconcile`; on the same timeline the client goes on drawing kept vessels from the stream and only builds or tears down what changed. A vessel that leaves while under physics is put on rails from its state in the server's physics. Stock's own loading and unloading by distance is switched off per vessel (its ranges), with no patch.

**Ghost vessels (D12, resolved).** Every vessel of the world that is not materialised is, in the flight scene and the tracking station, a stock `Vessel` that is never loaded: built from the `VESSEL` node stock saves for any vessel out of range, with the server's id, name, type, situation and orbit (or place on the ground), and one `PART` entry naming its root part. It has no part objects and no modules.

- *Why stock vessels.* Everything the player needs already works on an unloaded stock vessel with no patching: the tracking station's list and its filters, map icons and orbit lines, selection and focus, targeting, the Fly, Recover and Terminate buttons. Driving the displays directly would mean rebuilding each of those against private stock UI.
- *Why one part entry.* A vessel with no part at all also works in the tracking station and the map, but stock's progress tracking indexes a vessel's root part when its situation changes and throws for an empty one. One entry (data, never built) removes that; it costs nothing in objects.
- *What stock would do to a ghost by itself* is switched off: it is never loaded (its load range is zero; the server materialises it instead); stock does not change its body (the server's propagation does, `SetOrbit`) and does not destroy it in an atmosphere.
- *Patched conics on the map.* Stock draws a selected or active vessel's upcoming patches from its own solver, started from the orbit the server gave it. The two agree, so the server's patches are not pushed into stock's renderer; the UI gets them from the server (`VESSEL_ORBIT`).
- *What happens to a vessel in the background.* It follows its orbit. One that reaches the surface (the body's radius; the server has no terrain) is destroyed there and the player is told. Atmosphere entry is an event, not an end: whether the server's aerodynamics (D27) acts on a vessel on rails is open (§13 item 4).

**Identity.** The server mints vessel ids and part ids. The client writes them into KSP's own id fields (`Part.persistentId`, 32-bit; the vessel id) on the parts and vessels it creates, so KSP, Dragonglass, the server and the UI agree by construction (D18). Every vessel is made by the server (§5.5) and has the server's id from the tick it exists in.

**Structure changes in a live scene** do not go through reconcile. They follow §5.5, and leave the client holding the same structure hashes a `Reconcile` would carry, so a later quickload keeps the part trees.

**When a live reconcile is applied.** At the start of a frame, before puppets are placed, and never between a directive and a desired world sent after it. Kinematics are the server's, in its body-centred non-rotating frame: one state at one time.

## 8. Saves

A save is the server's state, the kinematic state of every vessel in its physics included (with what its body carries from step to step, and the collider pairs of a split's pieces still kept from colliding, §5.5), so that a load goes on as the saved game would: it asks nothing of KSP and is immediate. The player (or autosave) asks for one, from KSP or from the UI; the server writes the save atomically (temp file, then rename) and answers whoever asked.

The persistence schema stays `proto/nova.proto`. The no-backwards-compatibility rule stays.

**Simulation state.** A save holds the resource simulation's state as the world mirrors it: every store's segment (anchor UT, value, rate), not only its level; which controllers are switched on (a fuel cell); which alarms are raised. Loading builds each vessel's simulation again from that and puts every store back on its saved segment, so a loaded world produces the same events at the same instants as the saved one would have. Watches, sunlight schedules and demands are derived from the vessel and are not saved.

Stock persistence that Nova must cover because the stock path is disabled: maneuver nodes, targets, action groups, SAS mode, crew assignments and kerbal type, part temperatures where they matter, and career state.

## 9. Editor

The craft being edited is a document on the server (it is part of the world, so it is rewound with it).

- **The document** holds the rooted craft, the *loose* subtrees the player has detached (held on the pointer, or put down unattached), a staging order, and configuration keyed by part id. A loose part is not part of the craft (not launched, not in the craft's part list), but it keeps its id, its configuration and its place in the staging order until the part itself is deleted.
- **Assembly** (pick, attach, symmetry, drag, re-root) stays in KSP's editor. After each change the client sends *everything the editor then holds* (`StructureChanged`): each part's name, parent, attach nodes used, pose and symmetry group, the craft first and then each loose subtree. Never a difference: the server brings the document in line. A part reported under an id the document holds is that part, whatever happened to it; a part reported with no id (or one the document does not hold) is new; a part of the document that is not reported has been deleted, and its id and configuration with it.
- **Part ids** are minted by the server (D13), from the same counter as every other part's. A new part is reported with id 0, and the answer to the report carries the id of every part in it, in order: one round trip per change however many parts it made (a symmetric placement, a copied subtree), not a request per part. The client writes them into `Part.persistentId` (D18) and keeps the id per part object, re-asserting it if stock renumbers the part. It sends one report at a time; a report sent before the previous one is answered would name the same new parts again, and the server would replace the ids it had just minted (the answers, applied in order, still leave both sides agreeing).
- **Staging is Nova's own**, not stock's (owner's decision, 2026-12-11). The order is a list of stages in the document, first to fire first, each with a stable id; it is edited by commands on the topic channel and drawn from the `EDITOR_CRAFT` topic (`topic-protocol.md` §5.4). The server gives an engine or a decoupler a default place the first time it is part of the craft, so a craft is launchable before any UI has touched it: stock's rule, which the old mod left in charge (an engine burns out before the decoupler above it drops it; with `k` decouplers between a part and the root, an engine goes `2k` stages from the end and a decoupler `2k + 1`). Stock's staging stack is hidden in the editor and nothing is read from it.
- **Configuration** is stored only on the server, keyed by part id, and edited by the UI through server operations: the staging order, a part's tank loadout with the amount each tank starts with (`SetTankLoadout`, `LoadTanksForEngine`), the stages a tank is marked as feeding (`SetTankFeeds`), a procedural part's dimensions (`SetPartShape`, §5.6), the titles of a crewed part's seats (`SetSeatTitle`; `design/crew.md` CREW-13), and a decoupler's options (the old editor's Full Separation; `design/staging.md` STAGE-12).
- **Each tank of a loadout has a starting amount**, 0 to its capacity (the old editor's contents slider). A launch fills each tank to it; the document's mass (the craft list's `loaded_mass`) counts it; it is undone, saved, opened and copied with the rest of a part's configuration. What the server loads by itself is full. `LoadTanksForEngine` keeps each remaining resource's fill fraction, as the old Balance did. A loadout of no tanks is a tank volume the player emptied: it is the player's (never loaded automatically), and distinct from a tank volume nobody has loaded; the way back to automatic loading is a flag of its own on `SetTankLoadout`.
- **Feed marks** (`solver-spec.md` §3.5) are set from the editor with `SetTankFeeds`, by stage number as a flight counts them (served per part); one step of history, saved, copied. Which parts leave with which stage follows each decoupler's explosive node, by the same rule the flight separates by.
- **Tanks start empty; connecting an engine loads them** (owner's decision, 2026-12-11). A tank the player is to fill joins the document uninitialised: nothing in its volume. When the craft comes to connect an engine to it, the server loads it for that engine: the engine's propellants at its mixture ratio by volume, filling the volume as the loadout fit rule counts it. "Connect" is the flight's own rule and nothing else (`solver-spec.md` §3.5; the solver's reach is built from the same rule): the tank and the engine leave the craft with the same stage, or the tank is marked as feeding the engine's stage. An engine burned dry empties exactly the tanks the editor loaded for it, with nothing left over. Once a tank has a loadout, from an engine or from the player, the server never loads it again: not when the engine is removed, not when another is attached. The player's way back is `SetTankLoadout` with no tanks (automatic again) and `LoadTanksForEngine` (the same loading, on request, optionally for a named engine); both are the same loading as the first. Choices made where the owner has not spoken, each open to revision:
  - several engines that burn different things reach an empty tank in the same step: it is loaded for the one that fires first, then the first in craft order;
  - only engines load tanks: a tank reached only by a fuel cell or an RCS thruster stays uninitialised;
  - a solid motor loads no tank, and nothing loads a solid motor's grain;
  - a tank still uninitialised at launch launches empty, and the launch is not refused (`design/tanks.md` TANK-30: there is no list of craft notices; the tank's own row says so);
  - which tanks start uninitialised: every tank whose definition does not declare `[tank_volume] fixed_contents = true`. A tank built for one thing (monopropellant, xenon) and a solid motor's grain carry the key and hold what their definition says from the start;
  - asked for again (`LoadTanksForEngine`, the old editor's Balance), an engine's loadout keeps the insulation tier the player chose for each resource that stays, and fits the capacities with that insulation counted (owner, 2026-12-11: nothing automatic changes a tank the player has touched, and Balance never discards what was configured).
- **Previews** (delta-v, thrust-to-weight, power budget) come from the server simulating the document (`topic-protocol.md` §5.4).
- **Launch.** Every launch is set up in Nova's Launch dialog (`design/editor.md` EDIT-68, `design/payloads.md`), opened from the editor's LAUNCH and from the space centre's launch pad (stock's `LaunchSiteFacility.OnClicked`, patched: the pad's click reaches the UI over Dragonglass, the runway's opens nothing). The dialog sets up the launch on the topic channel (`SetLaunchDraft`, the `LAUNCH_SETUP` topic) and launches it with `LaunchMission`; the server composes a launcher and its payload crafts into one craft (`compose.rs`, a pure function over crafts), launches it, and directs KSP into flight. A craft file launched from the space centre becomes the editor's document as it goes up, so that a revert to the editor opens it. The control channel's `Launch` with no craft name launches the open document under the same rules with no payload chosen: a launcher is refused, a payload craft goes without its adapter. The vessel is built by the same code as a fixture's, with new part ids: the document keeps its own, and can be launched again. A craft stands on the site as it stood in the editor. The height of its root above the ground is measured by the client from KSP's colliders and sent with the structure, since the server cannot know it.
- **What the editor offers.** Parts with no Nova definition are not offered: nothing has an identity in Nova unless it has been designed. Where Nova's UI is installed, the parts list is Nova's own parts browser, drawn from `CATALOG` alone: the categories and which part is in which are designed data in the definition files (`data/Parts/groups.toml`, a `group` per definition), and stock's parts list, category bar and tooltip are not shown. Picking a part up and throwing the held one away are `EditorAction`s, which KSP carries out as taps on stock's list (`EditorLogic.OnPartListIconTap`, `OnPartListBackgroundTap`); neither touches the document, which a part enters when stock's editor attaches it. The pictures of parts and the turning part on the browser's card are composed between the UI and the client over Nova's Dragonglass topics (`NovaPartIcons`, `NovaPartPreview`), with no server: they change nothing in the game. Without Nova's UI stock's list stays, filtered to the parts that have a definition.
- **What the editor holds is the server's to say.** The other direction of assembly: `SetEditorCraft` carries the craft of the document (each part's id, name, parent, pose, attachment, symmetry group, and what stock's editor keeps besides: the offset and rotate tools' own state, the mirror vector, the mesh a surface attachment landed on). It is sent as the editor scene is entered, and after everything that replaces the craft instead of following the editor: a new craft, an opened file, an undo, a redo. The client makes stock's editor hold exactly that and then reports what it holds, as after any change; a report that restates the document (the same parts under the same ids, poses within a tenth of a millimetre) changes nothing in it, not even its revision.
  - *How the client builds it.* It writes a stock craft node from the directive (one `PART` per part, the server's id as both `persistentId` and craft id, links, symmetry and attach nodes by those ids, no module data) and gives it to stock's own craft loader, as a vessel is built from a `VESSEL` node in flight. For another craft (`fresh`: scene entry, new, open) the editor is started over with the node, the way stock loads a craft from its browser; for the same craft at another point of its history, stock's undo is followed step for step (`EditorLogic.RestoreState`), so the tool in hand, the camera and a part being held stay.
  - *Reuse or rebuild.* If the editor already holds the craft of the directive nothing is touched: undoing a staging change or a loadout costs KSP nothing. Otherwise the whole craft is rebuilt, which is what stock does for each of its own undos and loads; no unchanged subtree is kept. *Deferred:* reconciling part by part (keeping the `Part` objects the document still has); it matters for a craft of hundreds of parts, where a rebuild is a visible hitch on every structural undo.
- **Revert to the editor** restores the world as it was before the launch, the document in it, and the document's history as it was at launch. The editor scene starts with the craft the server says (the same directive); nothing of stock's is kept across the flight.
- **Undo and redo are the document's history, on the server.** Every change to the craft is a step, whichever channel it came by: assembly reported by KSP, a staging command, a loadout. A step back restores the craft exactly: parts under their ids, their configuration, the stages under their ids. Stock's Ctrl-Z and Ctrl-Y (every caller of `EditorLogic.RestoreState`) ask the server; the UI has the same two commands.
  - A step is a change to the craft. Parts lying loose in the editor are outside history (as they are outside stock's): taking a part from the list, putting it down or deleting it is no step, and an undo leaves loose parts as they are, except one the restored craft has again, which is gone. The craft's name is not undone.
  - The last 64 steps are kept; the oldest is forgotten when one more is recorded, and an undo with no step left is refused. A new change after an undo discards what could have been redone.
  - History belongs to the open document and to the session: it is not saved, and a new craft, an opened file or a loaded game starts it afresh.
- **Craft files are the server's, and belong to a save** (owner, 2026-12-14; EDIT-61): each save has its own craft files, `<name>.nvc` (`proto/nova.proto`, `CraftFile.document`), kept with the save and written atomically. The crafts of other saves are never listed or opened. A file holds the craft (not loose parts) with its staging and configuration, its parts numbered 1 to n: it holds no identity, and opening it gives every part a new id from the world's counter. `SaveCraft`, `OpenCraft`, `NewCraft` and `ListCrafts` are on the control channel for KSP's side and (but for the last, which is the `CRAFT_FILES` topic) on the topic channel for the UI. Stock's editor toolbar is not shown: Nova's UI draws its own, whose craft actions (new, open, save, undo, redo, the name and description) are these topic commands, and whose other buttons (the tools, symmetry, angle snap, coordinate space, launch, exit; and the parts browser's pick and throw away) are the topic channel's `EditorAction`, passed on by the server to KSP as a directive that KSP carries out with stock's own editor actions; which of them is lit is KSP's visual state, read by the UI from Dragonglass. Stock's Ctrl-Z and Ctrl-Y stay patched into `Undo` and `Redo`, and its Save and New, should anything call them, into `SaveCraft` and `NewCraft`; stock's craft browser is never opened. Stock `.craft` files are not read.
  - A file can be deleted and renamed (`DeleteCraftFile`, `RenameCraftFile`, topic channel). A rename writes the file again under the new name (its name is inside it) with the time it was first written, refuses to replace another, and does not rename the open craft.
  - The list says of each file: parts, stages, dry mass, loaded mass (dry plus the starting amounts), description, and when it was saved (the file's modification time; the core reads no clock).
  - **The craft's name and description** are the document's. Stock's two text fields are reported with every structure report; Nova's UI sets them with `RenameCraft` and `SetCraftDescription`, and the client is told with `SetCraftInfo`, which touches nothing but those two fields (unlike `SetEditorCraft`, it cannot undo an assembly the server has not heard of yet). Neither is a step of history.
  - **Unsaved.** The server keeps the craft as it was last saved to or opened from a file (the craft without loose parts, its name, its description, and which file) and serves `EditorCraft.unsaved`: the craft has parts and is not that. Undoing back to the saved craft clears it; deleting that file sets it; a new craft, a new game and a loaded game start with nothing saved; a revert to the editor keeps what was saved, since files are not rewound. It is of the session, like the history: not in a save.
  - A save has one list of crafts, whichever building made them (`design/editor.md` EDIT-61). A file carries a picture of the craft (EDIT-21), rendered by KSP (`ShipConstruction.CaptureThumbnail`) and sent by the client with `SaveCraft`.
- **A copy starts as its source is configured** (proposed to the owner): a part stock makes as a copy of another (Alt-click on a part, a symmetry counterpart) is reported with `copy_of`, and the server gives it its source's configuration and its source's place in the staging order instead of the defaults. A report in which two parts claim one id is read the same way: the later one is the copy.

## 10. What the KSP mod keeps, replaces and drops

**Keeps from stock:** rendering (vessels placed from the server's stream, D31), orbit and patch rendering in map view (fed by the server), the bodies' surfaces as the source of the ground's shape (D33), the part loader and prefabs, editor assembly, map view and cameras, and the tracking station: its list, filters, map, selection and its Fly, Recover and Terminate buttons work on ghost vessels and are not replaced (owner's decision, 2026-12-10). Nova draws nothing over it. The mod tells the UI which vessel is hovered (map icon or list row, with a screen rectangle taken once when the hover starts) and which is selected, by the server's id (the Dragonglass topic `NovaVesselPointer`), for a layer over it (a design issue).

**Replaces:** rigid-body physics, joints, collisions and contact forces, gravity and aerodynamics (the server's, D3, D27, D28, D30; stock's drag cubes and lifting surfaces give way to the server's aerodynamic model, §5.8), the game clock and warp (D30), all behaviour modules (with presentation-only modules), staging data, action groups, crew management, R&D and career scenarios, save and load UI.

**Drops from the old mod:** `Nova.Core` as the runtime engine (it becomes the porting reference), the in-KSP solvers and OR-Tools, the always-loaded patches (`FlightGlobals` persistence, `Vessel.Update` / `LateUpdate` replacements), hand-rolled save builders and loaders, in-place quickload state patching, and the five separate vessel builders.

## 11. Testing

- **Server tests** drive `nova-server` through the protocol with a scripted client. Most behaviour is tested here with no KSP. The definitions it runs on are fixtures: parts of its own compiled into the server, and an install shaped like stock's with the shipped definitions (`data/`) and the extracted attach nodes.
- **Config parser tests** read every `.cfg` of a real install where one is present.
- **Scripted flights without KSP.** The physics is the server's, so a whole mission (launch from a synthetic pad, staging, burns, a break, a crash, coast, SOI change) runs against the real server with no KSP. The scripted client stands in for KSP as a viewer: it speaks the real-time channel (snapshots down, tick-tagged input up) and the control channel, answers the server's requests for ground with synthetic quads in the same lattice, and runs the client's prediction in Rust so its accuracy can be measured. This is where flight-level behaviour is tested by default; KSP-in-the-loop tests are reserved for what only KSP can show.
- **Solver tests** are invariant-based; see `solver-spec.md`.
- **Adapter tests** run KSP headless through `tools/ksp-harness` and assert on materialise, reconcile, structure directives, the placement of puppets against the server's state and the ground the client sends, and on the world beyond one flight: ghosts, the tracking station, warp, SOI changes, physics range. Vessels are put where a test needs them by the server's development placement command (`DevPlace`), from the scripted client and from the harness alike.
- **UI tests** run the UI against the server in a browser.

## 12. Order of work

The order the server and client are built in is a plan, kept in [`roadmap.md`](roadmap.md).

## 13. Open questions

1. **Ghost vessel representation.** *Answered: stock vessels that are never loaded, with one part entry* (D12, §7).
2. **Minimal stock `Game`.** *Answered.* One `Game` built in memory for each scene entry: sandbox parameters, stock's default scenario modules, and a flight state holding only the vessels to materialise. Three hooks keep stock from needing a file: saving is a no-op, `Game.Updated` is a no-op, and the load the space centre, tracking station and editor do on entry is answered with that `Game`.
3. **Frame exchange.** *Answered: there is none.* The server ticks and owns the motion (D30); KSP draws snapshots and sends input (§5.1, §5.11). Structure changes are the server's and travel as directives (§5.5).
4. **Atmospheric and landed background vessels.** A landed vessel is held on the surface, turning with its body. A vessel left flying is put on the Kepler orbit of its last state (provisional): the server's aerodynamics (D27, D28) does not act on it on rails, and it is destroyed when that orbit reaches the body's radius (terrain is unknown to the server). Stock destroys a vessel on rails below about 1 kPa; whether Nova should do that, apply its aerodynamics on rails, or refuse to leave such a vessel is undecided.
5. **Bodies, and where part data ends up.** Parts are defined in Nova's files and read by the server (D20). Each body's atmosphere is too (D29: *decided*). The rest of a body is not: stock's are baked into game assets, so the client reports the body table and the launch site at start, and the server runs on a fixture until it does. The owner's direction is that the server is the authority on the bodies; carrying that out is a plan of its own.
   - What a Nova-owned body definition still needs, per body: parent and orbital elements, gravitational parameter, radius, sphere of influence, rotation (period, initial angle, tidal lock), the terrain (which stock computes from PQS data the server cannot read, so KSP sends the ground near the server's vessels until the server generates planets, D33), and the launch sites themselves. With that the server could check KSP's bodies as it checks parts.
   - Planet packs replace or add bodies inside KSP at start (Kopernicus builds them from its own configs). The report already follows whatever KSP ends up with; a server-side definition would have to read those configs too, or keep taking the table from KSP. Terrain is the hard part either way. Under D29 a planet pack's body has air in Nova only once it has a body file.
   - *Deferred:* the server as the source of part data *for KSP* (telling it which parts to load, or streaming part data to it lazily). KSP compiles every part prefab at boot from the files it finds; nothing is designed for changing that.
   - Whether a definition file that is wrong should refuse every game (provisionally) or only put that part out of use.
   - Whether the per-file consistency check between what KSP loaded and what the server read is made before release.
6. **Skipping at high warp.** *Answered* (§6): trajectories are worked out ahead and evaluated, never stepped; background resource simulations lag by a bounded span and catch up in one advance, which is what lets whole cycles be skipped.
7. **Eclipses by the other bodies of the system** (D9): a planet's moons, and for a vessel about a moon its planet and that planet's other moons. Not periodic, so they do not fit the day/night schedule; they would be one-off events found within each sunlight window.
8. **What Recover is worth**, once there is career state.
9. **A break-up straight after a switch.** Leaving the flight scene in the same second as stock's vessel-switch animation can log a stock `NullReferenceException` (a UI tween on a destroyed object). Proposed: a short hold before a server-driven scene change.
10. **Critical events in the background, and running ahead** (proposed 2026-12-10; saved, not decided). Under §6 nothing in a vessel's resources limits warp: the server's warp limit follows only trajectory events of materialised vessels, and above 50x a background group may lag by a second of real time (28 hours at 100,000x), so a life-support failure would be noticed that late. Rules the owner has stated for any lagging: a group may lag only while no UI is subscribed to it and nothing else is changing it (either pulls it to the clock), and an event that should stop warp must not be passed.
    - *Proposal: a proven horizon.* Background groups live on the workers (the step after D26) and are simulated *ahead* of the clock. A group simulated to a time with no critical event is safe until then; the clock may advance only to the earliest such horizon over all groups, and a critical event that a worker finds becomes a warp limit at its time before the clock arrives, like an SOI change. Touching a group discards its run-ahead from that instant. Workers that cannot stay ahead throttle warp: §6's backpressure with the sign turned. Nothing is ever undone.
    - *What it reverses.* §6 "Not simulating ahead". That objection (state anchored in the future cannot be shown, saved or materialised at KSP's UT) is met by keeping each group's segments between the clock and its horizon, so its state at the clock can be read off. The hard part is a time inside a cycle skip, which is one event over many periods: re-simulate the part period from the nearest period boundary.
    - *The alternative considered: bounded lag and rollback.* Let groups lag by a bounded span of real time and, when one reports a failure in the past, roll back to it. Not preferred: KSP's clock, every other group that has passed that time, and whatever the player did since would all have to rewind.
    - *Undecided:* which events are critical (first thoughts: life support on a crewed vessel reaching a hazard level; a crewed or probe-controlled vessel losing all power; anything else is a notice without a stop).
