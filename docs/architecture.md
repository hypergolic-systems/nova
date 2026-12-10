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
| D2 | The simulator is written in Rust, building on `crates/nova-sim` from the `rust-simulator` branch. | Decided |
| D3 | KSP owns rigid-body physics for vessels in the physics bubble. This is hardcoded; the protocol does not model physics authority. (Longeron is out of scope.) | Decided |
| D4 | The server owns saving, loading, quickload, revert, and vessel construction from a definition. KSP's save functionality is a no-op. | Decided |
| D5 | The editor's craft is a server-side document. Part configuration lives only on the server; assembly stays in KSP's editor and is reported to the server. | Decided |
| D6 | Quickload and revert reconcile the live scene against the server's desired world. An existing part tree whose structure matches is reused, never rebuilt. | Decided |
| D7 | Nova replaces all stock behaviour modules, action groups and career state. | Decided |
| D8 | Classic fuel lines are out. A tank feeds the engines of its own stage and can be marked as feeding particular other stages; a tank that staging discards earlier drains first. Pipe rate limits are wanted if feasible. (`solver-spec.md` §3.5.) | Decided |
| D9 | Eclipses are resolved for the current body and its daughter bodies. | Decided |
| D10 | Closed-loop life support with many resources is in scope; scale target is a station of about a thousand parts. | Decided |
| D11 | The server owns all orbital mechanics, including sphere-of-influence crossings. | Decided |
| D12 | Vessels that are not materialised appear in KSP as ghost vessels with no parts, or by driving KSP's vessel and orbit display directly. | Decided (which of the two: spike) |
| D13 | The server mints part ids, in the editor as well as in flight; the client attaches them to the KSP parts it creates. | Decided |
| D17 | The topic channel is protobuf from a single schema shared by Rust and TypeScript. | Decided |
| D18 | The mod sets KSP's own part and vessel ids from the server's, so Dragonglass's in-game topics and the server's topics use the same ids. Part ids are therefore 32-bit. | Decided |
| D14 | The Nova mod starts and stops the server. Dragonglass is a UI layer and does not manage it. | Decided |
| D15 | Telemetry is subscription-based and event-driven: the server sends a value, its rate and a timestamp when the rate changes, and the UI interpolates in between. | Decided |
| D16 | While a vessel is off rails, KSP's own recomputed orbit is suppressed in favour of the server's, which is derived in f64 from the reported state vectors. | Decided |
| D19 | A vessel's structure is changed by whoever decides the change, and the result travels with it. What the server decides (staging, later undocking and action groups) goes to the client as a directive carrying the resulting vessels; what physics decides (breakage, destruction) comes from the client as events naming the resulting part sets. Neither side works out the other's result (§5.5). | Decided |
| D20 | What a part is to the simulation is defined in Nova's own files, in Nova's own format (TOML), each naming the KSP part it is for: Nova's parts, stock's and third parties' alike. The server reads them. KSP sends no simulation data; it reports what only it has: which parts it loaded, their attach nodes, the bodies and launch sites (§5.6). There is no ModuleManager, and nothing of Nova's is written into KSP's `PART` configs. | Decided |
| D21 | The server chooses the active vessel, always: when the player asks to switch, and when the active vessel ends. KSP follows and never keeps a choice of its own (§5.7). | Decided |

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
| Craft definitions | Server | Fixtures until the editor exists (§9). |
| Trajectory of every vessel on rails, including SOI crossings | Server | Patched-conic propagation; `nova-sim` already has the ephemeris. Applies to bubble vessels on rails too: the client sets their orbit from the server. |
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

Not computed yet: gimbal, RCS throttles and reaction-wheel torque. Attitude allocation will run on the server, since it depends on resource availability.

**Epoch.** Every load, quickload, revert and new game puts the server's world on a new timeline with a new epoch, carried by `Reconcile` (and by the topic channel's clock). A `FrameInput` from an earlier epoch was in flight when the world was replaced: it is answered with an empty output marked `stale` and otherwise ignored. This is what makes a non-blocking exchange safe across a load.

