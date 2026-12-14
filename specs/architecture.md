# Nova architecture: simulator server, KSP client

Status: **draft for review**. Decisions marked *Decided* were agreed in the architecture review; everything else is a proposal. Open questions are collected at the end.

The solver is specified separately in [`solver-spec.md`](solver-spec.md), and the UI's channel in [`topic-protocol.md`](topic-protocol.md). What exists so far is stated in §12.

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
   aerodynamics, input, editor assembly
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
| D9 | Eclipses are resolved for the current body and its daughter bodies. | Decided |
| D10 | Closed-loop life support with many resources is in scope; scale target is a station of about a thousand parts. | Decided |
| D11 | The server owns all orbital mechanics, including sphere-of-influence crossings. | Decided |
| D12 | Vessels that are not materialised appear in KSP as ghost vessels: stock `Vessel` objects that are never loaded, with no part objects (§7, "Ghost vessels"). Stock's own map view and tracking station show them; Nova does not replace either. | Decided (spike done) |
| D13 | The server mints part ids, in the editor as well as in flight; the client attaches them to the KSP parts it creates. | Decided |
| D17 | The topic channel is protobuf from a single schema shared by Rust and TypeScript. | Decided |
| D18 | The mod sets KSP's own part and vessel ids from the server's, so Dragonglass's in-game topics and the server's topics use the same ids. Part ids are therefore 32-bit. | Decided |
| D14 | The Nova mod starts and stops the server. Dragonglass is a UI layer and does not manage it. | Decided |
| D15 | Telemetry is subscription-based and event-driven: the server sends a value, its rate and a timestamp when the rate changes, and the UI interpolates in between. | Decided |
| D16 | While a vessel is off rails, KSP's own recomputed orbit is suppressed in favour of the server's, which is derived in f64 from the reported state vectors. | Decided |
| D19 | A vessel's structure is changed by whoever decides the change, and the result travels with it. What the server decides (staging, later undocking and action groups) goes to the client as a directive carrying the resulting vessels; what physics decides (breakage, destruction) comes from the client as events naming the resulting part sets. Neither side works out the other's result (§5.5). | Decided |
| D20 | What a part is to the simulation is defined in Nova's own files, in Nova's own format (TOML), each naming the KSP part it is for: Nova's parts, stock's and third parties' alike. The server reads them. KSP sends no simulation data; it reports what only it has: which parts it loaded, their attach nodes, the bodies and launch sites (§5.6). There is no ModuleManager, and nothing of Nova's is written into KSP's `PART` configs. | Decided |
| D21 | The server chooses the active vessel, always: when the player asks to switch, and when the active vessel ends. KSP follows and never keeps a choice of its own. Wreckage that cannot be controlled is never flown: with nothing controllable left nearby the server ends the flight (§5.7). | Decided (revised 2026-12-10) |
| D22 | Which vessels are materialised is the server's decision, by distance from the active vessel; a change is a new desired world (§7). | Proposed (built this way) |
| D23 | The client owns SAS and the fast attitude loop, for now; the server owns the attitude mode and targets and the resource accounting for what the loop spends. Not built. | Decided (2026-12-10) |
| D24 | ModuleManager may be installed, for loading other mods. Nova does not use it for its own data (D20 stands). | Decided (2026-12-10) |
| D25 | The unit of resource simulation is the **resource group**: the vessels joined by logistics links (anything that carries a resource from one vessel to another). A group is one solver problem, one simulation, one clock. It is not the physics bubble: being near each other does not couple resources. A group with any vessel materialised or watched by a UI is advanced every frame, as a whole. There are no links yet, so every group is one vessel; only the indirection is built (§6). | Decided (2026-12-10) |
| D26 | Resource groups are advanced in parallel on a fixed pool of worker threads, one per physical core, by fork-join: the main thread hands out groups, waits, and merges the results in group-id order. The simulations stay owned by the main thread, and the result is the same, bit for bit, on any number of threads. The core remains a deterministic function of its inputs (§6). | Decided (2026-12-10) |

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
| Celestial bodies, launch sites | KSP, for now | Stock's are baked into game assets, not config files; the client reports them at start (§13). |
| Craft definitions | Server | The document open in the editor (§9). Fixture crafts remain for tests and development. |
| Trajectory of every vessel on rails, including SOI crossings | Server | Patched conics in f64 (`server/nova-server/src/trajectory.rs`), worked out ahead of the clock. Applies to bubble vessels on rails too: the client sets their orbit from the server (`SetOrbit`), and stock's own change of body is switched off for them. |
| Which vessels are materialised | Server | By distance from the active vessel (D22, §7). |
| Flight plan: maneuver nodes and predicted patches | Server | KSP's map view renders orbits supplied by the server. |
| Position, velocity, attitude, joints of a vessel in the bubble | KSP | Reported to the server each frame in summary, and in full for saves. |
| Aerodynamic and contact forces, collisions, breakage | KSP | Outcomes reach the server as events. |
| Player input (stick, throttle, SAS) | KSP | Sent each frame as commands. |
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

**Subscriptions.** The UI subscribes to the topics it is displaying; the server sends nothing for topics with no subscriber and never sends whole-world snapshots.

**Event-driven frames.** The simulation's state is already "value, rate, time of last change" (§6 of the solver spec), so that is what goes on the wire:

- A quantity that evolves between events is sent as its value, its rate, the UT they apply from, and its bounds. The server sends a new frame only when the rate changes, which is when the solver produces a new result. The UI computes the current value from its own clock.
- State following a local trajectory (thermal approach, slew, decay) is sent as the trajectory's parameters, on the same basis.
- The clock itself is a topic: UT, warp rate, and the wall-clock instant they apply from. It is sent on change, and the UI extrapolates UT.
- Quantities driven by the player frame to frame (throttle, attitude demand, live thrust) are the exception. They are sent at a capped rate while they are changing and not at all while they are steady.

