# Nova architecture: simulator server, KSP client

Status: **draft for review** (2026-12-09). Decisions marked *Decided* were agreed in the architecture review; everything else is a proposal. Open questions are collected at the end.

This document replaces the embedded-simulation design described in `CLAUDE.md`. The solver itself is specified separately in [`solver-spec.md`](solver-spec.md).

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
   (client)     (local socket, protobuf)   (Rust: world, solvers,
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
| D8 | Classic fuel lines are out. Tanks can be marked as feeding particular stages. Pipe rate limits are wanted if feasible. | Decided |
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

## 3. Ownership

| State | Owner | Notes |
|---|---|---|
| Resources, component state, hysteresis, thermal state | Server | |
| Comms network, science, archive | Server | World-level; no longer tied to the flight scene. |
| Crew roster, career state, game clock history | Server | KSP holds a mirror where stock needs one (portraits, EVA). |
| Vessel structure (part tree, attachments, staging, configuration) | Server | Changes arrive as client events (decouple, dock, part destroyed) or editor reports. |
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

**Lifecycle.** The Nova mod starts `nova-server` as a child process at game start and stops it at exit. On connect the two exchange a `Hello` carrying protocol version and build id; a mismatch is a hard error shown to the player. If the server dies, the client pauses the game and reports it; recovery is restart and load, never silent continuation.

**Control channel (KSP ↔ server).** A local stream socket carrying length-prefixed protobuf messages, defined alongside the persistence schema in `proto/`. It carries the per-frame exchange, events, lifecycle commands and reconcile directives.

**Topic channel (UI ↔ server).** WebSocket, speaking the topic protocol the UI already uses, so the existing UI and the simulator-as-fixture workflow carry over. The server owns the wire formats. Operations from the UI go to the server on this channel.

Topic frames are protobuf, generated for Rust and TypeScript from one schema (`proto/nova_topics.proto`, D17). The hand-maintained positional-JSON frames are retired. The protocol is specified in `docs/topic-protocol.md` (on the `nova-ui` branch until merged). Topics are cut per vessel subsystem (all tanks on a vessel is one topic), not per part. The UI may also send game-level commands on this channel: quicksave, load, revert, switch vessel.

**Subscriptions.** The UI subscribes to the topics it is displaying; the server sends nothing for topics with no subscriber and never sends whole-world snapshots.

**Event-driven frames.** The simulation's state is already "value, rate, time of last change" (§6 of the solver spec), so that is what goes on the wire:

- A quantity that evolves between events is sent as its value, its rate, the UT they apply from, and its bounds. The server sends a new frame only when the rate changes, which is when the solver produces a new result. The UI computes the current value from its own clock.
- State following a local trajectory (thermal approach, slew, decay) is sent as the trajectory's parameters, on the same basis.
- The clock itself is a topic: UT, warp rate, and the wall-clock instant they apply from. It is sent on change, and the UI extrapolates UT.
- Quantities driven by the player frame to frame (throttle, attitude demand, live thrust) are the exception. They are sent at a capped rate while they are changing and not at all while they are steady.

A vessel with nothing happening therefore produces no traffic, however many parts it has. This replaces the current behaviour of every part emitting three topics at 10 Hz (issue #19).

## 5. Protocol

Message names are indicative; field-level definitions belong in `proto/`.

### 5.1 Per-frame exchange (flight)

Each physics frame the client sends one `FrameInput` and applies the most recent `FrameOutput` it has received. The exchange does not block the frame: outputs lag inputs by at most one frame (20 ms).

`FrameInput`:
- universal time and warp state;
- for each vessel in the bubble: orbit or surface state summary, situation, static pressure, and whether it is packed;
- controls for the active vessel: throttle, attitude demand, RCS translation;
- events since the last frame (§5.2).

`FrameOutput`:
- the UT the server has simulated through;
- for each vessel in the bubble, per part: thrust fraction and gimbal, RCS throttles, reaction-wheel torque authority, mass;
- visual state changes not already on a topic.

Consistency: the server computes propellant consumption from the activity it reports, and the client applies thrust from that same activity, so mass and impulse agree. The lag delays a flameout by one frame; it does not create or destroy propellant.

Attitude allocation (the RCS/wheel/gimbal solve) runs on the server, since it depends on resource availability.

### 5.2 Events (client → server)

- `PartDestroyed(vessel, part)`
- `VesselSplit(vessel, part sets)` — decouple, undock or breakage. The server splits the vessel, mints the new id and replies with the mapping.
- `VesselsDocked(vessel a, port, vessel b, port)` — the server merges and replies with the surviving id.
- `OnRails(vessel, state vector)` — trajectory handoff to the server, which derives the orbit.
- `OffRails(vessel)` — KSP resumes ownership of kinematics. While off rails the client reports state vectors and the server derives the osculating orbit for display and prediction. KSP's own recomputed orbit for that vessel is suppressed (D16).
- `Landed` / `Splashed` / `Crashed`
- Crew: `Eva`, `Board`, `Transfer`.

### 5.3 Commands (client → server)

Game: `NewGame`, `LoadGame(name)`, `Quicksave`, `Quickload`, `SaveAs(name)`.

Flight: `Launch(craft, site, crew)`, `RevertToLaunch`, `RevertToEditor`, `Recover(vessel)`, `Terminate(vessel)`, `SwitchTo(vessel)`, `Stage`.

Editor: `OpenCraft(name)`, `NewCraft`, `StructureChanged(structure)`, `Undo`, `Redo`, `SaveCraft(name)`, `ListCrafts`.

### 5.4 Directives (server → client)

- `Reconcile(desired world)` — see §7.
- `EnterScene(scene)` — after a load or revert.
- `SnapshotRequest(ut)` — see §8.
- `SetOrbit(vessel, orbit)` — for a bubble vessel on rails, whenever its orbit changes (SOI crossing, background burn).
- `WarpLimit(ut, reason)` — an upcoming event the client must not warp through at full rate (SOI crossing, maneuver node, atmosphere entry).

## 6. Time

KSP is the time master whenever the player is in a scene. The server advances the world to the UT in each `FrameInput`.

- **Bubble vessels** are simulated synchronously with the frame stream.
- **All other vessels** may lag. The server reports `simulated_through_ut`; at high warp the world catches up asynchronously instead of inside KSP's frame budget.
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

**Identity.** The server mints vessel ids and part ids. The client writes them into KSP's own id fields (`Part.persistentId`, 32-bit; the vessel id) on the parts and vessels it creates, so KSP, Dragonglass, the server and the UI agree by construction (D18).

## 8. Saves

A save is server state plus a kinematic snapshot for bubble vessels, which only KSP has.

1. The player (or autosave) requests a save.
2. The server sends `SnapshotRequest(ut)`.
3. The client replies with per-part position, velocity and landed state for each bubble vessel at that UT, in the same frame as its `FrameInput`.
4. The server writes the save atomically (temp file, then rename) and reports success or failure to the UI.

The persistence schema stays `proto/nova.proto`. The no-backwards-compatibility rule stays.

Stock persistence that Nova must cover because the stock path is disabled: maneuver nodes, targets, action groups, SAS mode, crew assignments and kerbal type, part temperatures where they matter, and career state.

## 9. Editor

The craft being edited is a document on the server.

- **Configuration** (tank loadout, insulation, decoupler options, staging metadata, tank-to-stage feed marks) is stored only on the server, keyed by part id. The UI edits it through server operations. Previews (ΔV, power budget, mass) come from the server simulating the document, which removes the duplicated physics tables in the UI.
- **Assembly** (pick, attach, symmetry, drag) stays in KSP's editor. After each change the client sends the resulting structure.
- **Part ids** are minted by the server. When the editor creates a part (placement, copy, symmetry), the client asks for an id and attaches it to the KSP part; configuration is keyed by that id and so survives anything KSP does to its own identifiers.
- **Undo and redo** are document history on the server. The client rebuilds the editor craft from the document through the same materialise path.
- **Craft files** are listed, loaded and saved by the server.

## 10. What the KSP mod keeps, replaces and drops

**Keeps from stock:** orbit and patch rendering in map view (fed by the server), rigid-body physics and joints, aerodynamics, the part loader and prefabs, editor assembly, map view and cameras.

**Replaces:** all behaviour modules (with presentation-only modules), staging data, action groups, crew management, R&D and career scenarios, save and load UI.

**Drops from the current mod:** `Nova.Core` as the runtime engine (it becomes the porting reference), the in-KSP solvers and OR-Tools, the always-loaded patches (`FlightGlobals` persistence, `Vessel.Update` / `LateUpdate` replacements), hand-rolled save builders and loaders, in-place quickload state patching, and the five separate vessel builders.

## 11. Testing

- **Server tests** drive `nova-server` through the protocol with a scripted client. Most behaviour is tested here with no KSP.
- **Scripted flights without KSP.** The scripted client includes a stand-in for KSP's physics role: it integrates each vessel as a point mass (or simple rigid body) under gravity and the thrust the server reports, with no collision and no aerodynamics, and sends the same per-frame state the KSP client would. A whole mission (launch, staging, burns, coast, SOI change) then runs in milliseconds against the real server. This is where flight-level behaviour is tested by default; KSP-in-the-loop tests are reserved for what only KSP can show.
- **Solver tests** are invariant-based; see `solver-spec.md`.
- **Adapter tests** run KSP headless through `crates/ksp-harness` (`just harness-smoke`; flight and physics confirmed working on the null graphics device) and assert on materialise, reconcile, events and the frame exchange.
- **UI tests** run the UI against the server in a browser.

## 12. Milestones

1. **Foundations.** *Done 2026-12-09.* CI fixed. Headless KSP harness reaches flight with a scripted check. The `rust-simulator` crates (`nova-sim`, `nova-highs`, `nova-telemetry`) were imported as files onto the `nova-server` branch; the spike branch itself is not merged.
2. **Solver.** Agree the spec; invariant test suite; prototype at station scale; choose the algorithm.
3. **Server skeleton.** Process lifecycle, handshake, control channel, topic channel, save and load of the world. Scripted client with the stand-in physics integrator (§11).
4. **Vertical slice.** One craft with tanks, an engine, a battery and a probe core: launch, fly, quicksave, quickload, revert, all through the server.
5. **Lifecycle.** Staging, split, docking, part destruction, rails handoff, background vessels.
6. **Editor.** Server-side craft document, configuration, undo.
7. **Component port.** The remaining component kinds from `Nova.Core`, each on the trajectory primitives where they have nonlinear dynamics.
8. **Comms, science, crew, career.**

## 13. Open questions

1. **Ghost vessel representation.** Stock vessels with no parts, or driving KSP's orbit and vessel display directly (D12). Needs a spike; the same spike should cover rendering server-supplied flight-plan patches in map view.
2. **Minimal stock `Game`.** What is the smallest stock game and flight-state object that lets KSP move between scenes with its save path disabled?
3. **Frame exchange.** Non-blocking with one frame of lag is proposed. Is there any case (docking, staging) that needs a same-frame answer?
4. **Atmospheric and landed background vessels.** A vessel on rails in orbit follows patched conics. What should the server do with a vessel left flying in atmosphere or parked on a surface when the player leaves?