Consistency: the server computes propellant consumption from the activity it reports, and the client applies thrust from that same activity, so mass and impulse agree. The lag delays a flameout by one frame; it does not create or destroy propellant.

### 5.2 Events (client → server)

Carried in `FrameInput`. Each is answered in the `FrameOutput` with a status and the identity (id, structure hash, root part, parts) of every vessel that now exists in place of the one named.

- `PartDestroyed(vessel, part)` — a part with nothing attached beyond it no longer exists. Destroying a vessel's last part ends the vessel. A part that still has parts on it is refused: the client says where those went first.
- `VesselSplit(vessel, part sets)` — a joint broke. Each set is a new vessel; the server mints its id. The vessel's root stays with it.
- `VesselsDocked(vessel a, port, vessel b, port)` — the server merges `b` into `a`.
- `OnRails(vessel, state vector)` — trajectory handoff to the server, which derives the orbit and answers with `SetOrbit`.
- `OffRails(vessel)` — KSP resumes ownership of kinematics. While off rails the client reports state vectors and the server derives the osculating orbit for display and prediction. KSP's own recomputed orbit for that vessel is suppressed (D16).
- `SituationChanged(vessel, situation)` — landed, splashed, flying and so on.
- `VesselDestroyed(vessel)` — the whole vessel is gone (a crash).
- Crew: `CrewEva`, `CrewBoard`, `CrewTransfer`. Defined; not implemented.

### 5.3 Commands (client → server)

Each is answered by exactly one result, in order.

Game: `NewGame`, `LoadGame(name)`, `Quicksave`, `Quickload`, `SaveAs(name)`, and `RequestScene(scene)`: the player asked to change scene, and the server grants it with `EnterScene` and `Reconcile`.

Flight: `Launch(craft, site, crew)`, `RevertToLaunch`, `RevertToEditor`, `Recover(vessel)`, `Terminate(vessel)`, `SwitchTo(vessel)`, `Stage`.

Start-up: `ReportInstall(parts with their attach nodes, bodies, launch sites)`, once, at the first main menu (§5.6).

Editor: `OpenCraft(name)`, `NewCraft`, `StructureChanged(structure)`, `Undo`, `Redo`, `SaveCraft(name)`, `ListCrafts`. Defined; not implemented.

### 5.4 Directives (server → client)

- `Reconcile(epoch, ut, desired world)` — see §7. When the epoch differs from the client's, the client sets KSP's UT from it.
- `EnterScene(scene)` — after a load or revert, and when a requested scene change is granted.
- `SnapshotRequest(id)` — see §8. It carries no UT: KSP is the time master, so the state wanted can only be that of a frame not yet sent. The client attaches the snapshot to its next `FrameInput`.
- `SetOrbit(vessel, orbit)` — for a bubble vessel on rails, whenever its orbit changes (rails handoff, SOI crossing, background burn).
- `Separate(id, vessel, part, impulse, resulting vessels)` — the server has separated a vessel at the joint above `part` (§5.5). The client breaks the joint, applies the impulse and gives the KSP vessels the identities listed.
- `SetActiveVessel(vessel)` — the vessel the player flies has changed (§5.7).
- `WarpLimit(ut, reason)` — an upcoming event the client must not warp through at full rate (SOI crossing, maneuver node, atmosphere entry). Defined; never sent yet.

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

