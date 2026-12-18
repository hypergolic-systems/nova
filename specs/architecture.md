# Nova architecture: simulator server, KSP client

Status: **draft for review**. Decisions marked *Decided* were agreed in the architecture review; everything else is a proposal. Open questions are collected at the end.

The solver is specified separately in [`solver-spec.md`](solver-spec.md), and the UI's channel in [`topic-protocol.md`](topic-protocol.md).

## 1. Summary

Nova becomes two programs:

- **`nova-server`** — a standalone Rust process that owns the game world: every vessel, resources, component state, comms, science, crew, career state, trajectories of vessels on rails, and all saves and craft files.
- **The KSP mod** — a client. It renders, runs rigid-body physics for nearby vessels, captures player input, and hosts the stock editor's assembly tools. It holds no gameplay state.

The UI (Dragonglass + Svelte) talks to the server directly for telemetry and player operations.

```
                 topics + ops (WebSocket)
      UI  <------------------------------------+
   (CEF/Svelte)                                |
                                               v
   KSP mod  <----- control channel ------> nova-server
   (client)     (loopback TCP, protobuf)   (Rust: world, solvers,
     |                                      comms, science, saves)
     v
   Unity: rendering, rigid bodies,
   contact forces, the server's aerodynamic model
   evaluated, input, editor assembly
```

## 2. Decisions