A vessel with nothing happening therefore produces no traffic, however many parts it has. This replaces the current behaviour of every part emitting three topics at 10 Hz (issue #19).

## 5. Protocol

A summary. [`proto/nova_control.proto`](../proto/nova_control.proto) is the normative definition, with field-level detail and the choices it had to make.

### 5.1 Per-frame exchange (flight)

Each physics frame the client sends one `FrameInput` and applies the most recent `FrameOutput` it has received. The exchange does not block the frame: outputs lag inputs by at most one frame (20 ms).

`FrameInput`:
- a sequence number, and the **epoch** of the timeline the client is on (below);
- universal time, the warp rate being attempted, and whether the game is paused;
- for each vessel in the bubble: kinematic state, situation, static pressure, and whether it is packed;
- controls for the active vessel: throttle, attitude demand, RCS translation;
- events since the last frame (§5.2), applied after the world has advanced to the frame's UT;
- snapshots asked for by `SnapshotRequest` (§8).

`FrameOutput`:
- the sequence number it answers, the epoch, and the UT the server has simulated through;
- per part, only where it changed since the last output: mass as a ramp in UT, thrust fraction and thrust. A vessel is restated in full after a reconcile, a split or a dock. A steady burn sends nothing;
- one result per event, in order.

Not computed yet: gimbal, RCS throttles and reaction-wheel torque. The fast attitude loop (SAS) stays in the client for now; the server holds the mode and targets and accounts for the resources it spends (D23). Nothing of that is built.

**Epoch.** Every load, quickload, revert and new game puts the server's world on a new timeline with a new epoch, carried by `Reconcile` (and by the topic channel's clock). A `FrameInput` from an earlier epoch was in flight when the world was replaced: it is answered with an empty output marked `stale` and otherwise ignored. This is what makes a non-blocking exchange safe across a load.

Consistency: the server computes propellant consumption from the activity it reports, and the client applies thrust from that same activity, so mass and impulse agree. The lag delays a flameout by one frame; it does not create or destroy propellant.

### 5.2 Events (client → server)

Carried in `FrameInput`. Each is answered in the `FrameOutput` with a status and the identity (id, structure hash, root part, parts) of every vessel that now exists in place of the one named.