**Nova's definition files.** What a part is to the simulation is in Nova's own files: TOML, one file per part, read strictly (`crates/nova-server/src/defs.rs` documents the format; units are in the key names). A definition names the KSP part it is for and says nothing KSP needs:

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
| A part's title | KSP's `PART` config, read by the server with `crates/ksp-cfg` (through stock's localisation dictionary) |
| That a part exists | KSP's report of what it loaded; before one, the `PART` configs the server read |
| Attach nodes (id, position, orientation, size; per variant where a variant moves them) | KSP's report, from the compiled prefabs; before one, the extracted file |
| Bodies, launch sites | KSP's report; before one, fixtures |

A `PART`'s `mass` is nobody's source: the server states every part's mass to KSP each time it changes, from the definition's dry mass and what the part holds.

**What KSP reports.** At the first main menu the client sends `ReportInstall`: the name of every part KSP loaded with its attach nodes, the bodies, the launch sites. Attach nodes cannot be had from config files alone (some are set from model transforms, some move with the part's variant), so KSP's part loader is the authority and the craft the server stacks are stacked from what it reports. The answer names the parts the server simulates, and the client takes stock behaviour off exactly those.

Nothing is compared byte for byte and nothing refuses a game because the two read different files. The one check: a definition naming a part KSP did not load is left out and reported as a *warning* naming the part and the file, in the answer and in both logs; games proceed. (A hash of every config file was compared at one time; it was dropped for development and may return before release.)

**With no KSP** (`--dev`, tests, UI work in a browser) the server has the definitions, the titles if it was given a GameData directory, and attach nodes from an *extracted* file: what a KSP reported, written out in the same TOML format by `just extract-attach-nodes` and checked in for the stock parts the fixtures use (`crates/nova-server/fixtures/extracted`). A KSP-in-the-loop test fails if that file is stale.

Nova has no parts of its own yet. Seven stock parts have definitions (`data/Parts/Stock`), each marked `stand_in = true`: stock's numbers converted to Nova's units.

### 5.7 The active vessel

Which vessel the player flies is the server's to say (D21). It is in every desired world (`Reconcile.active_vessel`), and between desired worlds it changes by `SetActiveVessel`: a directive of its own because a desired world restates every vessel, and one sent while a break-up is still being reported would be compared with a scene that does not yet have the pieces' ids. The directive is sent after the `FrameOutput` whose event results introduce the vessel it names.

- **The player asks.** Stock's ways of switching (the vessel-switch keys, the map view, the tracking station's "fly") do not switch: the client turns them into `SwitchTo`, and KSP follows when the server grants it. The UI's switch is the same command.
- **The active vessel ends** (its root part is destroyed; it is recovered or terminated). The server chooses, by this rule: the pieces the vessel broke into come before every other vessel; among equals a vessel with a command part comes first, then the most massive, then the lowest id. So the player stays with the wreckage even when nothing in it can be controlled. With no vessel left none is active, and the client leaves the scene as it is; what the player is then offered is not designed, and not exercised in the game.
- **KSP never keeps a choice of its own.** Every physics frame the client makes KSP's active vessel the server's. Stock's own pick of the next vessel after a crash is switched off.

Which vessels are pieces of which is known for the splits of the current timeline only; after a load the rule works from the vessels there are.

## 6. Time

KSP is the time master whenever the player is in a scene. The server advances the world to the UT in each `FrameInput`.

- **Bubble vessels** are simulated synchronously with the frame stream.
- **All other vessels** may lag. The server reports `simulated_through_ut`; at high warp the world catches up asynchronously instead of inside KSP's frame budget. Each vessel has its own resource simulation and clock, which is what allows this. Today every vessel is advanced inside the frame, up to a bound on the events one vessel may process in one frame; a vessel over the bound lags and catches up in the frames that follow.
- **Backpressure.** If the server falls further behind than a threshold, the client lowers the warp rate. The threshold is a tuning value to be measured.
- Long spans are made cheap by the solver's event model and cycle skipping (see `solver-spec.md`), not by coarser steps.
- Because the server owns orbital mechanics, it also owns the events stock KSP uses to limit warp. It announces them with `WarpLimit`; the client enforces them.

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
| Vessel enters or leaves physics range | Add or remove it. The server decides proximity; it knows every trajectory and receives the active vessel's state each frame. |
| Leaving flight | The desired world for KSC, tracking station and editor contains no materialised vessels. |

That last row removes the current behaviour of keeping every vessel's part objects alive in every scene.

**Not in the first version:** reusing the unchanged portion of a vessel whose structure differs, and pooling part objects. Measure quickload on a large save first.

**Ghost vessels.** Vessels in the world but outside the bubble still need orbit lines, map icons and targeting. The desired world lists them separately, with an orbit and no structure. The client represents each either as a stock vessel with no parts or by driving KSP's orbit and vessel display directly; which is cheaper is a spike (§13). Either way a ghost has no part objects and no modules.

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

The craft being edited is a document on the server.

- **Configuration** (tank loadout, insulation, decoupler options, staging metadata, tank-to-stage feed marks; `solver-spec.md` §3.5) is stored only on the server, keyed by part id. The UI edits it through server operations. Previews (ΔV, power budget, mass) come from the server simulating the document, which removes the duplicated physics tables in the UI.
- **Assembly** (pick, attach, symmetry, drag) stays in KSP's editor. After each change the client sends the resulting structure.
- **Part ids** are minted by the server. When the editor creates a part (placement, copy, symmetry), the client asks for an id and attaches it to the KSP part; configuration is keyed by that id and so survives anything KSP does to its own identifiers.
- **Undo and redo** are document history on the server. The client rebuilds the editor craft from the document through the same materialise path.
- **Craft files** are listed, loaded and saved by the server.

## 10. What the KSP mod keeps, replaces and drops

**Keeps from stock:** orbit and patch rendering in map view (fed by the server), rigid-body physics and joints, aerodynamics, the part loader and prefabs, editor assembly, map view and cameras.

**Replaces:** all behaviour modules (with presentation-only modules), staging data, action groups, crew management, R&D and career scenarios, save and load UI.

**Drops from the current mod:** `Nova.Core` as the runtime engine (it becomes the porting reference), the in-KSP solvers and OR-Tools, the always-loaded patches (`FlightGlobals` persistence, `Vessel.Update` / `LateUpdate` replacements), hand-rolled save builders and loaders, in-place quickload state patching, and the five separate vessel builders.

## 11. Testing

- **Server tests** drive `nova-server` through the protocol with a scripted client. Most behaviour is tested here with no KSP. The definitions it runs on are fixtures (`crates/nova-server/fixtures`): ten parts of its own compiled into the server, and an install shaped like stock's with the shipped stand-in definitions (`data/`) and the extracted attach nodes.
- **Config parser tests** read every `.cfg` of a real install (`crates/ksp-cfg/tests/stock.rs`) where one is present.
- **Scripted flights without KSP.** The scripted client includes a stand-in for KSP's physics role: it integrates each vessel as a point mass (or simple rigid body) under gravity and the thrust the server reports, with no collision and no aerodynamics, and sends the same per-frame state the KSP client would. A whole mission (launch, staging, burns, coast, SOI change) then runs in milliseconds against the real server. This is where flight-level behaviour is tested by default; KSP-in-the-loop tests are reserved for what only KSP can show.
- **Solver tests** are invariant-based; see `solver-spec.md`.
- **Adapter tests** run KSP headless through `crates/ksp-harness` (`just harness-smoke`; flight and physics confirmed working on the null graphics device) and assert on materialise, reconcile, events and the frame exchange.
- **UI tests** run the UI against the server in a browser.

## 12. Milestones

1. **Foundations.** *Done.* CI fixed. Headless KSP harness reaches flight with a scripted check. The `rust-simulator` crates (`nova-sim`, `nova-highs`, `nova-telemetry`) are imported as files; the spike branch itself is not merged.
2. **Solver.** *Done, bar the open questions in `solver-spec.md` §9.* The spec, an invariant test suite, a reference solver, a fast solver that matches it and meets the scale targets, and the event-driven time layer with cycle skipping (`crates/nova-solver`). Comms-shaped problems are the known weak case.
3. **Server skeleton.** *Done.* `crates/nova-server`: process lifecycle, handshake, both channels, world, save and load, quickload and revert by reconcile, one resource simulation per vessel on `nova_solver::sim`, propellant reach and drain rank from staging. `crates/scripted-client`: the stand-in for KSP with its point-mass physics, pause and physics warp. Stubbed in the server: proximity (every vessel is in the bubble while in flight), on-rails propagation and SOI crossings, `WarpLimit`, attitude allocation, crew, the editor, eclipses beyond a fixed cylinder shadow, and the body table when no KSP has reported one.
4. **Vertical slice.** *Done, in the real game.* One craft with tanks, two engines, a decoupler, a battery and a probe core: launch, fly, stage, quicksave, quickload, revert, all through the server, with `mod/Nova.Client` as the client and headless KSP in the loop (`just harness-nova`). The server reads part definitions from Nova's own files and takes attach nodes from what KSP reports; it separates vessels itself and tells KSP the result; KSP reports breakage explicitly; the server chooses the active vessel and KSP follows. Stand-ins that remain: the seven stock parts' definitions hold stock's numbers, marked `stand_in`; the one craft is a fixture in the server; the launch site's coordinates are constants in the mod; a vessel's type and crew are not the server's yet. Not handled: separating a vessel that is on rails; part variants (the nodes of each are known to the server, but no craft chooses one, and the client takes the variant module off simulated parts); what the scene does when no vessel is left.
5. **Lifecycle.** Staging, split and part destruction work in the game. Docking is server-side only (the slice has no docking ports); undocking is designed as `Separate` and not built. Rails handoff exists and is not reached by the slice. Background vessels do not exist.
6. **Editor.** Server-side craft document, configuration, undo.
7. **Component port.** The remaining component kinds from `Nova.Core`, each on the trajectory primitives where they have nonlinear dynamics.
8. **Comms, science, crew, career.**

## 13. Open questions

1. **Ghost vessel representation.** Stock vessels with no parts, or driving KSP's orbit and vessel display directly (D12). Needs a spike; the same spike should cover rendering server-supplied flight-plan patches in map view.
2. **Minimal stock `Game`.** *Answered.* One `Game` built in memory for each scene entry: sandbox parameters, stock's default scenario modules, and a flight state holding only the vessels to materialise. Three hooks keep stock from needing a file: saving is a no-op, `Game.Updated` is a no-op, and the load the space centre, tracking station and editor do on entry is answered with that `Game` (`mod/Nova.Client/Patches.cs`).
3. **Frame exchange.** *Answered: no same-frame answer is needed.* Non-blocking with a frame or two of lag holds for staging: the server decides and sends the result, and the frames in between are covered by §5.5. A live reconcile is applied at the start of a physics frame; kinematics are exchanged at the centre of mass with stock's frame motion taken off (§7). Docking is not yet tried in the game.
4. **Atmospheric and landed background vessels.** A vessel on rails in orbit follows patched conics. What should the server do with a vessel left flying in atmosphere or parked on a surface when the player leaves?
5. **Bodies, and where part data ends up.** Parts are defined in Nova's files and read by the server (D20). Bodies are not: stock's are baked into game assets, so the client reports the body table and the launch site at start, and the server runs on a fixture until it does.
   - A Nova-owned body definition needs, per body: parent and orbital elements, gravitational parameter, radius, sphere of influence, rotation (period, initial angle, tidal lock), an atmosphere model (pressure and temperature curves, depth), terrain height for landed vessels and launch sites (which stock computes from PQS data the server cannot read), and the launch sites themselves. With that the server could check KSP's bodies as it checks parts.
   - Planet packs replace or add bodies inside KSP at start (Kopernicus builds them from its own configs). The report already follows whatever KSP ends up with; a server-side definition would have to read those configs too, or keep taking the table from KSP. Terrain is the hard part either way.
   - *Deferred:* the server as the source of part data *for KSP* (telling it which parts to load, or streaming part data to it lazily). KSP compiles every part prefab at boot from the files it finds; nothing is designed or built for changing that.
   - Whether a definition file that is wrong should refuse every game, as now, or only put that part out of use.
   - The per-file consistency check between what KSP loaded and what the server read was dropped for development; whether it returns before release.
6. **Skipping at high warp.** KSP reports time one frame at a time, so the server never sees a span long enough to skip whole orbits in (`solver-spec.md` §9 question 18). Either cycle detection persists across frames or the server simulates ahead of KSP while on rails.