| # | Decision | Status |
|---|---|---|
| D1 | The simulator is a separate process; KSP is a client of it. | Decided |
| D2 | The simulator is written in Rust, building on `server/nova-sim` from the `rust-simulator` branch. | Decided |
| D3 | KSP owns rigid-body physics for vessels in the physics bubble. This is hardcoded; the protocol does not model physics authority. (Longeron is out of scope.) | Decided |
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
| D16 | While a vessel is off rails, KSP's own recomputed orbit is suppressed in favour of the server's, which is derived in f64 from the reported state vectors. | Decided |
| D19 | A vessel's structure is changed by whoever decides the change, and the result travels with it. What the server decides (staging, later undocking and action groups) goes to the client as a directive carrying the resulting vessels; what physics decides (breakage, destruction) comes from the client as events naming the resulting part sets. Neither side works out the other's result (§5.5). | Decided |
| D20 | What a part is to the simulation is defined in Nova's own files, in Nova's own format (TOML), each naming the KSP part it is for: Nova's parts, stock's and third parties' alike. The server reads them. KSP sends no simulation data; it reports what only it has: which parts it loaded, their attach nodes, the bodies and launch sites (§5.6). There is no ModuleManager, and nothing of Nova's is written into KSP's `PART` configs. | Decided |
| D21 | The server chooses the active vessel, always: when the player asks to switch, and when the active vessel ends. KSP follows and never keeps a choice of its own. Wreckage that cannot be controlled is never flown: with nothing controllable left nearby the server ends the flight (§5.7). | Decided (revised 2026-12-10) |
| D22 | Which vessels are materialised is the server's decision, by distance from the active vessel; a change is a new desired world (§7). | Proposed |
| D23 | SAS, its modes and actuator allocation are the server's; KSP reports input, kinematics and actuator poses, applies the settings it is sent, and integrates. The server shares every turn and translation asked of a vessel among its gimbals, reaction wheels and RCS thrusters (`design/control.md`), predicts each vessel's rotation to the step its answer will be applied in, and accounts for what KSP says it applied (§5.1). | Decided (revised 2026-12-16) |
| D24 | ModuleManager may be installed, for loading other mods. Nova does not use it for its own data (D20 stands). | Decided (2026-12-10) |
| D25 | The unit of resource simulation is the **resource group**: the vessels joined by logistics links (anything that carries a resource from one vessel to another). A group is one solver problem, one simulation, one clock. It is not the physics bubble: being near each other does not couple resources. A group with any vessel materialised or watched by a UI is advanced every frame, as a whole (§6). | Decided (2026-12-10) |
| D26 | Resource groups are advanced in parallel on a fixed pool of worker threads, one per physical core, by fork-join: the main thread hands out groups, waits, and merges the results in group-id order. The simulations stay owned by the main thread, and the result is the same, bit for bit, on any number of threads. The core remains a deterministic function of its inputs (§6). | Decided (2026-12-10) |
| D27 | The server computes every force a part makes or feels; KSP adds the contact forces and integrates. Thrust, gimbal, RCS and reaction-wheel torque, gravity, drag, lift and heating are the server's, from its models. Collisions, the ground and the joints between parts are KSP's, and KSP's rigid-body physics integrates the sum (D3 stands). A force that changes sharply with the state (aerodynamic forces at speed, gravity with position) may be sent as a value and its rate of change with attitude or velocity, evaluated by KSP at the state it actually has, as KSP evaluates the server's mass ramps at its own UT. Actuator forces are plain values, computed for the state the server predicts for the step they are applied in. | Decided (2026-12-16) |
| D28 | Under D27, the server works out each vessel's aerodynamics: from its parts' shapes (KSP's models, assembled as KSP reports) and the figures in Nova's definitions, it builds the vessel's aerodynamic model whenever the vessel's shape changes. KSP evaluates that model each physics frame at the state each part has (D27's allowance for a force that changes sharply with the state) and applies the forces it gives, in the air the server gives each body (D29); stock's drag and lift are off. No aerodynamics mod is a dependency (§5.8, `design/aero.md`). | Decided (2026-12-16) |
| D29 | The server owns each body's atmosphere: pressure and temperature against altitude, the atmosphere's depth, the gas's molar mass and ratio of specific heats are Nova's data, one file per body in Nova's own format, stock's transcribed from the game. KSP reports none of it. The server sends the air to its clients, and KSP's aerodynamic forces are evaluated in it, not in KSP's own atmosphere (§5.8). The owner's direction is that the server becomes the authority on the bodies as a whole; the rest of a body (§13 item 5) is a plan of its own. | Decided (2026-12-16) |

## 3. Ownership

| State | Owner | Notes |
|---|---|---|
| Resources, component state, hysteresis, thermal state | Server | |
| Comms network, science, archive | Server | World-level; no longer tied to the flight scene. |
| Crew roster, career state, game clock history | Server | KSP holds a mirror where stock needs one (portraits, EVA). |
| Vessel structure (part tree, attachments, staging, configuration) | Server | The server changes it itself when it decides to (staging a decoupler) and tells the client the result; breakage and destruction arrive as client events with explicit results (D19, §5.5); the editor reports assembly. |
| Part and resource definitions (dry mass, command, tanks, batteries, electrical devices, engines, decouplers) | Server | Nova's definition files (D20, §5.6). KSP's `PART` config has the model and rendering, and the title. |
| Attach nodes | KSP | From the compiled prefabs, per variant; reported at start. With no KSP the server uses nodes extracted from one earlier (§5.6). |
| The active vessel | Server | Chosen by rule when the active vessel ends; a switch the player asks for is a command the server grants (D21, §5.7). |
| Celestial bodies, launch sites | KSP | Stock's are baked into game assets, not config files; the client reports them at start. Their atmospheres are the server's (D29). Whether Nova owns the rest of a body's definition is open (§13 item 5). |
| Each body's atmosphere | Server | Nova's data, one file per body (D29); sent to the client, which evaluates it for the aerodynamic forces (§5.8). |
| Craft definitions | Server | The document open in the editor (§9). Fixture crafts remain for tests and development. |
| Trajectory of every vessel on rails, including SOI crossings | Server | Patched conics in f64, worked out ahead of the clock. Applies to bubble vessels on rails too: the client sets their orbit from the server (`SetOrbit`), and stock's own change of body is switched off for them. |
| Which vessels are materialised | Server | By distance from the active vessel (D22, §7). |
| Flight plan: maneuver nodes and predicted patches | Server | KSP's map view renders orbits supplied by the server. |
| Position, velocity, attitude, joints of a vessel in the bubble | KSP | Reported to the server each frame in summary, and in full for saves. |
| Attitude control: SAS, its mode and hold attitude, the RCS switch, the control point, sharing work among actuators | Server | Run each frame from the kinematics and actuator poses KSP reports (D23, §5.1; `design/control.md`). Switched by topic operations and by KSP's keys as commands; saved per vessel. |
| Forces a part makes or feels: thrust, gimbal deflection, RCS nozzle thrust, reaction-wheel torque, gravity, drag, lift, heating | Server | Sent per part; KSP applies them as they are and integrates (D27). Drag and lift are sent as the vessel's aerodynamic model, below. |
| A vessel's aerodynamic model (its shape as the air meets it, its coefficients) | Server | Built from the parts' shapes and their definitions when the shape changes; sent to the client, which evaluates it each physics frame and applies the forces it gives (D28, §5.8). |
| Contact forces, collisions, breakage | KSP | Outcomes reach the server as events. |
| Player input (stick, translation, throttle) | KSP | Read before fly-by-wire and sent each frame; stock's SAS is switched off. The SAS and RCS switches are commands to the server. |
| Player operations from the UI (toggles, loadouts) | Server | Sent by the UI directly; never routed through KSP. |
| Universal time while a player is in a scene | KSP | KSP is the time master; the server follows. See §6. |
| Save files (`.nvs`) and craft files (`.nvc`) | Server | |

**Rule for part modules:** a module renders from current server state and never from transitions. A solar panel is shown extended because the server says it is extended. This is what makes part-tree reuse safe (§7) and is the test for whether logic belongs in the client: if it would be wrong after a reused tree receives its next state frame, it belongs on the server.

## 4. Processes and channels

**Lifecycle.** The Nova mod starts `nova-server` as a child process at game start and stops it at exit.

- The server binds two loopback ports of its own choosing and announces them, with a random token both channels require, as one JSON line on standard output: `{"nova_server":{"control":"127.0.0.1:41873","topics":"ws://127.0.0.1:38211/topics","token":"…","log":"…","build":"…"}}`. That line is the only thing it writes there.
- The parent starts it with a pipe on standard input and keeps the pipe open. End of file on it means the parent has died, and the server exits. It also exits on `Goodbye`, on SIGTERM or SIGINT, and when the control connection has been gone for longer than a linger time.
- On connect the two exchange `Hello` and `Welcome` carrying the protocol version and build id; a mismatch is a `Reject`, shown to the player as a hard error. There is one control client at a time.
- If the server dies, the client pauses the game and reports it; recovery is restart and load, never silent continuation. If the client's connection drops, the world is kept and the clock held.

`nova-server --dev` runs standalone for development: fixed ports (47600 and 47601), no token, and it does not exit on its own.

**Control channel (KSP ↔ server).** TCP on 127.0.0.1 (not a Unix-domain socket: Unity's Mono has plain sockets on every platform KSP runs on). Each message is a 4-byte little-endian length followed by that many bytes of protobuf (protobuf-net's `PrefixStyle.Fixed32`); a length above 16 MiB closes the connection. It carries the per-frame exchange, events, lifecycle commands and reconcile directives. [`proto/nova_control.proto`](../proto/nova_control.proto) is the normative definition; §5 is a summary of it.

**Topic channel (UI ↔ server).** WebSocket carrying protobuf, generated for Rust and TypeScript from one schema ([`proto/nova_topics.proto`](../proto/nova_topics.proto), D17) and specified in [`topic-protocol.md`](topic-protocol.md). Topics are cut per vessel subsystem (all tanks on a vessel is one topic), not per part. Operations from the UI go to the server on this channel, including game-level ones: quicksave, load, revert, switch vessel.

**Debug channel (development tool ↔ server).** Development only: the server listens for it only when development commands are on (`--dev`, `--dev-commands`), and announces it as `"debug"` beside the other two, in the announcement and in `<data dir>/server.json`. TCP with the control channel's framing, carrying [`proto/nova_debug.proto`](../proto/nova_debug.proto), which is its normative definition; `tools/nova-dbg` speaks it. Any number of peers, none of which keeps the server alive. It looks into the server (read-only), sends control-channel commands as KSP would (not KSP's own reports), drives the clock when no KSP is attached, and reaches into the attached KSP through the control channel: C# evaluated in the game (`DevEval`) and screenshots (`DevScreenshot`), relayed by the network layer outside the core. Nothing on it is part of the game.

**Subscriptions.** The UI subscribes to the topics it is displaying; the server sends nothing for topics with no subscriber and never sends whole-world snapshots.

**Event-driven frames.** The simulation's state is already "value, rate, time of last change" (§6 of the solver spec), so that is what goes on the wire:

- A quantity that evolves between events is sent as its value, its rate, the UT they apply from, and its bounds. The server sends a new frame only when the rate changes, which is when the solver produces a new result. The UI computes the current value from its own clock.
- State following a local trajectory (thermal approach, slew, decay) is sent as the trajectory's parameters, on the same basis.
- The clock itself is a topic: UT, warp rate, and the wall-clock instant they apply from. It is sent on change, and the UI extrapolates UT.
- Quantities driven by the player frame to frame (throttle, attitude demand, live thrust) are the exception. They are sent at a capped rate while they are changing and not at all while they are steady.

A vessel with nothing happening therefore produces no traffic, however many parts it has. This replaces the old mod's behaviour of every part emitting three topics at 10 Hz (issue #19).

## 5. Protocol

A summary. [`proto/nova_control.proto`](../proto/nova_control.proto) is the normative definition, with field-level detail and the choices it had to make.

### 5.1 Per-frame exchange (flight)

Each physics frame the client sends one `FrameInput` and applies the most recent `FrameOutput` it has received. The exchange does not block the frame: outputs lag inputs by at most one frame (20 ms).

`FrameInput`:
- a sequence number, and the **epoch** of the timeline the client is on (below);
- universal time, the warp rate being attempted, and whether the game is paused;
- for each vessel in the bubble: kinematic state, situation, static pressure, and whether it is packed;
- controls for the active vessel: throttle, and pitch, yaw, roll and translation, each -1 to 1 in the control point's axes, read from stock's input before fly-by-wire and without trim;
- for each vessel in the bubble, the pose of every part that carries an actuator (engine, RCS, reaction wheel) and of its control point, in the root part's axes, as flexed now: the server's lever arms and thrust lines;
- `applied`: the sequence number of the `FrameOutput` whose settings the client applied during the physics step this frame ends;
- events since the last frame (§5.2), applied after the world has advanced to the frame's UT;
- snapshots asked for by `SnapshotRequest` (§8).

`FrameOutput`:
- the sequence number it answers, the epoch, and the UT the server has simulated through;
- per part, only where it changed since the last output: mass as a ramp in UT, thrust fraction and thrust, gimbal deflection, RCS nozzle throttles and reaction-wheel torque. A vessel is restated in full after a reconcile, a split or a dock. A steady burn sends nothing;
- per vessel, when they change: the SAS and RCS switches and the control point, so KSP shows the switches and controls from that part;
- one result per event, in order.

**Attitude (D23, D27).** For each vessel it controls (`design/control.md` CTL-1 to CTL-3) the server runs SAS and shares the demand among the vessel's gimbals, wheels and RCS nozzles in the same frame, and sends each actuator's setting. Gimbal deflection is in the gimbal transform's axes, RCS throttles one per nozzle in the order KSP reported the nozzles (`ReportPartGeometry`), wheel torque about the vessel's axes; KSP applies them as they are and computes nothing.

- **Prediction.** KSP applies an answer in the first physics step after it arrives, which may be one step or several after the frame it answers (on load, in physics warp, on a remote server). From the frame's kinematics, the answers still in flight (those sent after `applied`) and the vessel's mass properties (masses from the simulation, inertia from the reported poses and the other parts' rest poses), the server steps the vessel's rotation forward to the step the new answer will be applied in, and computes for that state. The delay is learned from `applied`. The prediction steps every force and torque the server computes (D27: thrust, actuators, gravity, aerodynamics); only contact torques (the ground, collisions, joints) are not predicted, and SAS takes them out as disturbances.
- **Booking.** Before advancing the world to a frame's UT, the server sets each RCS part's and each wheel's demand for the step just ended from the answer the frame says was applied, from the previous frame's UT. Propellant and charge are drawn in the resource simulation for what was applied, over the step it was applied in, whatever the delay; never as a debit outside the solver. A tank or wheel store that runs dry within a step gives what it has, and the next answer drops the actuators it no longer supplies. Answers in flight are forgotten when a vessel's structure changes and on a new epoch; a vessel on rails is applied nothing.

**Epoch.** Every load, quickload, revert and new game puts the server's world on a new timeline with a new epoch, carried by `Reconcile` (and by the topic channel's clock). A `FrameInput` from an earlier epoch was in flight when the world was replaced: it is answered with an empty output marked `stale` and otherwise ignored. This is what makes a non-blocking exchange safe across a load.

Consistency: the server computes propellant consumption from the activity it reports, and the client applies thrust from that same activity, so mass and impulse agree. The lag delays a flameout by one frame; it does not create or destroy propellant. For attitude actuators the same holds through `applied`: the impulse KSP applied is the impulse the server burned propellant for.

### 5.2 Events (client → server)

Carried in `FrameInput`. Each is answered in the `FrameOutput` with a status and the identity (id, structure hash, root part, parts) of every vessel that now exists in place of the one named.

- `PartDestroyed(vessel, part)` — a part with nothing attached beyond it no longer exists. Destroying a vessel's last part ends the vessel. A part that still has parts on it is refused: the client says where those went first.
- `VesselSplit(vessel, part sets)` — a joint broke. Each set is a new vessel; the server mints its id. The vessel's root stays with it.
- `VesselsDocked(vessel a, port, vessel b, port)` — the server merges `b` into `a`.
- `OnRails(vessel, kinematics, state vector of the centre of mass)` — trajectory handoff to the server (time warp, a vessel out of stock's unpacking range). In flight the server derives the orbit in f64 and answers with `SetOrbit`, which the client gives KSP; on the ground it holds the vessel where it stands, turning with the body.
- `OffRails(vessel)` — KSP resumes ownership of kinematics, from where the server's orbit had the vessel. While off rails the client reports state vectors and the server derives the osculating orbit for display (shown at most once a second while it changes). KSP's own recomputed orbit for a vessel under physics is suppressed in favour of the server's (D16).
- `SituationChanged(vessel, situation)` — landed, splashed, flying and so on.
- `VesselDestroyed(vessel)` — the whole vessel is gone (a crash).
- Crew: `CrewEva`, `CrewBoard`, `CrewTransfer`.

### 5.3 Commands (client → server)

Each is answered by exactly one result, in order.

Game: `NewGame`, `LoadGame(name)`, `Quicksave`, `Quickload`, `SaveAs(name)`, and `RequestScene(scene)`: the player asked to change scene, and the server grants it with `EnterScene` and `Reconcile`.

Flight: `Launch(craft, site, crew)` (crew seat by seat; none: the server's suggestion, `design/crew.md` CREW-14), `RevertToLaunch`, `RevertToEditor`, `Recover(vessel)`, `Terminate(vessel)`, `SwitchTo(vessel)`, `Stage`, `ToggleSas(vessel)`, `ToggleRcs(vessel)` (stock's SAS and RCS keys, patched into commands as the editor's undo keys are).

- `Recover`: the vessel must be standing (landed, splashed, on its launch site) on the body the launch sites are on; it is removed, and the answer says what came back (parts, dry mass, each resource). What it is worth is open (§13 item 8). Anything else is refused. `Terminate` removes any vessel.

Development and tests: `DevPlace(craft, orbit or place on a surface)` puts a new vessel straight onto rails. Refused unless the server runs with `--dev`, `--dev-commands` or `NOVA_DEV_COMMANDS=1`.

Start-up: `ReportInstall(parts with their attach nodes, bodies, launch sites)`, once, at the first main menu (§5.6).

Editor (§9): `StructureChanged(everything the editor holds)`, answered with the id of every part reported; `NewCraft`, `OpenCraft(name)`, `SaveCraft(name)`, `ListCrafts`, `Undo`, `Redo`. `Launch` with no craft name launches the open document.

### 5.4 Directives (server → client)

- `Reconcile(epoch, ut, desired world)` — see §7. When the epoch differs from the client's, the client sets KSP's UT from it.
- `EnterScene(scene)` — after a load or revert, and when a requested scene change is granted.
- `SnapshotRequest(id)` — see §8. It carries no UT: KSP is the time master, so the state wanted can only be that of a frame not yet sent. The client attaches the snapshot to its next `FrameInput`.
- `SetOrbit(vessel, orbit)` — for a vessel the client holds, on rails in the bubble or a ghost, whenever its orbit changes (rails handoff, SOI crossing). The client replaces KSP's orbit for it, body included.
- `Separate(id, vessel, part, impulse, resulting vessels)` — the server has separated a vessel at the joint above `part` (§5.5). `part` is the root of the piece that leaves: the decoupler itself, or, where the decoupler's explosive node faces away from the root, the part attached there. The client breaks the joint, applies the impulse and gives the KSP vessels the identities listed.
- `SetActiveVessel(vessel)` — the vessel the player flies has changed (§5.7).
- `WarpLimit(ut, reason, max_rate)` — `ut`: the next event on the trajectory of a materialised vessel (SOI crossing, atmosphere entry, impact), which the client passes at no more than 50x; `max_rate`: the highest rate the server can keep up with, sent when background simulations fall behind and cleared when they have caught up (§6).
- `SetEditorCraft(craft)` — what stock's editor is to hold (§9): sent as the editor is entered and after a new craft, an opened file, an undo or a redo.
- `Notice(text)` — something the player is told now (the flight ended and why; which vessel is flown after a break-up; a background vessel crashed). Shown on screen and logged.

### 5.5 Who changes a vessel's structure

One rule, in two directions (D19):

- **Server-decided changes flow server → client as directives with their results.** When the server stages a decoupler it splits its own world in that step: the new vessel exists, with its id, parts, structure hash and its own resource simulation, before anything is sent. `Separate` carries those identities. The client carries it out and does not report it back. Undocking, action groups and editor-defined sequences use the same directive.
- **Physics-decided changes flow client → server as events with explicit results.** The client compares each server vessel's part set with where those parts are in KSP, and reports what differs: a split names every new vessel's parts; a destroyed part is reported once nothing hangs from it. The server applies what it is told and works nothing out. In particular nothing inherits a vessel's identity: a vessel is its root part, and when KSP destroys a root (making a vessel of each part that was on it) every survivor is reported as a new vessel and the old id ends.

The window. A directive takes a frame or more to be carried out (longer if KSP is paused), and frames already in flight describe the vessel as it was.

- Each `FrameInput` says which directive the client had carried out when it sent it (`separations_applied`). Until that reaches a directive's id the server keeps the new vessel where it rigidly is: at its root part's rest pose relative to the old vessel's reported position and attitude, moving with it.
- A save in the window is a save of the server's world: two vessels, held so. It does not wait, and the ejection impulse is lost: loading it gives two vessels at rest against each other. *Accepted.*
- A structure event about a vessel the server has since separated is answered `SUPERSEDED` and changes nothing. The client, once it has taken the directive's identities, reports again whatever KSP holds that differs from them.
- If the joint is already gone when the directive arrives (physics broke it, or destroyed the part, in that frame), the client takes the identities all the same and the difference arrives as events. The server's world never waits on KSP being able to do something.
- A directive belongs to its timeline: a load or revert drops it on both sides. A desired world names the last directive it includes, so the two are applied in the order they were sent.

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
| Which parts are simulated; dry mass; command; tanks, battery, loads, generators, engine, fuel cell, decoupler; aerodynamic figures (a wing's planform, a canopy, a part's strength); resource densities and boil-off | Nova's definition files |
| Model, textures, colliders, effects | KSP's `PART` config; the server reads only the model's meshes and colliders, for a part's shape (below) |
| A part's outer shape (per variant, and per state where the part changes shape) | The meshes of KSP's model files, read by the server; which meshes and where they sit, KSP's report; before one, the `PART` config's `MODEL` nodes |
| Temperature limits, conduction constants | KSP's report, from the compiled prefabs; the server's heating reads them (D27) |
| A part's title | KSP's `PART` config, read by the server (through stock's localisation dictionary) |
| That a part exists | KSP's report of what it loaded; before one, the `PART` configs the server read |
| Attach nodes (id, position, orientation, size; per variant where a variant moves them) | KSP's report, from the compiled prefabs; before one, the extracted file |
| A part's bounding box (per variant) | KSP's report, from the prefab's renderers |
| Where a part's actuators are and which way they point (RCS nozzles, thrust transforms, the gimbal's pivot and axes, a command part's control direction; per variant where a variant moves them) | KSP's report (`ReportPartGeometry`), from the prefab's transforms; how strong they are is Nova's definition files |
| A procedural part's dimensions, and everything derived from them: its attach nodes, its body, its outer shape, its mass | The server: the definition's `[shape]` and the part's configuration in the craft document |
| Each body's atmosphere (pressure and temperature against altitude, depth, the gas) | Nova's definition files (`data/Bodies`), matched to KSP's bodies by name; a body with no file has no air |
| Bodies (all but their atmosphere), launch sites | KSP's report; before one, fixtures |

A `PART`'s `mass` is nobody's source: the server states every part's mass to KSP each time it changes, from the definition's dry mass and what the part holds.

**What KSP reports.** At the first main menu the client sends `ReportInstall`: the name of every part KSP loaded with its attach nodes, the bodies, the launch sites. Attach nodes cannot be had from config files alone (some are set from model transforms, some move with the part's variant), so KSP's part loader is the authority and the craft the server stacks are stacked from what it reports. The answer names the parts the server simulates, and the client takes stock behaviour off exactly those.

Nothing is compared byte for byte and nothing refuses a game because the two read different files. The one check: a definition naming a part KSP did not load is left out and reported as a *warning* naming the part and the file, in the answer and in both logs; games proceed. (Whether a hash of every config file is compared before release is open: §13 item 5.)

**With no KSP** (`--dev`, tests, UI work in a browser) the server has the definitions, the titles if it was given a GameData directory, and attach nodes from an *extracted* file: what a KSP reported, written out in the same TOML format and checked in for the stock parts the fixtures use. It is kept in step with what KSP reports.

A definition marked `stand_in = true` holds stock's numbers converted to Nova's units, not a Nova design.

**Procedural parts.** A definition with a `[shape]` table is a part whose shape the player sets (Nova's Payload part and Payload Adapter, `design/payloads.md`): it names a kind and the range and default of each dimension. The dimensions a craft gives the part are configuration, keyed by part id like any other (§9). Its geometry is the server's: from the kind and the dimensions it works out the attach nodes (which replace what KSP reported for that part), the body the payload checks measure against, its outer shape (§5.8), and the mass. KSP is sent the whole shape (`EditorPart.shape` in `SetEditorCraft`, `EditorShapes` after a change) and builds the part's mesh and colliders and places its nodes from it; it works out nothing of its own and holds no state. Origins are at the node, so a change of dimension never moves a node or another part. Neither part flies.

**Bounding boxes.** `ReportInstall` carries each part's bounding box in its own axes, and one per variant that changes it (`LoadedPart.bounds`, `VariantNodes.bounds`), for the payload's envelope check (`design/payloads.md` PAY-17).

### 5.7 The active vessel

Which vessel the player flies is the server's to say (D21). It is in every desired world (`Reconcile.active_vessel`), and between desired worlds it changes by `SetActiveVessel`: a directive of its own because a desired world restates every vessel, and one sent while a break-up is still being reported would be compared with a scene that does not yet have the pieces' ids. The directive is sent after the `FrameOutput` whose event results introduce the vessel it names.

- **The player asks.** Stock's ways of switching (the vessel-switch keys, the map view, the tracking station's "fly") do not switch: the client turns them into `SwitchTo`, and KSP follows when the server grants it. The UI's switch is the same command.
- **The active vessel ends** (its root part is destroyed; it is recovered or terminated). The server chooses, by this rule:
  1. a piece of *that break-up* that can be controlled (it has a command part): the most massive, then the lowest id. The break-up is the splits physics reported in the two seconds of UT before the vessel ended; what was staged or shed earlier in the flight is not a piece of it;
  2. otherwise the nearest materialised vessel that can be controlled and is stable (standing on the ground, or on an orbit clear of the surface and the atmosphere);
  3. otherwise nothing. Wreckage that cannot be controlled is never flown (KSP often throws it off at great speed, and there is nothing to do with it). The server ends the flight: a `Notice` saying why, then `EnterScene(TRACKING_STATION)` and its desired world, after the `FrameOutput` that answers the events. The wreckage stays in the world, on rails from where it was last reported.
- **KSP never keeps a choice of its own.** Every physics frame the client makes KSP's active vessel the server's. Stock's own pick of the next vessel after a crash is switched off.

Which vessels are pieces of which is known for the splits of the current timeline only; after a load the rule works from the vessels there are.

### 5.8 Aerodynamics

The server works out what a vessel's shape does to the air, and KSP applies it (D27, D28; the rules are `design/aero.md`). The design and its reasoning are in `docs/superpowers/specs/2026-12-16-aero-design.md`.

- **Shapes from KSP's models.** A part's shape is its model's meshes, which the server reads itself from KSP's `.mu` files in GameData, whole. Which meshes make the part and where each sits in it is KSP's to say, since ModuleManager, `MODEL` nodes, variants and animations decide it as KSP loads the part: for each simulated part, under each variant, and for a part that changes shape (a deployable, a cargo bay's doors, a fairing) in each of its states, KSP reports every active mesh and collider by its model file, its object and component in that file, and its placement in the part's axes. The server asks for this in `InstallCheck` and KSP answers with `ReportPartGeometry`, as for solar panels. A mesh with no file is sent as triangles, and so is any mesh the server asks for because it cannot read the file. The server chooses colliders or renderers per part by one rule. With no KSP the server assembles each part from its `PART` config as KSP would. A procedural part's shape is the server's, from its dimensions (§5.6).
- **The model is the server's.** Whenever a vessel's shape changes (`design/aero.md` AERO-4), the server builds the vessel's aerodynamic model: it voxelises the whole vessel from its parts' shapes and poses, finds what the air meets and what is shielded, takes the cross-sectional area along its length and the wetted area of each part, and from these and the wings' planforms in their definitions works out, for each part, its force and moment coefficients against Mach number, angle of attack and sideslip, with the point they act at. Building it is a deterministic function of the shape and the definitions, done on the worker pool, never per frame. The editor's aerodynamic figures (AERO-19) are the same model evaluated by the server.
- **Sent to KSP, evaluated there.** The model travels to the client in the directives that make or change a vessel (`Reconcile`, `Separate`) and in an aerodynamic directive of its own after any other change of shape. Each physics frame the client evaluates it in the flow at each part (velocity relative to the air; density, speed of sound and viscosity from the server's atmosphere at the part's altitude) with the control surfaces' deflections, and applies the forces at their points. Stock's drag and lift are off for simulated parts. Evaluating the model is the only aerodynamics in C#; the same evaluation in Rust serves the scripted client and the editor, and both are checked against shared cases.
- **Until a new model arrives.** A part a break-up has made part of a new vessel (D19) flies on the coefficients the model gave it alone in the airflow, which the model carries for every part, until the server's model of the new vessel arrives. A part moving between shapes (a panel unfolding) flies on its model's coefficients between its two shapes, by how far it has moved.
- **Heating is the server's** (D27, `design/aero.md` AERO-18): it follows from the same model's flow (the shape the air meets, what is shielded, the Mach number) in the server's air, not from KSP's part-thermal model or KSP's atmosphere.
- **Loads break parts in KSP.** The client compares each part's aerodynamic load with its strength (from the model) and breaks the part when it passes it; the break-up is reported as any other is (§5.5).
- **The air.** Each body's atmosphere is the server's (D29): pressure and temperature against altitude, as curves of keys with tangents evaluated as KSP's are, the atmosphere's depth, and the gas's molar mass and ratio of specific heats, from which density and speed of sound follow by the ideal gas law. It varies with altitude only. The server sends every body's tables to the client when it connects and whenever the body table changes, and the client evaluates them at each part's altitude each physics frame, by the same arithmetic as the server, so a part's air is the one the editor's figures and the scripted client use. What else in KSP reads KSP's own atmosphere (effects, stock's readouts) keeps doing so; stock's curves are Nova's data, so the two differ only in KSP's day and latitude temperature offsets.

## 6. Time

KSP is the time master whenever the player is in a scene. The server advances the world to the UT in each `FrameInput`.

- **Trajectories are ahead of the clock.** A vessel on rails has its patches worked out in advance: where it is at a UT is evaluated from the patch that holds that UT, never stepped. A frame that moves the clock by a second and one that moves it by a year arrive at the same place, so KSP can warp at any rate and the server's orbits need no catching up. Sphere-of-influence changes and impacts that a frame passes are applied in that frame, at the instants they happened, and each is told to the client (`SetOrbit`; a new desired world when a vessel is gone).
- **Resource groups (D25).** Resources are simulated per *resource group*: the set of vessels joined by logistics links, meaning anything that carries a resource from one vessel to another (a power cable between two landed vessels, later). A group is one solver problem, one simulation and one clock, because a flow between two vessels makes their rates one problem. Vessels that are merely close are not a group: the physics bubble couples rigid bodies, not resources. Docked vessels are one vessel and need no link.
  - Simulations are kept by group id with a map from vessel to group; they are advanced, and fail, by group. A group's id is that of its lowest-numbered vessel (derived, not saved).
  - Linking two vessels merges two simulations into one, which is the rebuild docking does (a new problem, the surviving state carried over by a remap, stores put back on the segments the mirror holds); unlinking is the split. Open: what a link is in the world and in a save, the clock of a merged group when its parts had lagged by different amounts (both are brought to the world's UT first, as for any change), sunlight per vessel inside one simulation (one condition per member, each with its own schedule; cycle skipping then needs their periods to agree, which for two vessels on the same ground they do), and a failed solve stopping every member.
- **Groups in the bubble or watched** are simulated synchronously with the frame stream: a group with any vessel materialised, or any vessel a topic subscription is watching, is advanced every frame, as a whole.
- **Other groups may lag.** Each group has its own clock. At ordinary rates all are advanced every frame. Above 50x the unwatched background is advanced once a second of real time, each group in one span, so that the solver's cycle skipping covers whole orbits (KSP reports time a frame at a time; a span of one frame is too short to skip in). Anything that reads the whole world (a save, a desired world) first brings every simulation to the clock, and a change to a lagging vessel is made after its group has caught up. `simulated_through_ut` says where the slowest is.
- **Threads (D26).** Groups are independent problems, so they are advanced in parallel. The server keeps a fixed pool of worker threads, one per physical core (`--sim-threads`). Every advance of more than one group is a fork-join on the main thread: it gives each group that has events to process to a worker, waits for all of them, and merges what they report (which parts changed, a failure, an exhausted event budget) in group-id order.
  - *Nothing mutable is shared.* A task has exclusive use of its group's simulation and of its member vessels in the world, whose mirror it refreshes itself, and reads the body table. No group reads another group's vessels. Dropping a failed group, freezing its vessels and logging happen on the main thread during the merge.
  - *The result does not depend on the threads.* One worker or forty-two, in whatever order the tasks run, the stores, change sets, clocks, messages sent and saves are the same bytes; the serial path is the same code in a loop. This is an invariant, and it is what keeps the core a deterministic function of its inputs although it uses several threads. The sockets and the core themselves are one thread.
  - *Small jobs stay on the main thread.* A group with nothing due before the target time only has its clock moved, in place. Groups are handed out only when at least two have events and their estimated work (problem size times events expected) repays the hand-over, which costs 30 to 150 µs; so a frame that advances only the flown vessel starts no task.
  - *The solver handle crosses threads.* A simulation owns HiGHS instances. The wrapper makes a handle movable between threads but usable by one at a time (`Send`, not `Sync`), which is what a task borrowing one simulation needs. HiGHS's only per-thread state is its task scheduler, which an instance looks up at each run and does not keep; every handle runs with one HiGHS thread, so a solve stays on the worker it was given to. The argument holds for the pinned HiGHS version.
  - *What a fork-join does not give.* The main thread waits for the longest task. One group that takes eight seconds to catch up (the station of `solver-spec.md` §6.5 that cannot be cycle-skipped) holds the frame for eight seconds however many cores are idle; backpressure then slows the warp, as before.
  - *Considered and left out: workers owning the background.* Background groups would live on the workers and advance while the main thread goes on answering frames. It is left out because it changes what the core is. It would need: the mirror of a background vessel to be owned by its worker between hand-overs, so topics, saves and desired worlds could no longer read the world as plain data without a join or a snapshot; results to be applied at points fixed by the inputs (a UT, a frame number), not when a worker happens to finish, or the core stops being deterministic and the invariant above no longer holds; a way to interrupt a span in progress when the player changes or materialises a lagging vessel (the event budget, checked between events, could serve); the catch-up before a save to become a join; and `simulated_through_ut` and backpressure to be read from clocks the workers publish. Fork-join gets the cores used with none of that.
- **Not simulating ahead.** Running the background's resources *ahead* of KSP was the alternative. It was not taken: state anchored in the future cannot be shown, saved or materialised at KSP's UT without a rewind, and the player can leave warp at any frame. Lagging by a bounded span and catching up on demand has the same cost and no such state.
- **Backpressure.** When a simulation is more than three seconds of real time behind the clock at the current rate, the server sends `WarpLimit` with a `max_rate` and the client lowers the warp; it is lifted when the background is within a second and a half.
- **Events stock uses to limit warp.** The server announces the next event on a materialised vessel's trajectory with `WarpLimit`; the client steps warp down as it nears, as stock's warp-to does, and passes it at no more than 50x. The orbits are exact without this; it is so that the player sees the event.
- **Boil-off and cryocoolers** are the old design's (`InsulationTier.cs`, `TankVolume.cs`), in the solver's terms. A tank loses its resource's boil-off times its tier's passive share whatever happens, less what its cooler keeps. Each cooler stage is a consumer on the electrical bus: the share of the loss it can keep boils off into a vent unless the stage, powered, returns it to the tank. A cooler the vessel cannot power in full therefore returns less, and the loss moves from the tier's active share toward its passive share in proportion; its class when power is short is `design/power.md` POW-18. The cooler's heat goes to the thermal model: as in the old design, a saturated heat bus throttles the cooler as a power shortage does.
- **Sunlight** follows the rails: the shadow of the body orbited (a cylinder) for a closed orbit, the horizon for a vessel on the ground, with the Sun's direction moving as the body goes round the star. The day/night schedule is periodic within a window of five degrees of that motion and is worked out again for each window, as a function of the orbit and the UT alone, so a loaded world gets the schedule the saved one had. A vessel under physics is tested every frame from its reported position. Eclipses by the other bodies of the system are resolved (D9; how: §13 item 7). Terrain and the distance from the Sun (`design/power.md` POW-10) are not modelled.

## 7. Vessel lifecycle: reconcile

The client has two construction operations:

- **Materialise:** build parts, joints and placement for one vessel from a server-supplied definition and kinematic state.
- **Tear down:** destroy one vessel's KSP objects.

The server never asks for these directly. It sends the **desired world** for the client's current scene: the set of vessels that should be materialised, each with its id, structure hash and kinematic state. The client compares it with the live scene:

| Live versus desired | Action |
|---|---|
| Same id, same structure hash | Keep the part tree. Apply kinematic state. |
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
| Leaving flight | The desired world for KSC, tracking station and editor contains no materialised vessels; what was materialised goes on rails from where it was last reported. |

That last row removes the old mod's behaviour of keeping every vessel's part objects alive in every scene.

**Deferred:** reusing the unchanged portion of a vessel whose structure differs, and pooling part objects. Measure quickload on a large save first.

**Physics range (D22).** The server decides which vessels are materialised: the active vessel and those within 2.3 km of it; a materialised vessel stays until it is 2.5 km away (22.5 km while it flies in an atmosphere, where only KSP's physics knows its path). It is the server's decision, by the rule of §5.5 (the side that decides sends the result): the desired world is the server's, materialising needs the server's definition and state, and the server has every trajectory and the active vessel's state each frame. Each change is one `Reconcile`; on the same timeline the client leaves kept vessels exactly where KSP has them (their kinematics are KSP's) and only builds or tears down what changed. A vessel that leaves while under physics is put on rails from its last reported state. Stock's own loading and unloading by distance is switched off per vessel (its ranges), with no patch.

**Ghost vessels (D12, resolved).** Every vessel of the world that is not materialised is, in the flight scene and the tracking station, a stock `Vessel` that is never loaded: built from the `VESSEL` node stock saves for any vessel out of range, with the server's id, name, type, situation and orbit (or place on the ground), and one `PART` entry naming its root part. It has no part objects and no modules.

- *Why stock vessels.* Everything the player needs already works on an unloaded stock vessel with no patching: the tracking station's list and its filters, map icons and orbit lines, selection and focus, targeting, the Fly, Recover and Terminate buttons. Driving the displays directly would mean rebuilding each of those against private stock UI.
- *Why one part entry.* A vessel with no part at all also works in the tracking station and the map, but stock's progress tracking indexes a vessel's root part when its situation changes and throws for an empty one. One entry (data, never built) removes that; it costs nothing in objects.
- *What stock would do to a ghost by itself* is switched off: it is never loaded (its load range is zero; the server materialises it instead); stock does not change its body (the server's propagation does, `SetOrbit`) and does not destroy it in an atmosphere.
- *Patched conics on the map.* Stock draws a selected or active vessel's upcoming patches from its own solver, started from the orbit the server gave it. The two agree, so the server's patches are not pushed into stock's renderer; the UI gets them from the server (`VESSEL_ORBIT`).
- *What happens to a vessel in the background.* It follows its orbit. One that reaches the surface (the body's radius; the server has no terrain) is destroyed there and the player is told. Atmosphere entry is an event, not an end: whether the server's aerodynamics (D27) acts on a vessel on rails is open (§13 item 4).

**Identity.** The server mints vessel ids and part ids. The client writes them into KSP's own id fields (`Part.persistentId`, 32-bit; the vessel id) on the parts and vessels it creates, so KSP, Dragonglass, the server and the UI agree by construction (D18). A vessel KSP makes by itself (breakage) has an id of KSP's choosing until the server has answered the event; one the server makes (`Separate`) has the server's id from the frame it exists in.

**Structure changes in a live scene** do not go through reconcile. They follow §5.5, and leave the client holding the same structure hashes a `Reconcile` would carry, so a later quickload keeps the part trees.

**When a live reconcile is applied.** At the start of a physics frame, before stock computes any force, and never between a directive and a desired world sent after it. Kinematics are defined at the centre of mass (velocity) and the root part (position, attitude), with the motion stock keeps in its moving world frame taken off: one state at one time.

## 8. Saves

A save is server state plus a kinematic snapshot for bubble vessels, which only KSP has.

1. The player (or autosave) requests a save, from KSP or from the UI.
2. The server sends `SnapshotRequest(id)`.
3. The client attaches the snapshot to its next `FrameInput`: kinematic state for each bubble vessel, and per part where the vessel is not rigid, at that frame's UT.
4. The server writes the save atomically (temp file, then rename) and answers whoever asked.

With no KSP client connected, or outside flight, there is nothing to ask for and the save is immediate.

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

**Keeps from stock:** orbit and patch rendering in map view (fed by the server), rigid-body physics, joints, collisions and contact forces, and the integration of every force on a vessel (D27), the part loader and prefabs, editor assembly, map view and cameras, and the tracking station: its list, filters, map, selection and its Fly, Recover and Terminate buttons work on ghost vessels and are not replaced (owner's decision, 2026-12-10). Nova draws nothing over it. The mod tells the UI which vessel is hovered (map icon or list row, with a screen rectangle taken once when the hover starts) and which is selected, by the server's id (the Dragonglass topic `NovaVesselPointer`), for a layer over it (a design issue).

**Replaces:** gravity and aerodynamics (the server's forces, D27; stock's drag cubes and lifting surfaces give way to forces from the server's aerodynamic model, D28, §5.8), all behaviour modules (with presentation-only modules), staging data, action groups, crew management, R&D and career scenarios, save and load UI.

**Drops from the old mod:** `Nova.Core` as the runtime engine (it becomes the porting reference), the in-KSP solvers and OR-Tools, the always-loaded patches (`FlightGlobals` persistence, `Vessel.Update` / `LateUpdate` replacements), hand-rolled save builders and loaders, in-place quickload state patching, and the five separate vessel builders.

## 11. Testing

- **Server tests** drive `nova-server` through the protocol with a scripted client. Most behaviour is tested here with no KSP. The definitions it runs on are fixtures: parts of its own compiled into the server, and an install shaped like stock's with the shipped definitions (`data/`) and the extracted attach nodes.
- **Config parser tests** read every `.cfg` of a real install where one is present.
- **Scripted flights without KSP.** The scripted client includes a stand-in for KSP's physics role: it integrates each vessel as a point mass (or simple rigid body) under gravity, the thrust the server reports and the aerodynamic forces of the server's model in the reported atmosphere, with no collision, and sends the same per-frame state the KSP client would. A whole mission (launch, staging, burns, coast, SOI change) then runs in milliseconds against the real server. This is where flight-level behaviour is tested by default; KSP-in-the-loop tests are reserved for what only KSP can show.
- **Solver tests** are invariant-based; see `solver-spec.md`.
- **Adapter tests** run KSP headless through `tools/ksp-harness` and assert on materialise, reconcile, events and the frame exchange, and on the world beyond one flight: ghosts, the tracking station, warp, SOI changes, physics range. Vessels are put where a test needs them by the server's development placement command (`DevPlace`), from the scripted client and from the harness alike.
- **UI tests** run the UI against the server in a browser.

## 12. Order of work

The order the server and client are built in is a plan, kept in [`roadmap.md`](roadmap.md).

## 13. Open questions

1. **Ghost vessel representation.** *Answered: stock vessels that are never loaded, with one part entry* (D12, §7).
2. **Minimal stock `Game`.** *Answered.* One `Game` built in memory for each scene entry: sandbox parameters, stock's default scenario modules, and a flight state holding only the vessels to materialise. Three hooks keep stock from needing a file: saving is a no-op, `Game.Updated` is a no-op, and the load the space centre, tracking station and editor do on entry is answered with that `Game`.
3. **Frame exchange.** *Answered: no same-frame answer is needed.* Non-blocking with a frame or two of lag holds for staging: the server decides and sends the result, and the frames in between are covered by §5.5. A live reconcile is applied at the start of a physics frame; kinematics are exchanged at the centre of mass with stock's frame motion taken off (§7).
4. **Atmospheric and landed background vessels.** A landed vessel is held on the surface, turning with its body. A vessel left flying is put on the Kepler orbit of its last state (provisional): the server's aerodynamics (D27, D28) does not act on it on rails, and it is destroyed when that orbit reaches the body's radius (terrain is unknown to the server). Stock destroys a vessel on rails below about 1 kPa; whether Nova should do that, apply its aerodynamics on rails, or refuse to leave such a vessel is undecided.
5. **Bodies, and where part data ends up.** Parts are defined in Nova's files and read by the server (D20). Each body's atmosphere is too (D29: *decided*). The rest of a body is not: stock's are baked into game assets, so the client reports the body table and the launch site at start, and the server runs on a fixture until it does. The owner's direction is that the server is the authority on the bodies; carrying that out is a plan of its own.
   - What a Nova-owned body definition still needs, per body: parent and orbital elements, gravitational parameter, radius, sphere of influence, rotation (period, initial angle, tidal lock), terrain height for landed vessels and launch sites (which stock computes from PQS data the server cannot read), and the launch sites themselves. With that the server could check KSP's bodies as it checks parts.
   - Planet packs replace or add bodies inside KSP at start (Kopernicus builds them from its own configs). The report already follows whatever KSP ends up with; a server-side definition would have to read those configs too, or keep taking the table from KSP. Terrain is the hard part either way. Under D29 a planet pack's body has air in Nova only once it has a body file.
   - *Deferred:* the server as the source of part data *for KSP* (telling it which parts to load, or streaming part data to it lazily). KSP compiles every part prefab at boot from the files it finds; nothing is designed for changing that.
   - Whether a definition file that is wrong should refuse every game (provisionally) or only put that part out of use.
   - Whether the per-file consistency check between what KSP loaded and what the server read is made before release.
6. **Skipping at high warp.** *Answered* (§6): trajectories are worked out ahead and evaluated, never stepped; background resource simulations lag by a bounded span and catch up in one advance, which is what lets whole cycles be skipped.
7. **Eclipses by the other bodies of the system** (D9): a planet's moons, and for a vessel about a moon its planet and that planet's other moons. Not periodic, so they do not fit the day/night schedule; they would be one-off events found within each sunlight window.
8. **What Recover is worth**, once there is career state.
9. **A break-up straight after a switch.** Leaving the flight scene in the same second as stock's vessel-switch animation can log a stock `NullReferenceException` (a UI tween on a destroyed object). Proposed: a short hold before a server-driven scene change.
10. **Critical events in the background, and running ahead** (proposed 2026-12-10; saved, not decided). Under §6 nothing in a vessel's resources limits warp: `WarpLimit.ut` carries only trajectory events of vessels in the bubble, and above 50x a background group may lag by a second of real time (28 hours at 100,000x), so a life-support failure would be noticed that late. Rules the owner has stated for any lagging: a group may lag only while no UI is subscribed to it and nothing else is changing it (either pulls it to the clock), and an event that should stop warp must not be passed.
    - *Proposal: a proven horizon.* Background groups live on the workers (the step after D26) and are simulated *ahead* of the clock. A group simulated to a time with no critical event is safe until then; the clock may advance only to the earliest such horizon over all groups, and a critical event that a worker finds becomes a `WarpLimit` at its time before the clock arrives, like an SOI change. Touching a group discards its run-ahead from that instant. Workers that cannot stay ahead throttle warp: §6's backpressure with the sign turned. Nothing is ever undone.
    - *What it reverses.* §6 "Not simulating ahead". That objection (state anchored in the future cannot be shown, saved or materialised at KSP's UT) is met by keeping each group's segments between the clock and its horizon, so its state at the clock can be read off. The hard part is a time inside a cycle skip, which is one event over many periods: re-simulate the part period from the nearest period boundary.
    - *The alternative considered: bounded lag and rollback.* Let groups lag by a bounded span of real time and, when one reports a failure in the past, roll back to it. Not preferred: KSP's clock, every other group that has passed that time, and whatever the player did since would all have to rewind.
    - *Undecided:* which events are critical (first thoughts: life support on a crewed vessel reaching a hazard level; a crewed or probe-controlled vessel losing all power; anything else is a notice without a stop).