- `PartDestroyed(vessel, part)` — a part with nothing attached beyond it no longer exists. Destroying a vessel's last part ends the vessel. A part that still has parts on it is refused: the client says where those went first.
- `VesselSplit(vessel, part sets)` — a joint broke. Each set is a new vessel; the server mints its id. The vessel's root stays with it.
- `VesselsDocked(vessel a, port, vessel b, port)` — the server merges `b` into `a`.
- `OnRails(vessel, kinematics, state vector of the centre of mass)` — trajectory handoff to the server (time warp, a vessel out of stock's unpacking range). In flight the server derives the orbit in f64 and answers with `SetOrbit`, which the client gives KSP; on the ground it holds the vessel where it stands, turning with the body.
- `OffRails(vessel)` — KSP resumes ownership of kinematics, from where the server's orbit had the vessel. While off rails the client reports state vectors and the server derives the osculating orbit for display (shown at most once a second while it changes). *Not done:* suppressing KSP's own recomputed orbit for a vessel under physics (D16); nothing reads it.
- `SituationChanged(vessel, situation)` — landed, splashed, flying and so on.
- `VesselDestroyed(vessel)` — the whole vessel is gone (a crash).
- Crew: `CrewEva`, `CrewBoard`, `CrewTransfer`. Defined; not implemented.

### 5.3 Commands (client → server)

Each is answered by exactly one result, in order.

Game: `NewGame`, `LoadGame(name)`, `Quicksave`, `Quickload`, `SaveAs(name)`, and `RequestScene(scene)`: the player asked to change scene, and the server grants it with `EnterScene` and `Reconcile`.

Flight: `Launch(craft, site, crew)`, `RevertToLaunch`, `RevertToEditor`, `Recover(vessel)`, `Terminate(vessel)`, `SwitchTo(vessel)`, `Stage`.

- `Recover` is, for now: the vessel must be standing (landed, splashed, on its launch site) on the body the launch sites are on; it is removed, and the answer says what came back (parts, dry mass, each resource). Nothing is credited: there is no career state. Anything else is refused. `Terminate` removes any vessel.

Development and tests: `DevPlace(craft, orbit or place on a surface)` puts a new vessel straight onto rails. Refused unless the server runs with `--dev`, `--dev-commands` or `NOVA_DEV_COMMANDS=1`.

Start-up: `ReportInstall(parts with their attach nodes, bodies, launch sites)`, once, at the first main menu (§5.6).

Editor (§9): `StructureChanged(everything the editor holds)`, answered with the id of every part reported; `NewCraft`, `OpenCraft(name)`, `SaveCraft(name)`, `ListCrafts`, `Undo`, `Redo`. `Launch` with no craft name launches the open document.

### 5.4 Directives (server → client)

- `Reconcile(epoch, ut, desired world)` — see §7. When the epoch differs from the client's, the client sets KSP's UT from it.
- `EnterScene(scene)` — after a load or revert, and when a requested scene change is granted.
- `SnapshotRequest(id)` — see §8. It carries no UT: KSP is the time master, so the state wanted can only be that of a frame not yet sent. The client attaches the snapshot to its next `FrameInput`.
- `SetOrbit(vessel, orbit)` — for a vessel the client holds, on rails in the bubble or a ghost, whenever its orbit changes (rails handoff, SOI crossing). The client replaces KSP's orbit for it, body included.
- `Separate(id, vessel, part, impulse, resulting vessels)` — the server has separated a vessel at the joint above `part` (§5.5). `part` is the root of the piece that leaves: the decoupler itself, or, where the decoupler's explosive node faces away from the root, the part attached there (`world::decoupler_cuts`). The client breaks the joint, applies the impulse and gives the KSP vessels the identities listed.
- `SetActiveVessel(vessel)` — the vessel the player flies has changed (§5.7).
- `WarpLimit(ut, reason, max_rate)` — `ut`: the next event on the trajectory of a materialised vessel (SOI crossing, atmosphere entry, impact), which the client passes at no more than 50x; `max_rate`: the highest rate the server can keep up with, sent when background simulations fall behind and cleared when they have caught up (§6).
- `SetEditorCraft(craft)` — what stock's editor is to hold (§9): sent as the editor is entered and after a new craft, an opened file, an undo or a redo.
- `Notice(text)` — something the player is told now (the flight ended and why; which vessel is flown after a break-up; a background vessel crashed). Shown on screen and logged.

### 5.5 Who changes a vessel's structure

One rule, in two directions (D19):

- **Server-decided changes flow server → client as directives with their results.** When the server stages a decoupler it splits its own world in that step: the new vessel exists, with its id, parts, structure hash and its own resource simulation, before anything is sent. `Separate` carries those identities. The client carries it out and does not report it back. Undocking, action groups and editor-defined sequences will use the same directive.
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
| Which parts are simulated; dry mass; command; tanks, battery, loads, generators, engine, fuel cell, decoupler; resource densities and boil-off | Nova's definition files |
| Model, textures, colliders, drag, effects | KSP's `PART` config; the server never reads these |
| A part's title | KSP's `PART` config, read by the server with `server/ksp-cfg` (through stock's localisation dictionary) |
| That a part exists | KSP's report of what it loaded; before one, the `PART` configs the server read |
| Attach nodes (id, position, orientation, size; per variant where a variant moves them) | KSP's report, from the compiled prefabs; before one, the extracted file |
| Bodies, launch sites | KSP's report; before one, fixtures |

A `PART`'s `mass` is nobody's source: the server states every part's mass to KSP each time it changes, from the definition's dry mass and what the part holds.

**What KSP reports.** At the first main menu the client sends `ReportInstall`: the name of every part KSP loaded with its attach nodes, the bodies, the launch sites. Attach nodes cannot be had from config files alone (some are set from model transforms, some move with the part's variant), so KSP's part loader is the authority and the craft the server stacks are stacked from what it reports. The answer names the parts the server simulates, and the client takes stock behaviour off exactly those.

Nothing is compared byte for byte and nothing refuses a game because the two read different files. The one check: a definition naming a part KSP did not load is left out and reported as a *warning* naming the part and the file, in the answer and in both logs; games proceed. (A hash of every config file was compared at one time; it was dropped for development and may return before release.)

**With no KSP** (`--dev`, tests, UI work in a browser) the server has the definitions, the titles if it was given a GameData directory, and attach nodes from an *extracted* file: what a KSP reported, written out in the same TOML format by `just extract-attach-nodes` and checked in for the stock parts the fixtures use (`server/nova-server/fixtures/extracted`). A KSP-in-the-loop test fails if that file is stale.

Nova has no parts of its own yet. Seven stock parts have definitions (`data/Parts/Stock`), each marked `stand_in = true`: stock's numbers converted to Nova's units.

### 5.7 The active vessel

Which vessel the player flies is the server's to say (D21). It is in every desired world (`Reconcile.active_vessel`), and between desired worlds it changes by `SetActiveVessel`: a directive of its own because a desired world restates every vessel, and one sent while a break-up is still being reported would be compared with a scene that does not yet have the pieces' ids. The directive is sent after the `FrameOutput` whose event results introduce the vessel it names.

- **The player asks.** Stock's ways of switching (the vessel-switch keys, the map view, the tracking station's "fly") do not switch: the client turns them into `SwitchTo`, and KSP follows when the server grants it. The UI's switch is the same command.
- **The active vessel ends** (its root part is destroyed; it is recovered or terminated). The server chooses, by this rule (`world::choose_active`):
  1. a piece of *that break-up* that can be controlled (it has a command part): the most massive, then the lowest id. The break-up is the splits physics reported in the two seconds of UT before the vessel ended; what was staged or shed earlier in the flight is not a piece of it;
  2. otherwise the nearest materialised vessel that can be controlled and is stable (standing on the ground, or on an orbit clear of the surface and the atmosphere);
  3. otherwise nothing. Wreckage that cannot be controlled is never flown (KSP often throws it off at great speed, and there is nothing to do with it). The server ends the flight: a `Notice` saying why, then `EnterScene(TRACKING_STATION)` and its desired world, after the `FrameOutput` that answers the events. The wreckage stays in the world, on rails from where it was last reported.
- **KSP never keeps a choice of its own.** Every physics frame the client makes KSP's active vessel the server's. Stock's own pick of the next vessel after a crash is switched off.

Which vessels are pieces of which is known for the splits of the current timeline only; after a load the rule works from the vessels there are.

## 6. Time

KSP is the time master whenever the player is in a scene. The server advances the world to the UT in each `FrameInput`.

- **Trajectories are ahead of the clock.** A vessel on rails has its patches worked out in advance (`trajectory.rs`): where it is at a UT is evaluated from the patch that holds that UT, never stepped. A frame that moves the clock by a second and one that moves it by a year arrive at the same place, so KSP can warp at any rate and the server's orbits need no catching up. Sphere-of-influence changes and impacts that a frame passes are applied in that frame, at the instants they happened, and each is told to the client (`SetOrbit`; a new desired world when a vessel is gone).
- **Resource groups (D25).** Resources are simulated per *resource group*: the set of vessels joined by logistics links, meaning anything that carries a resource from one vessel to another (a power cable between two landed vessels, later). A group is one solver problem, one simulation and one clock, because a flow between two vessels makes their rates one problem. Vessels that are merely close are not a group: the physics bubble couples rigid bodies, not resources. Docked vessels are one vessel and need no link.
  - *Every group has exactly one vessel today.* No link exists, and neither does linking, merging or splitting. What is built is the indirection: simulations are kept by group id with a vessel-to-group map (`resources.rs`: `GroupId`, `Sims::group_of`), are advanced and fail by group, and a group's id is that of its lowest-numbered vessel (derived, not saved).
  - Linking two vessels will merge two simulations into one, which is the rebuild docking already does (a new problem, the surviving state carried over by a remap, stores put back on the segments the mirror holds); unlinking is the split. Open for then: what a link is in the world and in a save, the clock of a merged group when its parts had lagged by different amounts (both are brought to the world's UT first, as for any change), sunlight per vessel inside one simulation (one condition per member, each with its own schedule; cycle skipping then needs their periods to agree, which for two vessels on the same ground they do), and a failed solve stopping every member.
- **Groups in the bubble or watched** are simulated synchronously with the frame stream: a group with any vessel materialised, or any vessel a topic subscription is watching, is advanced every frame, as a whole.
- **Other groups may lag.** Each group has its own clock. At ordinary rates all are advanced every frame. Above 50x the unwatched background is advanced once a second of real time, each group in one span, so that the solver's cycle skipping covers whole orbits (KSP reports time a frame at a time; a span of one frame is too short to skip in). Anything that reads the whole world (a save, a desired world) first brings every simulation to the clock, and a change to a lagging vessel is made after its group has caught up. `simulated_through_ut` says where the slowest is.
- **Threads (D26).** Groups are independent problems, so they are advanced in parallel. The server keeps a fixed pool of worker threads, one per physical core (`--sim-threads`; `pool.rs`). Every advance of more than one group is a fork-join on the main thread: it gives each group that has events to process to a worker, waits for all of them, and merges what they report (which parts changed, a failure, an exhausted event budget) in group-id order.
  - *Nothing mutable is shared.* A task has exclusive use of its group's simulation and of its member vessels in the world, whose mirror it refreshes itself, and reads the body table. No group reads another group's vessels. Dropping a failed group, freezing its vessels and logging happen on the main thread during the merge.
  - *The result does not depend on the threads.* One worker or forty-two, in whatever order the tasks run, the stores, change sets, clocks, messages sent and saves are the same bytes; the serial path is the same code in a loop. This is tested as an invariant (`tests/threads.rs`, `resources.rs`), and it is what keeps the core a deterministic function of its inputs although it now uses several threads. The sockets and the core themselves are still one thread.
  - *Small jobs stay on the main thread.* A group with nothing due before the target time only has its clock moved, in place. Groups are handed out only when at least two have events and their estimated work (problem size times events expected) repays the hand-over, which costs 30 to 150 µs; so a frame that advances only the flown vessel starts no task.
  - *The solver handle crosses threads.* A simulation owns HiGHS instances. The wrapper makes a handle movable between threads but usable by one at a time (`Send`, not `Sync`), which is what a task borrowing one simulation needs. HiGHS's only per-thread state is its task scheduler, which an instance looks up at each run and does not keep; every handle runs with one HiGHS thread, so a solve stays on the worker it was given to. The argument and its limits are written at the `unsafe impl` in `server/nova-highs`, against the pinned HiGHS version.
  - *Measured* (2026-12-10, release build, `cargo bench -p nova-server --bench threads`; a 24-core, 48-thread machine on which the server may use 42 threads, with other programs running). A background catch-up of one year in one span:

    | Groups | 1 worker | 8 workers | 42 workers | Longest single group |
    |---|---|---|---|---|
    | 12 power satellites (4 parts), through `Sims::advance` | 4.6 s | 0.86 s (5.4x) | 0.60 s (7.7x) | 0.4 s |
    | 100 power satellites | 40.6 s | 5.1 s (7.9x) | 1.8 s (23x) | 0.4 s |
    | 1,000 power satellites | 374 s | 52 s (7.2x) | 14.3 s (26x) | 0.4 s |
    | 168 generated stations of 100 parts | 17.8 s | 2.3 s (7.7x) | 0.84 s (21x); 0.79 s on 32 | 0.13 s |
    | 84 generated stations of 1,000 parts, fuel cells off | 12.7 s | 1.9 s (6.8x) | 0.61 s (21x) | 0.18 s |
    | 168 generated rockets of 300 parts, burn to depletion | 9.5 s | 1.3 s (7.0x) | 0.63 s (15x); 0.58 s on 32 | 0.08 s |
    | 42 generated stations of 1,000 parts, as generated | 146 s | 21.5 s (6.8x) | 6.6 s (22x) | 4.2 s alone, 6.6 s among 41 others |
    | 83 stations of 100 parts and one of 1,000 as generated | 12.1 s | 5.1 s (2.4x) | 4.4 s (2.8x) | 4.2 s |

    Scaling is close to linear up to 16 workers and flattens towards 42: those are hardware threads, two to a core, and the tasks' own times add up to between 1.6 and 2.3 times the one-worker total there. Where it does not help: one group (0.41 s on any number of workers); a mix dominated by one slow group, which no number of workers brings under that group's 4.2 s; and frames with little due. With 1,000 satellites advanced every frame at 50x (1 s of UT a frame) a frame costs 0.59 ms on one worker and 0.65 ms on 42, the difference being the estimate of what is due, and 56 frames in 5,000 fanned out; at 1,000x (20 s a frame) 4.4 ms against 2.8 ms; a single watched satellite among 1,000 lagging ones costs the same either way. Handing out tasks that do nothing costs 30 to 40 µs for 2, 60 to 100 µs for 8 to 42, and 130 to 155 µs for 1,000, against 1.7 to 1.8 ms to start and join 42 threads each time (`std::thread::scope`); starting the pool's threads, once, takes 2.6 ms.
  - *What a fork-join does not give.* The main thread waits for the longest task. One group that takes eight seconds to catch up (the station of `solver-spec.md` §6.5 that cannot be cycle-skipped) holds the frame for eight seconds however many cores are idle; backpressure then slows the warp, as before.
  - *Not done: workers owning the background.* The next step would be for background groups to live on the workers and advance while the main thread goes on answering frames. It was left out because it changes what the core is. It would need: the mirror of a background vessel to be owned by its worker between hand-overs, so topics, saves and desired worlds could no longer read the world as plain data without a join or a snapshot; results to be applied at points fixed by the inputs (a UT, a frame number), not when a worker happens to finish, or the core stops being deterministic and the tests above stop meaning anything; a way to interrupt a span in progress when the player changes or materialises a lagging vessel (today's event budget is checked between events and could serve); the catch-up before a save to become a join; and `simulated_through_ut` and backpressure to be read from clocks the workers publish. Fork-join gets the cores used with none of that.
- **Not simulating ahead.** Running the background's resources *ahead* of KSP was the alternative. It was not taken: state anchored in the future cannot be shown, saved or materialised at KSP's UT without a rewind, and the player can leave warp at any frame. Lagging by a bounded span and catching up on demand has the same cost and no such state.
- **Backpressure.** When a simulation is more than three seconds of real time behind the clock at the current rate, the server sends `WarpLimit` with a `max_rate` and the client lowers the warp; it is lifted when the background is within a second and a half. (A year at 100,000x for a dozen vessels with day/night power does not come near it.)
- **Events stock uses to limit warp.** The server announces the next event on a materialised vessel's trajectory with `WarpLimit`; the client steps warp down as it nears, as stock's warp-to does, and passes it at no more than 50x. The orbits are exact without this; it is so that the player sees the event.
- **Boil-off and cryocoolers** are the old design's (`InsulationTier.cs`, `TankVolume.cs`), in the solver's terms (`resources.rs`, `catalog::tier_data`). A slice loses its resource's boil-off times its tier's passive share whatever happens, less what its cooler keeps. Each cooler stage is a consumer on the electrical bus: the share of the loss it can keep boils off into a vent unless the stage, powered, returns it to the tank. A cooler the vessel cannot power in full therefore returns less, and the loss moves from the tier's active share toward its passive share in proportion; avionics are served first. *Waiting on a thermal model:* the cooler's heat. It is worked out and reported and nothing absorbs it; in the old design a saturated heat bus throttled the cooler as a power shortage does.
- **Sunlight** follows the rails: the shadow of the body orbited (a cylinder) for a closed orbit, the horizon for a vessel on the ground, with the Sun's direction moving as the body goes round the star. The day/night schedule is periodic within a window of five degrees of that motion and is worked out again for each window, as a function of the orbit and the UT alone, so a loaded world gets the schedule the saved one had. A vessel under physics is tested every frame from its reported position. *Not modelled:* eclipses by daughter bodies (D9) or by the parent body; terrain.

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

That last row removes the current behaviour of keeping every vessel's part objects alive in every scene.

**Not in the first version:** reusing the unchanged portion of a vessel whose structure differs, and pooling part objects. Measure quickload on a large save first.

**Physics range (D22).** The server decides which vessels are materialised: the active vessel and those within 2.3 km of it; a materialised vessel stays until it is 2.5 km away (22.5 km while it flies in an atmosphere, where only KSP's physics knows its path). It is the server's decision, by the rule of §5.5 (the side that decides sends the result): the desired world is the server's, materialising needs the server's definition and state, and the server has every trajectory and the active vessel's state each frame. Each change is one `Reconcile`; on the same timeline the client leaves kept vessels exactly where KSP has them (their kinematics are KSP's) and only builds or tears down what changed. A vessel that leaves while under physics is put on rails from its last reported state. Stock's own loading and unloading by distance is switched off per vessel (its ranges), with no patch.

**Ghost vessels (D12, resolved).** Every vessel of the world that is not materialised is, in the flight scene and the tracking station, a stock `Vessel` that is never loaded: built from the `VESSEL` node stock saves for any vessel out of range, with the server's id, name, type, situation and orbit (or place on the ground), and one `PART` entry naming its root part. It has no part objects and no modules.

- *Why stock vessels.* Everything the player needs already works on an unloaded stock vessel with no patching: the tracking station's list and its filters, map icons and orbit lines, selection and focus, targeting, the Fly, Recover and Terminate buttons. Driving the displays directly would mean rebuilding each of those against private stock UI.
- *Why one part entry.* A vessel with no part at all also works in the tracking station and the map, but stock's progress tracking indexes a vessel's root part when its situation changes and throws for an empty one. One entry (data, never built) removes that; it costs nothing in objects.
- *What stock would do to a ghost by itself* is switched off: it is never loaded (its load range is zero; the server materialises it instead); stock does not change its body (the server's propagation does, `SetOrbit`) and does not destroy it in an atmosphere (patches 16 and 17 in `Patches.cs`).
- *Patched conics on the map.* Stock draws a selected or active vessel's upcoming patches from its own solver, started from the orbit the server gave it. The two agree (§12 has the numbers), so the server's patches are not pushed into stock's renderer; the UI gets them from the server (`VESSEL_ORBIT`).
- *What happens to a vessel in the background.* It follows its orbit. One that reaches the surface (the body's radius; the server has no terrain) is destroyed there and the player is told. Atmosphere entry is an event, not an end: drag on rails is not modelled (§13).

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

The craft being edited is a document on the server (`server/nova-server/src/craft.rs`; it is part of the world, so it is rewound with it). *Built, in the real game* (`just harness-nova-editor`), except where marked.

- **The document** holds the rooted craft, the *loose* subtrees the player has detached (held on the pointer, or put down unattached), a staging order, and configuration keyed by part id. A loose part is not part of the craft (not launched, not in the craft's part list), but it keeps its id, its configuration and its place in the staging order until the part itself is deleted.
- **Assembly** (pick, attach, symmetry, drag, re-root) stays in KSP's editor. After each change the client sends *everything the editor then holds* (`StructureChanged`): each part's name, parent, attach nodes used, pose and symmetry group, the craft first and then each loose subtree. Never a difference: the server brings the document in line. A part reported under an id the document holds is that part, whatever happened to it; a part reported with no id (or one the document does not hold) is new; a part of the document that is not reported has been deleted, and its id and configuration with it.
- **Part ids** are minted by the server (D13), from the same counter as every other part's. A new part is reported with id 0, and the answer to the report carries the id of every part in it, in order: one round trip per change however many parts it made (a symmetric placement, a copied subtree), not a request per part. The client writes them into `Part.persistentId` (D18) and keeps the id per part object, re-asserting it if stock renumbers the part. It sends one report at a time; a report sent before the previous one is answered would name the same new parts again, and the server would replace the ids it had just minted (the answers, applied in order, still leave both sides agreeing).
- **Staging is Nova's own**, not stock's (owner's decision, 2026-12-11). The order is a list of stages in the document, first to fire first, each with a stable id; it is edited by commands on the topic channel and drawn from the `EDITOR_CRAFT` topic (`topic-protocol.md` §5.4). The server gives an engine or a decoupler a default place the first time it is part of the craft, so a craft is launchable before any UI has touched it: stock's rule, which the old mod left in charge (an engine burns out before the decoupler above it drops it; with `k` decouplers between a part and the root, an engine goes `2k` stages from the end and a decoupler `2k + 1`). Stock's staging stack is hidden in the editor and nothing is read from it.
- **Configuration** is stored only on the server, keyed by part id, and edited by the UI through server operations. So far: the staging order, a part's tank loadout with the amount each slice starts with (`SetTankLoadout`, `LoadTanksForEngine`), and the stages a tank is marked as feeding (`SetTankFeeds`).
- **A loadout slice has a starting amount**, 0 to its capacity (the old editor's contents slider). A launch fills each slice to it; the document's mass (`CraftDoc::loaded_mass`, the craft list's `loaded_mass`) counts it; it is undone, saved, opened and copied with the rest of a part's configuration. What the server loads by itself is full. `LoadTanksForEngine` keeps each remaining resource's fill fraction, as the old Balance did. A loadout of no slices is a tank the player emptied: it is the player's (never loaded automatically), and distinct from a tank nobody has loaded; the way back to automatic loading is a flag of its own on `SetTankLoadout`.
- **Feed marks** (`solver-spec.md` §3.5) are set from the editor with `SetTankFeeds`, by stage number as a flight counts them (`CraftDoc::leaves_with`, served per part); one step of history, saved, copied. Which parts leave with which stage follows each decoupler's explosive node (`world::decoupler_cuts`, the function the flight separates by).
- **Tanks start empty; connecting an engine loads them** (owner's decision, 2026-12-11). A tank the player is to fill joins the document uninitialised: nothing in its volume. When the craft comes to connect an engine to it, the server loads it for that engine: the engine's propellants at its mixture ratio by volume, filling the volume as the loadout fit rule counts it. "Connect" is the flight's own rule and nothing else (`world::tank_feeds_stage`, `solver-spec.md` §3.5; the solver problem is built from the same function): the tank and the engine leave the craft with the same stage, or the tank is marked as feeding the engine's stage. A test burns an engine dry and requires that exactly the tanks the editor loaded for it are emptied, with nothing left over. Once a tank has a loadout, from an engine or from the player, the server never loads it again: not when the engine is removed, not when another is attached. The player's way back is `SetTankLoadout` with no slices (automatic again) and `LoadTanksForEngine` (the same loading, on request, optionally for a named engine); both are the function the first loading uses (`craft::engine_loadout`). Choices made where the owner has not spoken, each open to revision:
  - several engines that burn different things reach an empty tank in the same step: it is loaded for the one that fires first, then the first in craft order;
  - only engines load tanks: a tank reached only by a fuel cell or an RCS thruster stays uninitialised;
  - a solid motor loads no tank, and nothing loads a solid motor's grain;
  - a tank still uninitialised at launch launches empty; the document says so in `notices` and the launch is not refused;
  - which tanks start uninitialised: every tank whose definition does not declare `[tank_volume] fixed_contents = true`. A tank built for one thing (monopropellant, xenon) and a solid motor's grain carry the key and hold what their definition says from the start;
  - asked for again (`LoadTanksForEngine`, the old editor's Balance), an engine's loadout keeps the insulation tier the player chose for each resource that stays, and fits the capacities with that insulation counted (owner, 2026-12-11: nothing automatic changes a tank the player has touched, and Balance never discards what was configured).
- *Not built:* decoupler options (the old editor's Full Separation), and previews (delta-v, TWR, power budget) from the server simulating the document. An engine's thrust and specific impulse are on the craft topic (`CraftPart.max_thrust`, `isp`); nothing computes with them yet.
- **Launch.** Stock's launch button asks the server to launch the open document (`Launch` with no craft name). The vessel is built by the same code as a fixture's, with new part ids: the document keeps its own, and can be launched again. A craft stands on the site as it stood in the editor. The height of its root above the ground is measured by the client from KSP's colliders and sent with the structure, since the server cannot know it.
- **What the editor offers.** Parts with no Nova definition are not in the parts list: nothing has an identity in Nova unless it has been designed.
- **What the editor holds is the server's to say.** The other direction of assembly: `SetEditorCraft` carries the craft of the document (each part's id, name, parent, pose, attachment, symmetry group, and what stock's editor keeps besides: the offset and rotate tools' own state, the mirror vector, the mesh a surface attachment landed on). It is sent as the editor scene is entered, and after everything that replaces the craft instead of following the editor: a new craft, an opened file, an undo, a redo. The client makes stock's editor hold exactly that and then reports what it holds, as after any change; a report that restates the document (the same parts under the same ids, poses within a tenth of a millimetre) changes nothing in it, not even its revision.
  - *How the client builds it.* It writes a stock craft node from the directive (one `PART` per part, the server's id as both `persistentId` and craft id, links, symmetry and attach nodes by those ids, no module data) and gives it to stock's own craft loader, as a vessel is built from a `VESSEL` node in flight (`Editor.cs`: `CraftNode`, `HoldCraft`). For another craft (`fresh`: scene entry, new, open) the editor is started over with the node, the way stock loads a craft from its browser; for the same craft at another point of its history, stock's undo is followed step for step (`EditorLogic.RestoreState`), so the tool in hand, the camera and a part being held stay.
  - *Reuse or rebuild.* If the editor already holds the craft of the directive nothing is touched: undoing a staging change or a loadout costs KSP nothing. Otherwise the whole craft is rebuilt, which is what stock does for each of its own undos and loads; no unchanged subtree is kept. Seen in the headless game: two structural undos of an eight-part craft, each with its rebuild and the report that follows, completed within a tenth of a second of each other; nothing larger has been timed. *Not done:* reconciling part by part (keeping the `Part` objects the document still has); it would matter for a craft of hundreds of parts, where a rebuild is a visible hitch on every structural undo.
- **Revert to the editor** restores the world as it was before the launch, the document in it, and the document's history as it was at launch. The editor scene starts with the craft the server says (the same directive); nothing of stock's is kept across the flight.
- **Undo and redo are the document's history, on the server** (`craft::History`). Every change to the craft is a step, whichever channel it came by: assembly reported by KSP, a staging command, a loadout. A step back restores the craft exactly: parts under their ids, their configuration, the stages under their ids. Stock's Ctrl-Z and Ctrl-Y (every caller of `EditorLogic.RestoreState`) ask the server; the UI has the same two commands.
  - A step is a change to the craft. Parts lying loose in the editor are outside history (as they are outside stock's): taking a part from the list, putting it down or deleting it is no step, and an undo leaves loose parts as they are, except one the restored craft has again, which is gone. The craft's name is not undone.
  - The last 64 steps are kept; the oldest is forgotten when one more is recorded, and an undo with no step left is refused. A new change after an undo discards what could have been redone.
  - History belongs to the open document and to the session: it is not saved, and a new craft, an opened file or a loaded game starts it afresh.
- **Craft files are the server's**: `<data directory>/crafts/<name>.nvc` (`proto/nova.proto`, `CraftFile.document`), written atomically. A file holds the craft (not loose parts) with its staging and configuration, its parts numbered 1 to n: it holds no identity, and opening it gives every part a new id from the world's counter. `SaveCraft`, `OpenCraft`, `NewCraft` and `ListCrafts` are on the control channel for KSP's side and (but for the last, which is the `CRAFT_FILES` topic) on the topic channel for the UI. In stock's editor the Save button saves the document on the server and the New button, after stock's own confirmation, starts a new one; the Load button and stock's craft browser are not shown, since there are no `.craft` files, and a craft is to be opened from a list Nova's UI draws from `CRAFT_FILES`. The list is drawn by Nova's UI (not yet seen in the game). No compatibility with stock `.craft` files or with the old mod's `.nvc`.
  - A file can be deleted and renamed (`DeleteCraftFile`, `RenameCraftFile`, topic channel). A rename writes the file again under the new name (its name is inside it) with the time it was first written, refuses to replace another, and does not rename the open craft.
  - The list says of each file: parts, stages, dry mass, loaded mass (dry plus the starting amounts), description, and when it was saved (the file's modification time; the core reads no clock).
  - **The craft's name and description** are the document's. Stock's two text fields are reported with every structure report; Nova's UI sets them with `RenameCraft` and `SetCraftDescription`, and the client is told with `SetCraftInfo`, which touches nothing but those two fields (unlike `SetEditorCraft`, it cannot undo an assembly the server has not heard of yet). Neither is a step of history.
  - **Unsaved.** The server keeps the craft as it was last saved to or opened from a file (`core.rs`, `SavedCraft`: the craft without loose parts, its name, its description, and which file) and serves `EditorCraft.unsaved`: the craft has parts and is not that. Undoing back to the saved craft clears it; deleting that file sets it; a new craft, a new game and a loaded game start with nothing saved; a revert to the editor keeps what was saved, since files are not rewound. It is of the session, like the history: not in a save.
  - *Not built:* a thumbnail. It needs KSP to render one (stock's `ShipConstruction.CaptureThumbnail`, as the old mod used) and a way to carry it: PNG bytes in the craft file's metadata, sent by the client with `SaveCraft` or as a separate upload, and served to the UI outside the topic frames. The headless test install cannot render one. Cost, VAB or SPH and other saves' craft are not provided either: the definitions have no cost, only the VAB's pad is a launch site, and there is one directory of craft files.
- **A copy starts as its source is configured** (proposed to the owner, built): a part stock makes as a copy of another (Alt-click on a part, a symmetry counterpart) is reported with `copy_of`, and the server gives it its source's configuration and its source's place in the staging order instead of the defaults. A report in which two parts claim one id is read the same way: the later one is the copy.

*Out of this slice:* subassemblies, the spaceplane hangar (launch sites other than the pad are refused), crew assignment, part variants (the client takes the variant module off simulated parts).

## 10. What the KSP mod keeps, replaces and drops

**Keeps from stock:** orbit and patch rendering in map view (fed by the server), rigid-body physics and joints, aerodynamics, the part loader and prefabs, editor assembly, map view and cameras, and the tracking station: its list, filters, map, selection and its Fly, Recover and Terminate buttons work on ghost vessels and are not replaced (owner's decision, 2026-12-10). Nova's own layer over it is hover cards drawn by the web UI; the mod tells the UI which vessel is hovered (map icon or list row, with a screen rectangle taken once when the hover starts) and which is selected, by the server's id (`plugins/Nova.Client/Pointer.cs`; the Dragonglass topic `NovaVesselPointer`, in the shape `ui/apps/nova/src/design/model.ts` defines).

**Replaces:** all behaviour modules (with presentation-only modules), staging data, action groups, crew management, R&D and career scenarios, save and load UI.

**Drops from the current mod:** `Nova.Core` as the runtime engine (it becomes the porting reference), the in-KSP solvers and OR-Tools, the always-loaded patches (`FlightGlobals` persistence, `Vessel.Update` / `LateUpdate` replacements), hand-rolled save builders and loaders, in-place quickload state patching, and the five separate vessel builders.

## 11. Testing

- **Server tests** drive `nova-server` through the protocol with a scripted client. Most behaviour is tested here with no KSP. The definitions it runs on are fixtures (`server/nova-server/fixtures`): twelve parts of its own compiled into the server, and an install shaped like stock's with the shipped stand-in definitions (`data/`) and the extracted attach nodes.
- **Config parser tests** read every `.cfg` of a real install (`server/ksp-cfg/tests/stock.rs`) where one is present.
- **Scripted flights without KSP.** The scripted client includes a stand-in for KSP's physics role: it integrates each vessel as a point mass (or simple rigid body) under gravity and the thrust the server reports, with no collision and no aerodynamics, and sends the same per-frame state the KSP client would. A whole mission (launch, staging, burns, coast, SOI change) then runs in milliseconds against the real server. This is where flight-level behaviour is tested by default; KSP-in-the-loop tests are reserved for what only KSP can show.
- **Solver tests** are invariant-based; see `solver-spec.md`.
- **Adapter tests** run KSP headless through `tools/ksp-harness` (`just harness-smoke`; flight and physics confirmed working on the null graphics device) and assert on materialise, reconcile, events and the frame exchange (`just harness-nova`), and on the world beyond one flight: ghosts, the tracking station, warp, SOI changes, physics range (`just harness-nova-fleet`). Vessels are put where a test needs them by the server's development placement command (`DevPlace`), from the scripted client and from the harness alike.
- **UI tests** run the UI against the server in a browser.

## 12. Milestones

1. **Foundations.** *Done.* CI fixed. Headless KSP harness reaches flight with a scripted check. The `rust-simulator` crates (`nova-sim`, `nova-highs`, `nova-telemetry`) are imported as files; the spike branch itself is not merged.
2. **Solver.** *Done, bar the open questions in `solver-spec.md` §9.* The spec, an invariant test suite, a reference solver, a fast solver that matches it and meets the scale targets, and the event-driven time layer with cycle skipping (`server/nova-solver`). Comms-shaped problems are the known weak case.
3. **Server skeleton.** *Done.* `server/nova-server`: process lifecycle, handshake, both channels, world, save and load, quickload and revert by reconcile, one resource simulation per resource group (D25; one vessel each for now) on `nova_solver::sim`, advanced on worker threads (D26), propellant reach and drain rank from staging. `tools/scripted-client`: the stand-in for KSP with its point-mass physics, pause and physics warp. Stubbed in the server: proximity (every vessel is in the bubble while in flight), on-rails propagation and SOI crossings, `WarpLimit`, attitude allocation, crew, the editor, eclipses beyond a fixed cylinder shadow, and the body table when no KSP has reported one.
4. **Vertical slice.** *Done, in the real game.* One craft with tanks, two engines, a decoupler, a battery and a probe core: launch, fly, stage, quicksave, quickload, revert, all through the server, with `plugins/Nova.Client` as the client and headless KSP in the loop (`just harness-nova`). The server reads part definitions from Nova's own files and takes attach nodes from what KSP reports; it separates vessels itself and tells KSP the result; KSP reports breakage explicitly; the server chooses the active vessel and KSP follows. Stand-ins that remain: the seven stock parts' definitions hold stock's numbers, marked `stand_in`; the one craft is a fixture in the server; the launch site's coordinates are constants in the mod; a vessel's type and crew are not the server's yet. Not handled: separating a vessel that is on rails; part variants (the nodes of each are known to the server, but no craft chooses one, and the client takes the variant module off simulated parts); what the scene does when no vessel is left.
5. **Lifecycle.** Staging, split and part destruction work in the game. Docking is server-side only (the slice has no docking ports); undocking is designed as `Separate` and not built.
5a. **The world beyond one flight.** *Done, in the real game* (`just harness-nova-fleet`). The server propagates every vessel on rails on patched conics against KSP's body table, with SOI changes and impacts as events; the rails handoff works both ways; background vessels are ghosts in KSP's tracking station and map view, where stock's own UI lists, selects, flies, recovers and terminates them; the server decides physics range; quicksave, quickload and revert work with several vessels; a destroyed root ends at a controllable vessel or at the tracking station. Measured against KSP: body positions over ten years agree to 1.5e-12 of their distance; a stock `Orbit` and the server's propagation agree to under a millimetre over a thousand orbits; the server's Mun flyby and stock's patched-conics solver put both crossings within a millisecond of each other; after a hundred orbits at 10,000x a vessel on rails is where the server's orbit says to within a centimetre, and off rails within 3 m (the root part against the centre of mass). No convention error was found in the ephemeris, the rotation or the Sun's direction. Stand-ins and gaps: a vessel's kind follows from its parts; Recover credits nothing; eclipses by daughter bodies are not modelled; a vessel left flying in an atmosphere is put on a Kepler orbit; the server's patches are not drawn by stock (stock draws its own, which agree); stock's flight-scene Recover button is not routed; there are no maneuver nodes.
6. **Editor.** *Two slices done, in the real game* (`just harness-nova-editor`). A craft is built in stock's editor from any stock part that has a definition, with symmetry; the server holds it as a document (structure, loose subtrees, staging, tank loadout), mints the part ids, stages it by default, loads each tank for the first engine connected to it, serves it as `EDITOR_CRAFT` and takes staging and loadout commands; stock's launch button launches the document. The document has a history (undo and redo behind stock's keys, configuration included) and can be saved to and opened from craft files the server keeps; the editor's craft is rebuilt from the document for an opened file, a structural undo, and a revert to the editor. A copied part starts with its source's configuration. 53 kinds of defined stock part have stood on the pad in craft built this way; methane, hydrogen and hypergolic engines burn with no loadout edited; a solid motor burns from staging to empty whatever the throttle, on whichever vessel it ends up. Seen in the game as well as against the server: re-rooting (the tree turned by stock's own code; the pointer work round it not gone through), Alt-click copies, and the offset and rotate tools. Stand-ins and gaps: no list to open a craft from in the game (the topic is served; stock's Load button is hidden); a structural undo rebuilds the whole craft; no previews, feed marks or decoupler options; no command to delete a craft file; the launch site is the pad only. Not verified: any of it with a mouse, on a GPU.
7. **Component port.** The remaining component kinds from `Nova.Core`, each on the trajectory primitives where they have nonlinear dynamics.
8. **Comms, science, crew, career.**

## 13. Open questions

1. **Ghost vessel representation.** *Answered: stock vessels that are never loaded, with one part entry* (D12, §7).
2. **Minimal stock `Game`.** *Answered.* One `Game` built in memory for each scene entry: sandbox parameters, stock's default scenario modules, and a flight state holding only the vessels to materialise. Three hooks keep stock from needing a file: saving is a no-op, `Game.Updated` is a no-op, and the load the space centre, tracking station and editor do on entry is answered with that `Game` (`plugins/Nova.Client/Patches.cs`).
3. **Frame exchange.** *Answered: no same-frame answer is needed.* Non-blocking with a frame or two of lag holds for staging: the server decides and sends the result, and the frames in between are covered by §5.5. A live reconcile is applied at the start of a physics frame; kinematics are exchanged at the centre of mass with stock's frame motion taken off (§7). Docking is not yet tried in the game.
4. **Atmospheric and landed background vessels.** A landed vessel is held on the surface, turning with its body. For now a vessel left flying is put on the Kepler orbit of its last state: it has no drag, and is destroyed when that orbit reaches the body's radius (terrain is unknown to the server). Stock destroys a vessel on rails below about 1 kPa; whether Nova should do that, model drag, or refuse to leave such a vessel is undecided.
5. **Bodies, and where part data ends up.** Parts are defined in Nova's files and read by the server (D20). Bodies are not: stock's are baked into game assets, so the client reports the body table and the launch site at start, and the server runs on a fixture until it does.
   - A Nova-owned body definition needs, per body: parent and orbital elements, gravitational parameter, radius, sphere of influence, rotation (period, initial angle, tidal lock), an atmosphere model (pressure and temperature curves, depth), terrain height for landed vessels and launch sites (which stock computes from PQS data the server cannot read), and the launch sites themselves. With that the server could check KSP's bodies as it checks parts.
   - Planet packs replace or add bodies inside KSP at start (Kopernicus builds them from its own configs). The report already follows whatever KSP ends up with; a server-side definition would have to read those configs too, or keep taking the table from KSP. Terrain is the hard part either way.
   - *Deferred:* the server as the source of part data *for KSP* (telling it which parts to load, or streaming part data to it lazily). KSP compiles every part prefab at boot from the files it finds; nothing is designed or built for changing that.
   - Whether a definition file that is wrong should refuse every game, as now, or only put that part out of use.
   - The per-file consistency check between what KSP loaded and what the server read was dropped for development; whether it returns before release.
6. **Skipping at high warp.** *Answered* (§6): trajectories are worked out ahead and evaluated, never stepped; background resource simulations lag by a bounded span and catch up in one advance, which is what lets whole cycles be skipped.
7. **Eclipses by daughter bodies** (D9). Not periodic, so they do not fit the day/night schedule; they would be one-off events found within each sunlight window.
8. **What Recover is worth**, once there is career state.
9. **A break-up straight after a switch.** Leaving the flight scene in the same second as stock's vessel-switch animation logs one stock `NullReferenceException` (a UI tween on a destroyed object). Seen once, in a test that destroyed two root parts back to back; a short hold before a server-driven scene change would avoid it.
10. **Critical events in the background, and running ahead** (proposed 2026-12-10; saved, not decided). Today nothing in a vessel's resources limits warp: `WarpLimit.ut` carries only trajectory events of vessels in the bubble, and above 50x a background group may lag by a second of real time (28 hours at 100,000x), so a life-support failure would be noticed that late. Rules the owner has stated for any lagging: a group may lag only while no UI is subscribed to it and nothing else is changing it (either pulls it to the clock, as now), and an event that should stop warp must not be passed.
    - *Proposal: a proven horizon.* Background groups live on the workers (the step after D26) and are simulated *ahead* of the clock. A group simulated to a time with no critical event is safe until then; the clock may advance only to the earliest such horizon over all groups, and a critical event that a worker finds becomes a `WarpLimit` at its time before the clock arrives, like an SOI change. Touching a group discards its run-ahead from that instant. Workers that cannot stay ahead throttle warp: today's backpressure with the sign turned. Nothing is ever undone.
    - *What it reverses.* §6 "Not simulating ahead". That objection (state anchored in the future cannot be shown, saved or materialised at KSP's UT) is met by keeping each group's segments between the clock and its horizon, so its state at the clock can be read off. The hard part is a time inside a cycle skip, which is one event over many periods: re-simulate the part period from the nearest period boundary.
    - *The alternative considered: bounded lag and rollback.* Let groups lag by a bounded span of real time and, when one reports a failure in the past, roll back to it. Not preferred: KSP's clock, every other group that has passed that time, and whatever the player did since would all have to rewind.
    - *Undecided:* which events are critical (first thoughts: life support on a crewed vessel reaching a hazard level; a crewed or probe-controlled vessel losing all power; anything else is a notice without a stop).
