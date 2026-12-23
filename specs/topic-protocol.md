# Nova topic channel: UI ↔ nova-server

Status: **accepted in outline** (2026-12-10). The owner accepted protobuf (D17), ids set from the server's (D18), per-subsystem topics, and game-level commands on this channel. Remaining open questions are in §12.

This document specifies the WebSocket protocol between the UI and `nova-server`. The schema is [`proto/nova_topics.proto`](../proto/nova_topics.proto); where this text and the schema disagree, fix one of them.

It replaces the old mod's positional-JSON frames with a single shared schema; no compatibility is owed to the old format.

## 1. Scope

The UI has two data sources.

| Source | Carries | Transport |
|---|---|---|
| nova-server | Everything the simulation owns: clock, vessels, structure, resources, component state, comms, science, crew, career. Player operations. | This protocol. |
| KSP, through Dragonglass | What only KSP has at frame rate: attitude, surface and orbital velocity, altitude, camera, part screen positions. Scene routing. In-scene effects such as part highlighting. | Dragonglass's existing channel, unchanged. |

A view may use both. The two agree on vessel and part ids (§12, Q1).

## 2. Finding the server

The Nova mod starts the server (D14) and tells the UI where it is by publishing a Dragonglass topic:

- Topic name `NovaServer`, wire `[url, token]`, for example `["ws://127.0.0.1:47123/topics", "9f2c…"]`.
- Published once the server is listening, and again if the server is restarted on a different port. An empty `url` means there is no server.

For development in a browser the address comes from the page URL instead: `?nova=ws://host:port/path`.

The server listens on the loopback interface only, at the path `/topics` (any other path is answered 404). Any web page open in a browser on the same machine can reach a loopback WebSocket, so the server requires the `token` in `Hello` and also checks the `Origin` header of the WebSocket handshake, refusing with 403:

- no `Origin` header: allowed (not a browser);
- `http://` or `https://` on `localhost`, `127.0.0.1` or `[::1]`, any port: allowed (a page served from this machine);
- anything else: refused, unless the mod named it when starting the server (`nova-server --allow-origin <origin>`, repeatable). The origin of Dragonglass's page in CEF has to be passed this way if it is not a loopback HTTP origin.

A server started with `--dev` accepts any token and any origin.

## 3. Transport and framing

- One WebSocket. Binary messages only; a text message is a protocol error.
- **Protocol errors close the connection.** A text message, a message that does not decode, an empty `ClientMessage`, anything before `Hello`, a second `Hello`, `Subscribe` with `sub = 0` or no topic: the server closes the socket and logs why. It does not answer. The client reconnects by §4.3. A client message larger than 1 MiB is a protocol error.
- Each message from the UI is exactly one `ClientMessage`. Each message from the server is exactly one `ServerMessage`, which holds an ordered list of `ServerEvent`.
- **A `ServerMessage` is atomic.** The client applies all its events in order before any view observes the result. The server puts everything that follows from one cause (one solver result, one command, one timeline reset) in one message, so a view never sees half of it.
- Encoding is protobuf (§10). No length prefix is needed: WebSocket messages are already delimited.
- There is no compression and no batching window. Messages are small and local.

## 4. Connection

### 4.1 Handshake

1. The client opens the socket and sends `Hello { protocol, client, token }`. `protocol` is the numeric value of `PROTOCOL_VERSION_CURRENT` in the schema.
2. The server replies with `Welcome { protocol, build, instance, server_time }`, or with `Reject { reason, message, protocol, build }` and closes.
3. The client sends nothing else before `Welcome`.

The version is compared for equality on both sides. There is no negotiation. The UI bundle and the server ship in the same release, so a mismatch means a broken install: the client shows `message`, stops, and does not reconnect until it is given an address again. A `Welcome` carrying a different `protocol` is treated the same way.

`instance` is unique per server process start. It is informational.

After `Reject` the server closes the socket.

### 4.2 Server-clock offset

All server timestamps (`server_time`) are seconds on the server's monotonic clock (it counts from process start), not wall-clock time. The client estimates `offset = server_now − local_now`:

- `Welcome.server_time` gives the first sample, using the time `Hello` was sent.
- The client sends `Ping { nonce }` immediately after `Welcome` and then every 5 s. The server answers `Pong { nonce, server_time }`.
- Each round trip gives `offset = server_time − (sent + received) / 2`. The client uses the sample with the shortest round trip among the last eight.

On one machine the error is well under a millisecond. The mechanism exists so that a browser on another machine (development over a tunnel) also works, and so nothing depends on two processes agreeing about wall-clock time.

### 4.3 Reconnect

A connection has no resumable state. When the socket closes:

- The client retries after 250 ms, doubling to a ceiling of 2 s, resetting after a successful handshake.
- Commands awaiting a result fail with a local `disconnected` error. They are never resent.
- The simulation clock is frozen at its current UT (§6.1).
- Every topic keeps its last data for display, marked **stale**.
- After the next `Welcome` the client subscribes again to every topic it still holds, with new subscription ids, and the server answers each with a full state. That replaces the stale data. A delta is never merged into stale data.

If the address changes (§2) the client drops the old socket and connects to the new one without waiting.

The server treats a client it has heard nothing from for 30 s as gone and closes the socket (the client pings every 5 s). It also drops a client that is not reading: each connection has a bounded send queue. The client closes a socket on which three consecutive pings went unanswered.

## 5. Topics

### 5.1 Addressing

A topic is `TopicRef { kind, id }`. `kind` is a `TopicKind`; each kind has a fixed **scope** that says what `id` is (a `uint32`):

| Scope | `id` | Defined | Planned (indicative) |
|---|---|---|---|
| World | 0 | `CLOCK`, `SESSION`, `VESSELS`, `BODIES`, `EDITOR_CRAFT` (§5.4), `CATALOG` (§5.5: resources, insulation tiers, parts), `CRAFT_FILES` (§5.6), `LAUNCH_SETUP` (§5.12), `EDITOR_AERO` (§5.14) | `SCIENCE_ARCHIVE`, `CREW_ROSTER`, `CAREER`, `SAVES`, `EDITOR_PREVIEW` |
| Vessel | vessel id | `VESSEL_STRUCTURE`, `VESSEL_TANKS`, `VESSEL_POWER`, `VESSEL_ORBIT`, `VESSEL_STAGING` (§5.7), `VESSEL_COMMS`, `VESSEL_PROPULSION` (§5.8), `VESSEL_THERMAL` (§5.9), `VESSEL_CREW` (§5.10), `VESSEL_SCIENCE` (§5.11), `VESSEL_CONTROL` (§5.13), `VESSEL_STRESS` (§5.15), `VESSEL_LEGS` (§5.16) | `VESSEL_SUMMARY` |
| Part | part id | none | `PART_DETAIL` (one part's full component state, for an inspector) |

Ids are 32-bit unsigned integers minted by the server, and are also KSP's own ids for the same vessel or part (architecture D18), so they can be used directly with Dragonglass's in-game topics. Zero is never an id; where an id may be missing (`Session.active_vessel`, `PartNode.parent` of the root, `TopicAbsent.successor`) zero means none. Ids are never reused within a timeline. A revert rewinds the id counters with everything else, so the same events replayed after a revert mint the same ids.

**Granularity.** Vessel topics are cut by subsystem, not by part. A panel subscribes to one topic for the vessel, and the topic lists only the parts that have that subsystem. This is the fix for issue #19, where each of six panels subscribed to three topics for every part. Subsystem topics are *keyed* by part id and send deltas (§5.3), so a change to one part costs one entry, not the vessel.

`VESSEL_POWER` lists, per part, its battery (charge as a ramp, capacity, rate limit) and its electrical devices (kind, power now, rated power, whether it is wanted to run, and what it could give now). A device's power is constant between events, and on a vessel the batteries' rates sum to the devices' powers (`design/power.md`).

- *Batteries.* Each battery's rate limit (`max_rate`); the batteries together (`VesselPower.bus`, `BusCharge`: capacity, the low-charge alarm's level and whether it is raised, POW-7), in every power frame, delta or not.
- *Devices.* A kind each (`PowerDeviceKind`) for lights, RTGs and cryocoolers among the others; `GENERATOR` is a constant generator. For every device what it could give now (`available_power`: for a solar panel its rating times the strength of the sunlight it is in and its layout's share, POW-10, POW-11, and nothing in shadow; for any other its rating); for a panel that unfolds its `deploy` (`Deploy`, `DeployState`: state, position as a ramp, whether it retracts); for an RTG its output when new and expected loss over a Kerbin year (`RtgDecay`); for a fuel cell its manifold (`Manifold`: level ramp, capacity, refilling), whether its heat holds it back (`held_back`, §5.9), and the fractions of the batteries' total at which its controller starts and stops it (`start_below`, `stop_above`).
- *Commands.* `SetSolarDeployed`, `SetAntennaDeployed`, `SetAntennaRelay`, `SetLight` (POW-23) and `SetLowChargeAlarm` (the alarm's level, POW-7) act on vessels in flight (`SetAntennaRelay` with `vessel = 0` also configures relay mode on the editor's craft document, COMM-18).

`VESSEL_COMMS` lists a vessel's path-to-home summary (reachability, first-hop peer label, rate/ceiling, SNR/floor, bottleneck rate, slowest hop, direct SNR/rate/ceiling) and each antenna's radio figures, deploy state, relay mode, tripped/originating state and current electrical draw (`design/comms.md`, COMM-16); each probe core's store of commands (what it holds as a ramp, capacity, what arrives, its decay, whether it is the vessel's) whether the vessel has authority, and where it comes from (`authority_source`: `pilot`, a kerbal who can fly at Flight Controls; `store`, the primary core's store; `unlimited`, a core with no store; empty for none) (`design/command.md` CMD-8); and its Remote Consoles, in bytes a second: what the pilots at them generate (`remote_budget`), what its own store takes of that on board (`remote_onboard`), and the broadcast of the rest as offered and as delivered (`remote_broadcast_offered`, `remote_broadcast_delivered`). Never sent as a delta.

**The fleet.** A `VESSELS` entry is what a fleet list shows of a vessel: its name, kind (probe, ship, debris: the server's to say), situation (KSP's seven), the body it is at (index into `BODIES`, and the name), an orbit summary (apoapsis and periapsis above the body's radius, period, inclination, eccentricity; absent for a vessel on the ground; apoapsis and period absent for an orbit that does not come back), part count, crew, launch UT, whether the server holds its trajectory (`on_rails`) and whether KSP has its parts in the scene (`materialised`). An entry is resent when one of these changes: for a vessel on rails that is at an orbit event (a handoff, a sphere-of-influence change), never as it goes round. `BODIES` is the body table KSP reported (fixtures until it has): static, sent once.

`VESSEL_ORBIT` is where a vessel is going (§6.6).

A vessel whose resource simulation has stopped (solver-spec §6.6) says so in its `VESSELS` entry (`VesselSummary.fault`); its topics then show nothing flowing.

Static data does not ride on dynamic topics. Display names, units, densities and tier tables belong in `CATALOG`, sent once, which is what removes the tables duplicated in the UI (issue #22).

### 5.2 Subscribing

- `Subscribe { sub, topic }`. `sub` is a non-zero number chosen by the client, unique among its live subscriptions on this connection. (A `Subscribe` that reuses a live `sub` replaces that subscription. A connection may hold at most 4096.)
- The server answers every `Subscribe` promptly with either `TopicData { sub, delta: false, … }` (the topic's full state) or `TopicAbsent { sub, reason, successor }`.
- `Unsubscribe { sub }`. The server sends nothing further for `sub`. The client ignores anything already in flight for a `sub` it has released, which is why ids are not reused for a different topic.
- The server sends nothing for topics with no subscription, and never sends unsolicited state.

A subscription to something that does not exist is valid and stays registered. If the entity comes into existence (it is created, or a quickload restores it) the server sends `TopicData`. If a subscribed entity ceases to exist the server sends `TopicAbsent`. The client therefore never needs to retry, and the server needs no "pending" special case: every subscription is in one of two states, present or absent.

The client library shares one wire subscription among any number of local subscribers to the same topic and releases it, discarding the data, when the last one leaves. There is no client-side cache of topics nobody is watching.

### 5.3 Frames

`TopicData { sub, delta, payload }`:

- `delta = false`: the payload is the complete state and replaces what the client holds.
- `delta = true`: the payload is merged into what the client holds. Only keyed topics send deltas. The merge rule is the same for all of them: each entry replaces the entry with the same key or is added; each key in `removed` is deleted. Entries are replaced whole; there are no field-level patches.

`payload` is a `oneof`. Each `TopicKind` has exactly one payload case; the client discards a frame whose case does not match the subscription.

The server sends a frame when the state changes, and only then (§6).

### 5.4 The editor's craft: `EDITOR_CRAFT`

Status: **stable for the staging stack and the tank loadout** (2026-12-13). The staging stack and the tank loadout editor (ui-design §6, §8) read it and send its commands.

The craft being built is a document on the server (architecture §9). KSP's editor reports assembly to the server; everything else about the craft, staging first of all, lives only in the document. A UI draws the document from this topic and changes it with the commands below. It does not read stock's staging, and stock's staging stack is hidden in the editor.

**Addressing.** `TopicRef { kind: EDITOR_CRAFT, id: 0 }`: world scope, because one document is open at a time. `TopicAbsent { UNKNOWN }` while none is: before the editor has been entered in this game. The document stays open (and the topic live) after a launch and through the flight, since reverting to the editor returns to it; a UI shows it only in the editor scene (`SESSION.scene`).

**Frames.** Never a delta. The whole payload is resent whenever `revision` changes, which is on every change to the document: assembly in KSP, a staging command, a loadout, a new name. It is also resent, under the same `revision`, when `unsaved` or `saved_file` change (a save, a file deleted or renamed): do not drop a frame because its revision is the one already held. A revert to the editor replaces the timeline (§6.5) and re-answers the subscription with the document as it was launched.

```
EditorCraft {
  revision                 // uint64; changes with every change
  name                     // the craft's name as KSP's editor has it
  root                     // part id of the craft's root; 0 while the craft has no parts
  parts:  [CraftPart]      // the craft only: root first, parents before children
  stages: [CraftStage]     // firing order: stages[0] fires first
  loose_parts              // how many parts are detached (not listed)
  launchable, problem      // whether Launch would be accepted; if not, why (display text)
  undo_steps, redo_steps   // how far UndoCraft and RedoCraft can go from here
  description              // what the player wrote about the craft
  unsaved                  // it differs from what was last saved or opened (below)
  saved_file               // the craft file it was last saved to or opened from; "" if none
}
CraftPart {
  id, parent               // part ids (D18: also KSP's persistentId); parent 0 for the root
  name, title              // definition name; display title
  stage                    // CraftStage.id it is in; 0 if in none
  stageable                // it does something when its stage fires (may be put in a stage)
  engine, decoupler, command   // what it is, for the icon; more than one may be set
  symmetry: [part id]      // the rest of its symmetry group that is in the craft
  tanks: [LoadoutTank]     // its loadout, a tank each: resource, capacity (L), tier, amount (L in it at launch)
  dry_mass                 // kg, tanks empty
  tank_volume              // litres its tanks divide; 0 for a part with no tank
  tank_holds: [resource]   // the only resources its tank may be given; empty: any fluid
  tanks_uninitialised      // its tank has nothing in it and nobody has chosen a loadout
  propellants: [{resource, fraction}]   // an engine: what it burns, shares by volume (sum 1)
  solid_motor              // an engine that burns its own grain and ignores the throttle
  tank_engines: [part id]  // a tank: the engines that draw from it, the server's choice first
  tank_loaded_for          // a tank: the engine it was last loaded for; 0 once loaded by hand
  tank_fixed               // a tank whose contents its definition fixes
  leaves_with              // the stage that drops it, as a stage number (last stage 0); -1: none
  tank_feeds: [number]     // a tank: other stages it is marked as feeding (stage numbers)
  max_thrust, isp          // an engine: newtons at full throttle; seconds (vacuum). 0 otherwise
  shape: {key: value}      // a part whose shape the player sets: the dimensions set, by key; the rest are its definition's defaults
  seat_titles: [title]     // a part with seats: one per seat of PartInfo.seats, in seat order; "" is untitled (Passenger)
  has_leg, legs_extended   // whether it is a landing leg, and whether it is out at launch (EDIT-38)
}
CraftStage {
  id                       // stable while the stage exists; never 0; never reused in a document
  parts: [part id]         // craft parts in the stage, in the order they were put there
  loose_parts              // detached parts holding a place in this stage (not in `parts`)
}
```

What a UI can rely on:

- **Firing order is list order.** `stages[0]` fires first. There are no stage numbers on the wire; a UI that wants stock's numbering shows `stages.length - 1 - index`.
- **A stage is its id, not its position.** Ids survive reordering, so they are the key for rendering and for drag and drop. A stage id is never zero and is not reused within a document.
- **Every staged part is in exactly one stage**, and `CraftPart.stage` agrees with the `CraftStage.parts` that lists it. Only `stageable` parts are ever in a stage. A stageable part with `stage = 0` never fires.
- **A stage can show no parts:** one the player added and has not filled (`parts` empty, `loose_parts` 0: `RemoveStage` takes it), or one whose parts are all detached at the moment (`loose_parts` > 0: `RemoveStage` refuses). Launching skips empty stages. A stage that loses its last part to a staging command, or to that part being deleted, disappears; an added stage stays until removed or until it has been filled and emptied.
- **Detached parts are not in the craft.** A subtree the player has pulled off and holds (or has put down unattached) is in neither `parts` nor any `CraftStage.parts`; `loose_parts` counts them. They keep their ids, their configuration and their place in the staging order, and reappear with all three when re-attached. A part's id and configuration end only when the part is deleted.
- **New parts arrive already staged.** The server gives a stageable part a default place the first time it is part of the craft (stock's rule: an engine fires before the decoupler above it drops it; with `k` decouplers between a part and the root, an engine goes `2k` stages from the end of the order and a decoupler `2k + 1`, stages being added at the front as needed). After that only commands move it.
- **Tanks start empty and are loaded for their engine.** A tank the player is to fill joins the document *uninitialised*: `tanks` empty, `tanks_uninitialised` set. When the craft comes to connect an engine to it, the server loads it for that engine (the engine's `propellants`, in their proportions, filling `tank_volume` under plain insulation, every tank full) and clears the flag, in the same frame as the change that connected them. That happens once: a tank that has a loadout, from an engine or from the player, is never loaded again by the server, whatever is attached or removed afterwards. Details:
  - *Connected* means the engine draws from the tank under the rule a flight uses (solver-spec §3.5): both leave the craft with the same stage, or the tank is marked as feeding the engine's stage. It follows the staging order, so a staging command can connect an engine to a tank as well as an attachment can.
  - Where engines that burn different things come to an empty tank in the same step, it is loaded for the one that fires first (then the first in craft order).
  - Only engines load tanks. A tank reached only by a fuel cell or a thruster stays uninitialised until the player loads it. A solid motor loads no tank.
  - A part whose definition fixes what it holds (`tank_fixed`; the definition's `fixed_contents` key: a solid motor's grain, a monopropellant or xenon tank) is never uninitialised and holds that from the start, full.
  - An uninitialised tank launches empty. That does not stop a launch: `launchable` stays true. (The part's own `tanks_uninitialised` is all that says so: there is no list of things to know before launch; `design/tanks.md` TANK-30.)
  - **What a UI needs to offer engine loading** is on the tank: `tank_engines` are the engines that draw from it, in the server's order of preference (the first is the one automatic loading would choose, and `LoadTanksForEngine` accepts exactly these); `tank_loaded_for` is the engine it was last loaded for, zero once the player has set its loadout by hand or that engine has left the craft; `tank_fixed` marks a tank whose contents the definition fixes, which should be offered neither engine loading nor another resource.
  - **Nothing automatic touches a tank the player has touched.** Any `SetTankLoadout` that is not `automatic` (a capacity, a resource, an insulation tier, a starting amount, or no tanks at all) makes the tank volume the player's; from then on only the player's own commands change it.
- **A tank starts with its `amount`.** `LoadoutTank.amount` is the litres in the tank when the craft is launched, from 0 to `capacity`; it is always stated, in frames and in `SetTankLoadout`. The craft's mass at launch is the sum of `dry_mass` and of `amount × Resource.density` over its tanks, exactly (the server launches the vessel with those amounts, and `CraftFileSummary.loaded_mass` is the same sum). Keeping a tank's fill fraction when its capacity or tier changes is the UI's to do: it sends the whole loadout. So is keeping a tank's tier when it is given another resource.
- **Three kinds of tank volume with no tanks.** `tanks_uninitialised`: nobody has loaded it, and the server will. Neither that nor `tank_fixed`, with `tanks` empty: the player emptied it; it launches empty and the server leaves it alone. A part with no tank has `tank_volume` 0.
- **Stage numbers.** `leaves_with` names the staging event that takes a part off the craft by the number of stages that fire after it (stages that hold no part of the craft do not count); the parts nothing drops have -1. Parts with the same number share propellant: a tank feeds the engines with its own number, and those of the numbers in its `tank_feeds`. A decoupler cuts the joint on its explosive node, so one mounted upside down stays with the root side and has the root side's number. A number is a position in the firing order, not a stage id: after the stages are reordered a mark means whatever stage now has that number.
- **Symmetry is information, not behaviour.** `symmetry` lists a part's counterparts so a UI can draw and move a group as one; the server moves exactly the parts a command names.

**Commands** (§8; `UNAVAILABLE` while no document is open). `SetPartStage`, `MoveStage`, `AddStage` and `RemoveStage` act on the document when their `vessel` is zero, and on that vessel's stages in flight otherwise (§5.7). Positions are indices into `stages` as it is when the command is processed. Use stage ids and part ids from the latest frame; a command naming one that has since gone is `UNKNOWN_TARGET` and changes nothing. The frame showing the result precedes the `CommandResult` in the same message, so no optimistic state is needed.

| Command | Effect | Refusals |
|---|---|---|
| `SetPartStage { parts, stage }` | Moves the parts to the end of an existing stage, in the order given. | `UNKNOWN_TARGET`: a part or the stage is not in the document. `REFUSED`: a part is not stageable. `INVALID_ARGUMENT`: no parts, a part named twice, no target. All or nothing. |
| `SetPartStage { parts, new_stage_at }` | Inserts a new stage at that position (0: first to fire; `stages.length`: last) and moves the parts into it. | As above; `INVALID_ARGUMENT` for a position beyond `stages.length`. |
| `SetPartStage { parts, unstaged }` | Takes the parts out of the order: they never fire. | As above. |
| `MoveStage { stage, to }` | Moves a stage so that its index is `to` afterwards (0 to `stages.length - 1`). | `UNKNOWN_TARGET`, `INVALID_ARGUMENT`. |
| `AddStage { at }` | Inserts an empty stage at `at` (0 to `stages.length`). Its id is in the frame that precedes the result. | `INVALID_ARGUMENT`. |
| `RemoveStage { stage }` | Removes an empty stage. | `REFUSED` if it holds parts, detached ones included (`loose_parts`). |
| `SetTankLoadout { parts, tanks }` | Divides the tank volume of every part named the same way into the tanks given, each starting with its `amount`. All of the parts or none, so a symmetry group changes in one command. No tanks: the tank volume is emptied, by the player's choice. | `REFUSED`: a part has no tank volume, the tanks do not fit, a resource its tank cannot hold, a resource that is not a fluid (`Resource.fluid`). `INVALID_ARGUMENT`: unknown resource, bad number, an amount below nothing or above the tank's capacity, no parts. |
| `SetTankLoadout { parts, automatic }` | *Automatic* (no tanks): the tank volume is uninitialised again, so it is loaded at once, full, for an engine that draws from it if one does, and is empty otherwise; a part with fixed contents holds its definition's again. | As above; `INVALID_ARGUMENT` with any tanks. |
| `SetTankFeeds { parts, stages }` | Marks the tank of every part named as feeding these stages (stage numbers as `leaves_with` gives them; -1: the parts nothing drops), in place of the marks it had; an empty list removes them. A part's own number is dropped from the list. A mark that connects an engine to an unloaded tank loads it. One step of history. All or none. | `REFUSED`: a part has no tank; no part of the craft leaves with a stage named. `INVALID_ARGUMENT`: a number below -1, a stage named twice, no parts. |
| `LoadTanksForEngine { parts, engine }` | Balances the tank of every part named for an engine that draws from it: the engine's propellants in its proportions, filling the volume. A resource already in the tank keeps the insulation tier the player gave it and stays as full as it was (the same fraction of its new capacity), a new one gets plain insulation and is full, and the capacities are what fits with that insulation counted; resources the engine does not burn go. `engine` 0: the engine the server would choose (the first to fire). Otherwise that engine. All or none. | `REFUSED`: a part has no tank; no engine draws from it; the engine named does not, is not an engine, or is a solid motor; the tank cannot hold what the engine burns. `UNKNOWN_TARGET`, `INVALID_ARGUMENT` as above. |
| `SetPartShape { part, dims }` | Sets dimensions of a part whose shape the player sets (`PartInfo.shape`; `design/payloads.md` PAY-3, PAY-7): `dims`, by key, merged into what the part has. One step of history. KSP is told the part's whole shape and redraws it; the part's attach nodes are where the shape puts them. | `UNKNOWN_TARGET`: no such part in the document. `REFUSED`: the part has no shape. `INVALID_ARGUMENT`: a key that is not one of its dimensions, or a value outside its range, naming the dimension. All or nothing. |
| `SetSeatTitle { part, seat, title }` | Titles one seat of a part (`design/crew.md` CREW-13, `design/editor.md` EDIT-69). The title is trimmed; empty or "Passenger" (any case) leaves the seat untitled. One step of history. A new part's seats are titled by their consoles (Flight Controls and Remote Console "Pilot", Engineering Console "Engineer"). | `UNKNOWN_TARGET`: no such part in the document. `REFUSED`: the part has no seats. `INVALID_ARGUMENT`: a seat the part does not have; over 64 characters or a control character. |
| `UndoCraft`, `RedoCraft` | One step back in the document's history, or forward again (below). KSP's editor is told separately and rebuilds its craft to match. | `REFUSED`: no step to take (`undo_steps`, `redo_steps`). |
| `NewCraft` | A new, empty document replaces the open one; its history starts afresh. | `UNAVAILABLE` unless the game is in the editor. |
| `SaveCraft { name }` | Saves the craft (not its detached parts) as a craft file, replacing one of that name; empty `name`: the craft's own. The `CRAFT_FILES` frame precedes the result (§5.6). | `INVALID_ARGUMENT`: not a name (empty, over 120 characters, control characters, a leading or trailing space). `REFUSED`: no parts. |
| `OpenCraft { name }` | Opens a craft file as the document, replacing the open one: every part gets a new id, and the history starts afresh. | `UNAVAILABLE`: not in the editor; no file of that name. |
| `RenameCraft { name }` | Renames the craft in the editor. KSP's editor is told and shows it in its own name field. No file is touched. Not a step of history. | `INVALID_ARGUMENT`: not a name a craft file could have (as `SaveCraft`). |
| `SetCraftDescription { description }` | Sets the craft's description (saved with it, listed in `CRAFT_FILES`); KSP's description field shows it. Not a step of history. | `INVALID_ARGUMENT`: over 2000 characters, or a control character other than a line break. |
| `DeleteCraftFile { name }`, `RenameCraftFile { name, to }` | Craft files (§5.6). | §5.6. |
| `EditorAction { kind, arg, part }` | What only KSP's editor does (below). Passed on to KSP; `OK` once it has been. | `UNAVAILABLE`: not in the editor, or KSP is not connected. `INVALID_ARGUMENT`: no such kind, or an argument it does not take; a `PICK_PART` that names no part, or a part the catalogue does not have (named by its title where KSP has one, else as given). `REFUSED` for `LAUNCH` while the craft cannot be launched, with `problem`'s reason. |

**The editor's toolbar.** Nova draws the editor's toolbar; stock's is not shown. What it does to the document is the commands above (`UndoCraft`, `RedoCraft`, `NewCraft`, `OpenCraft`, `SaveCraft`, `RenameCraft`, `SetCraftDescription`). What only KSP's editor can do is `EditorAction`, which the server checks and passes on to KSP as the control channel's `EditorAction` directive; KSP carries it out with stock's own editor actions, as a click on stock's button would. The kinds: `TOOL` (`arg` an `EditorTool`: place, offset, rotate, re-root), `SYMMETRY` (`arg` 0 one step more, 1 one step fewer), `SYMMETRY_METHOD` (radial and mirror, one for the other), `ANGLE_SNAP` and `COORDINATE_SPACE` (each on or off, whichever it is not), `LAUNCH` (the document, onto the launch pad, the one site (`design/editor.md` EDIT-32), as stock's Launch button, under the rules of `LaunchMission` with no payload chosen (§5.12): a launcher is refused, a payload craft goes without its adapter; the scene changes when the launch is made), `EXIT` (to the space centre), `PICK_PART` (`part` a part's name from `CATALOG`: a new one of it in the player's hand, as a click on its icon in stock's parts list; while a part or a subtree is held that click throws it away and picks nothing up, as stock's does) and `DISCARD_HELD` (throw away what is held, as a click on the background of stock's parts list). `part` is for `PICK_PART` only; KSP is passed it for no other kind. Neither touches the document: a part enters it when stock's editor attaches it and the structure report says so. Which tool, symmetry, snap and coordinate space the editor has, and which part is in hand, is KSP's visual state: the UI reads it from KSP (Dragonglass's `NovaEditorState` topic), not from this channel.

**History.** Every change to the craft is one step of the document's history, whichever side made it: a part placed, moved or deleted in KSP's editor, a staging command, a loadout. `UndoCraft` and `RedoCraft` (and Ctrl-Z and Ctrl-Y in KSP's editor, which send the same thing) walk it, and what comes back is exact: the parts under their ids, their configuration, the stages under their ids in their order.

- A step is a change to the *craft*: its parts, their configuration (loadouts with their starting amounts, feed marks), the staging order. What only concerns detached parts (one taken from the parts list and held, put down, deleted), the craft's name and its description are not steps and are not undone.
- A detached part stays as it is through an undo, unless the craft that comes back has that part: then the detached one is gone.
- The history holds the last 64 steps; a step older than that is forgotten, and `UndoCraft` beyond it is `REFUSED`. A new change after an undo discards what could have been redone.
- It belongs to the open document and is not saved: `NewCraft`, `OpenCraft` and a loaded game start it afresh. A revert to the editor brings the document back with the history it had at launch.
- `revision` moves on with every step in either direction; it never goes back.

**Unsaved.** `unsaved` is the server's answer to "would Save write something no file holds?". It is true when the craft has parts and either nothing has been saved or opened since the document began (a new craft, entering the editor, a new or loaded game), or the file it was last saved to or opened from has been deleted, or the craft is no longer what it was at that save or open: its parts with their poses, their configuration, the staging order, its name, its description. Detached parts do not count: they are not saved. It is a comparison, not a dirty bit: undoing back to the saved craft, or making the same craft again by other steps, clears it. `SaveCraft` under any name makes the open craft saved (`saved_file` is that name; the craft keeps its own). A revert to the editor compares the craft that comes back with what was saved, as files are not rewound. An empty editor is never unsaved.

**Whether a loadout fits** is one rule, the definition loader's: the sum over the tanks of `capacity × (1 + volume_penalty of its tier)` is at most the part's `tank_volume`. The penalties are in `CATALOG` (§5.5), so a UI can check before it sends.

**Messages are for the player.** A `REFUSED` result's `message`, and `problem`, name parts by title and never carry an id ("TD-12 Decoupler does nothing when staged"; "the stage still holds 2 detached parts; move them to another stage first"). A UI may show them as they are.

Dragging one part out of a stage that holds only it into a new stage is one command (`new_stage_at`); the emptied stage goes in the same step, and `new_stage_at` is counted before it goes.

**Previews.** The server burns the document stage by stage on its own simulation and puts each stage's delta-v and thrust-to-weight on it (`CraftStage.preview`), for the conditions the player chose (`design/staging.md` STAGE-62: vacuum, the launch site, or a body's sea level; set by a command, not part of the document or its file, and named on the frame), and each part's rated electrical figures (`CraftPart.rated_power`, `battery_capacity`) and their sums (`EditorCraft.power_budget`) on the frame; `preview_problem` says why there is no burn. `EditorCraft.thermal_budget { made, rejected_vacuum, rejected_sunlit, coolant_j, evaporators }` is the craft's rated heat against its cooling, in watts and joules (`design/thermal.md` THERM-9); how long the coolant lasts is `coolant_j` over what `made` has beyond `rejected_sunlit`. Rated figures use the device kinds of `VESSEL_POWER` and also `REACTION_WHEEL` and `ION_ENGINE`, which appear in rated figures only. Previews are recomputed when the document changes (its revision), not per frame (`design/staging.md` STAGE-29, STAGE-62, `design/power.md` POW-28).

The craft's poses are not on the topic: KSP draws the craft, and a UI that highlights a part uses Dragonglass with the same part id. Decoupler options (`design/staging.md` STAGE-12) are not designed on the wire (§12, Q4).

### 5.5 The catalogue: `CATALOG`

`TopicRef { kind: CATALOG, id: 0 }`. What things are, for display and for checking a choice before sending it. Static: sent on subscribing, and again only if the definitions in use change (KSP reporting its install at the main menu).

```
Catalog {
  resources:  [Resource { name, abbreviation, density (kg/L), cryogenic, boiloff_per_second, fluid,
                          insulation: [ResourceInsulation { tier, stages: [CoolingStage] }] }]
  insulation: [Insulation { tier, volume_penalty, cooling_max_stage, name, abbreviation, boiloff_fraction: [..] }]   // indexed by InsulationTier
  parts:      [PartInfo { name, title, ..., group }]
  groups:     [PartGroup { key, title, children: [PartGroup] }]   // the categories, in display order
}
CoolingStage { boiloff_per_day, power_per_litre, heat_per_litre }
```

`Resource.name` is the key used everywhere a resource is named (`LoadoutTank.resource`, `Tank.resource`, `CraftPart.tank_holds`). `cryogenic` is `boiloff_per_second > 0`. `fluid` says a tank that takes any fluid can be loaded with it; it is declared by the resource's definition, and is false for electric charge and for solid propellant (which only a tank built for it, `tank_holds`, holds).

**Insulation and cryocoolers.** A tank of a cryogenic resource loses `capacity × boiloff_per_second` under plain insulation. Its tier changes that, and may add a cooler:

| Tier | Room it takes | Loss, cooler off | Loss, cooler at each stage | Cooler |
|---|---|---|---|---|
| MLI | 0 | 100 % | | none |
| Heavy MLI | 5 % | 10 % | | none |
| Broad-area cooling | 5 % | 10 % | 1 % | one stage, 20 % of Carnot |
| Zero boil-off | 10 % | 10 % | 1 %, then 0 | two stages: the broad-area cooler, then one at 10 % of Carnot |

These are `Insulation.volume_penalty` and `Insulation.boiloff_fraction` (index 0: the cooler off). What a cooler draws depends on what it cools: the heat leaking in through plain insulation is `boil-off × density × latent heat`, the cooler removes the share between its tier's passive and active losses, and it does so at its fraction of the Carnot coefficient between the resource's boiling point and 280 K. Hydrogen at 20 K therefore costs far more per watt removed than oxygen at 90 K.

A UI needs none of that arithmetic. `Resource.insulation` gives, for each tier and each stage a tank of that resource can be set to (index 0: off), the fraction of the tank's capacity lost per day (86 400 s) and the cooler's electrical power and heat in watts per litre of capacity: multiply by the tank's capacity. A resource that cannot be cooled (its definition gives no boiling point and latent heat) has only the stage-0 entry under every tier.

A cooler is an electrical device on the vessel's bus (`PowerDeviceKind` `CRYOCOOLER`, one device per part with cooled tanks). Short of power, it runs at the fraction of its power it gets (`Tank.cooler_power` against `cooler_rated_power`), and the tank's loss lies that far between the tier's cooled and uncooled figures. Coolers are served after the avionics (`design/power.md` POW-18): in a shortage the avionics have their power first, and the coolers share what is left with the rest of the second class, each getting the same fraction of what it asks. Its heat (`heat_per_litre`, `Tank.cooler_heat`: power in plus heat lifted) goes on the vessel's heat bus; a saturated heat bus throttles the cooler as a shortage of power does (`design/tanks.md` TANK-14).

A tank is launched with its cooler at its highest stage; `SetTankCooling` sets the stage in flight, naming the part and the tank's index in its tank volume (`Tank.index`). `cooling_max_stage` is zero for a tank that cannot be cooled whatever its tier.

**Part definitions.** `parts`, every part the server simulates as `PartInfo`: title, dry mass, whether it commands or decouples, tank volume, rated electrical figures and battery, and for an engine `EngineInfo` (class, vacuum thrust and specific impulse, gimbal range, propellants by volume, solid or not). For a parts-list popup (ENG-22, EDIT-36); the hover itself is not on the topic.

**Seats.** A crewed part has `PartInfo.seats`, in seat order, each `SeatInfo { console, remote_command_bytes_per_s }`: `console` is `flight`, `engineering`, `remote`, or empty for a plain seat; the rate is what a pilot at a Remote Console generates, 0 for any other seat (`design/crew.md` CREW-8, `design/command.md` CMD-9). A seat is addressed by its index everywhere.

**Shapes.** A part whose shape the player sets (the Payload part and the Payload Adapter, `design/payloads.md`) has `PartInfo.shape`: its kind (`payload`, `adapter`) and each dimension as `ShapeDim { key, min, max, default_value }`, in key order. The unit is in the key (`diameter_m`, `mass_kg`); a `_fraction` is of another dimension (a taper's length of the part's length, its end diameter of the part's diameter). A UI checks a value against the range before sending `SetPartShape`.

**The parts' tree.** `groups` is the editor's tree of parts as `data/Parts/groups.toml` designs it: categories, their sections and the sections' subsections, each list in display order. A node's `key` is the full path of keys from its category down, joined by `.` (`tanks.1-25m`, `propulsion.vacuum.hydrolox`), so a UI never builds one. Every part is in exactly one node with no children: `PartInfo.group` is that node's `key`.

### 5.6 Craft files: `CRAFT_FILES`

`TopicRef { kind: CRAFT_FILES, id: 0 }`. The craft files of the save being played (EDIT-61), for a list a player opens a craft from. Never a delta: the whole list, by name, resent when a file is written, renamed or deleted.

```
CraftFiles { crafts: [CraftFileSummary { name, parts, stages, dry_mass (kg), loaded_mass (kg), description, saved_at,
                                         payload_slots, adapters, adapter_diameter (m) }] }
```

- A craft's `name` is its key: `SaveCraft` and `OpenCraft` name a craft by it. Any name a player might type is one (the server writes what a file system would not take as `%XX` in the file's name).
- A file holds the craft and no identity: its parts are numbered 1 to n, and opening it gives every part a new id. Detached parts are not saved.
- KSP's own Load button and craft browser are not shown in the editor: a craft is opened from a list drawn from this topic. (The list is Nova's open dialog, opened from the editor's toolbar; ui-design §7.3.)
- `payload_slots` counts the craft's Payload parts, `adapters` its Payload Adapters, and `adapter_diameter` is the adapter's diameter when there is exactly one (0 otherwise): a launcher has `payload_slots` > 0, a payload craft `adapters` = 1 and `payload_slots` = 0 (`design/payloads.md` PAY-2). The Launch dialog's lists are drawn from them.
- `loaded_mass` is the craft as it would be launched: `dry_mass` and what its tanks start with. `saved_at` is when the file was written, in seconds since 1970-01-01 UTC (the file's modification time; 0 if the file system does not say). A list can be sorted by it.
- **`DeleteCraftFile { name }`** deletes a file; the frame without it precedes the result. Not undoable. The open document is not touched; if that was the file it was last saved to or opened from, it is unsaved from then on (`EditorCraft.unsaved`, `saved_file`). `INVALID_ARGUMENT`: not a name; `UNKNOWN_TARGET`: no file of that name.
- **`RenameCraftFile { name, to }`** gives a file another name, keeping its craft, its description and `saved_at`. Nothing is replaced: `REFUSED` if there is already a file `to`. `UNKNOWN_TARGET`: no file `name`; `INVALID_ARGUMENT`: either is not a name. `to` equal to `name` changes nothing. The open craft is not renamed (`RenameCraft` is for that); its `saved_file` follows the file.
- Both work in any scene. Neither is on the control channel: stock's editor has no way to ask for them.
- A picture of each craft, its cost, VAB or SPH, and other games' crafts: `design/editor.md` EDIT-21, EDIT-22, EDIT-61.

### 5.7 A vessel's staging: `VESSEL_STAGING`

`TopicRef { kind: VESSEL_STAGING, id: vessel }`. A vessel's stages still to fire, in firing order, and which fires next (`design/staging.md` STAGE-40), in the editor's shapes, so that one staging stack draws the editor's document and a vessel in flight. Never a delta: resent whole when the vessel's stages change: a stage fired, a separation, a break-up, a docking, a reorder.

```
VesselStaging {
  vessel
  stages: [CraftStage]     // still to fire: stages[0] fires next; loose_parts always 0
  next                     // the id of stages[0]; 0 when nothing is left to fire
  preview_problem          // why the stages have no figures; "" otherwise
  burning: StagePreview?   // what is burning now, to the moment the next stage would fire
}
```

- **A stage is its id.** It keeps its id while it exists, through reorders, separations and break-ups (each piece of a vessel keeps the ids of the stages it takes with it); a stage that has fired is gone. Ids are never 0 and not reused on a vessel. A stage's parts are the vessel's part ids; what they are (title, engine, decoupler) is on `VESSEL_STRUCTURE` and `CATALOG`.
- **A stage can be empty**: one the player added in flight and has not filled. It stays until it is removed, or filled and emptied, through separations and break-ups (a piece takes none of it). Firing it does nothing.
- **A part whose stage has fired** (an engine lit, a decoupler released) is in no stage still to fire and is put in none: `SetPartStage` naming it is `REFUSED` ("LV-T45 Engine has already fired").
- **Figures** (`CraftStage.preview`) are the editor's (§5.4, STAGE-29), from a burn of the vessel as it is now on the server's simulation: what is burning already burns until the next stage would be fired (those figures are no stage's: that stage has fired), then each stage fires in order and burns. They are for the conditions the player chooses (STAGE-62), as the editor's are; in flight the thrust-to-weight ratio is against gravity where the vessel is. They are worked out when the stages change and when a UI subscribes, not as propellant burns.
- **What is burning** (`burning`, STAGE-60) is the first part of that burn: what the ignited engines give from now until the next stage would be fired, at full throttle: its delta-v, its thrust-to-weight now and its burn time. It is no stage's, so it has no id. Absent when no ignited engine has propellant to burn. Because it changes as propellant burns, the frame is sent again while an engine is burning, at most once a second, and once more when the last one stops.
- **Commands.** The editor's four staging commands with `vessel` set: `SetPartStage { parts, stage | new_stage_at | unstaged, vessel }`, `MoveStage { stage, to, vessel }`, `AddStage { at, vessel }`, `RemoveStage { stage, vessel }`, by the rules and with the refusals of §5.4 (STAGE-41), positions being indices into `VesselStaging.stages`. The frame showing the result precedes the result. `UNKNOWN_TARGET`: no such vessel, or a part or stage that is not on it (a stage that has fired). `REFUSED`: a vessel the player cannot command (one with no command part, such as debris), named by its name. A part that is not stageable is refused as in the editor.
- **Feed marks stay with their stages** (STAGE-21): a tank marked as feeding a stage goes on feeding that stage whatever number a reorder gives it, and a mark whose stage is removed names none and feeds nothing (STAGE-42). Marks themselves do not change in flight.
- The order a reorder makes is the one the next `Stage` fires and the one the resource simulation drains by (solver-spec §3.5).

### 5.8 A vessel's engines: `VESSEL_PROPULSION`

`TopicRef { kind: VESSEL_PROPULSION, id: vessel }`. Every engine on the vessel and what it is doing (`design/engines.md` ENG-20), and the vessel's throttle. Never a delta: resent whole when an engine's state or thrust changes, the throttle moves, or the vessel's stages or structure change.

```
VesselPropulsion {
  vessel
  engines: [EngineStatus { part, state, thrust, rated_thrust, solid, shut_down }]   // in part order
  throttle                 // 0 to 1, as the server holds it
}
```

- **State** (ENG-20): `OFF` (not ignited: its stage has not fired; or shut down, `shut_down`), `IDLE` (ignited, the throttle at zero), `BURNING` (giving thrust), `FLAMED_OUT` (thrust asked and none given: no propellant reaches it, ENG-16). An engine gives thrust exactly when it is `BURNING`. A solid motor (`solid`, ENG-13) ignores the throttle.
- `thrust` is what it gives now and `rated_thrust` its vacuum rating at full throttle (ENG-6), both in newtons. A part's title is on `VESSEL_STRUCTURE`.
- **`SetEngineRunning { part, running }`** shuts an ignited engine down or starts it again (ENG-11): nothing is consumed and there is no limit; a shut-down engine ignores the throttle, is saved so, and burns again when started. `UNKNOWN_TARGET`: not an engine. `REFUSED`, naming the part by title: a solid motor (ENG-13), an engine whose stage has not fired, a vessel with no command part. An engine already as asked is left as it is. The frame showing the change precedes the result.
- What propellant an engine can still reach (ENG-21) is not on it yet.

### 5.9 A vessel's heat: `VESSEL_THERMAL`

`TopicRef { kind: VESSEL_THERMAL, id: vessel }`. What makes heat on the vessel, where it goes, how warm its coolant is and how hot its RTGs are (`design/thermal.md` THERM-6). Never a delta: resent whole when any of it changes.

```
VesselThermal {
  vessel
  rtgs: [RtgThermal { part, heat, passive, outlet, held: Ramp, thermal_mass, max_temp_c, max_passive, max_outlet }]
  radiators: [RadiatorStatus { part, rejecting, capacity, pump, out, deploy?, rated }]
  coolers: [CoolerHeat { part, tank, heat, wanted }]
  made, rejecting, capacity          // the heat bus's totals
  coolant?: CoolantStatus { litres, capacity, cold: Ramp }
  evaporators: [EvaporatorStatus { part, on, cooling, rated, litres_per_s }]
  fuel_cells: [FuelCellHeat { part, heat, held_back }]
}
```

- Watts, joules and °C. An RTG's temperature is `held` (joules, a ramp the client evaluates at the clock's UT) over `thermal_mass`.
- A radiator's `capacity` is its rating where the vessel is: in sunlight or shadow, and in the air about it (THERM-2); `rated` is its best, the greater of its vacuum and one-atmosphere figures. `max_passive` is likewise what the RTG can shed in that air. The vessel's `capacity` is what the radiators that are out could reject.
- **The totals balance**: `made` = `rejecting` + the sum of the evaporators' `cooling` + what the coolant takes in, which is the rate at which `coolant.cold` falls (negative while the coolant is cooled; nothing with no coolant). `made` is what goes on the bus now: every fuel cell's `heat`, every cooler's `heat`, every RTG's `outlet`. An RTG's `heat` is all its waste heat, and what it sheds by itself (`passive`), warms itself with or loses at its limit is not in `made`. `rejecting` is the radiators' alone.
- `coolant` is absent with no ammonia aboard. `capacity` is the joules it takes from cold to warm (THERM-7), and `cold` the joules of room left, a ramp from `capacity` (cold) to nothing (all warm): how warm it is, is 1 − `cold` / `capacity`. The ramp's rate is constant between frames, and a frame is sent when it changes.
- While an evaporator runs, the capacity goes down in steps of 1 % of what the tanks can hold (THERM-8), and each step sends a frame with the new `litres`, `capacity` and `cold`, all three of one moment. So `litres` is up to a step more than the tanks hold; the amount in the tanks is `VESSEL_TANKS`'.
- A cooler giving less than `wanted` is held back by too little radiator capacity or power (TANK-14).
- A fuel cell is `held_back` when it is on, has its reactants, gives less than its rating though a load goes short or a battery would take more, and nothing on the loop has room for its heat (POW-14). A cell that is off, out of reactants or simply not needed is not. The server reads it off the simulation's solution; a client never works it out from the totals. `VESSEL_POWER` has the same flag on the cell's device.
- **`SetRadiatorDeployed { parts, extended }`** extends or retracts folding radiators (THERM-3). `UNKNOWN_TARGET`: not a folding radiator. `REFUSED`: retracting one that cannot be retracted. One already where asked, or moving, is left as it is.
- **`SetEvaporator { parts, on }`** switches evaporators on or off, on vessels in flight (THERM-8). `UNKNOWN_TARGET`: not an evaporator. One already as asked is left as it is. Every part named is checked before any is changed.

### 5.10 A vessel's crew: `VESSEL_CREW`

`TopicRef { kind: VESSEL_CREW, id: vessel }`. Each part with seats, and each of its seats in seat order, empty ones included: its title (empty for untitled, shown as Passenger), its console (`flight`, `engineering`, `remote`, or empty for a plain seat) and the kerbal in it, if any (`design/crew.md` CREW-7). Never a delta: resent whole when the vessel's parts or crew change. `VesselSummary.crew` counts the kerbals.

```
VesselCrew { vessel, parts: [CrewPart { part, seats: [CrewSeat { title, console, kerbal?: CrewMember { name, trait, veteran, gender } }] }] }
```

### 5.11 A vessel's science: `VESSEL_SCIENCE`

`TopicRef { kind: VESSEL_SCIENCE, id: vessel }`. Each instrument (whether it is on, the body and layer the vessel is in, and per layer the fidelity aboard and at home), each data storage (capacity, what its files take, the files), and the file on its way home with how much has gone, as a ramp of bytes (`design/science.md` SCI-9). Never a delta: resent whole when any of it changes.

- **`SetExperimentEnabled { part, experiment, enabled }`** switches an instrument's experiment (`"atm-profile"`) on or off (SCI-4, SCI-6). Switched on, what is stored of the subject it observes now, not yet complete, is discarded. `UNKNOWN_TARGET`: no such part or experiment.

### 5.12 Setting up a launch: `LAUNCH_SETUP`

`TopicRef { kind: LAUNCH_SETUP, id: 0 }`: world scope. The launch the Launch dialog is setting up (`design/payloads.md` PAY-18; `ui-design.md` §7.8). `TopicAbsent` until a `SetLaunchDraft`; resent whole when the draft changes, when the craft files change, and, for the editor's document, when the document changes; absent again once a mission is launched or the draft is cleared (the dialog closed).

```
LaunchDraft { launcher, payloads: [craft file name], name, crew: [SeatPick], set_crew }
  // launcher: a craft file's name; "" is the editor's open document.
  // payloads[i]: the craft file for slot i; "" is none. name: the vessel's; "" is default_name.
  // set_crew: the player has chosen the crew, and it is exactly `crew` (none: an uncrewed launch);
  //   false: the server's suggestion (CREW-14), and `crew` is not read.
SeatPick { slot, part, seat, kerbal }
  // slot 0: the launcher; n: payload slot n-1. part: the part's id in that craft's document or file.
  // seat: its index. kerbal: a name; "" leaves the seat empty.
LaunchSetup {
  draft                    // as the server holds it, slots filled in (PAY-21)
  launcher_title
  slots: [LaunchSlot]      // one per Payload part, in slot order (PAY-2)
  default_name             // the launcher's title; with one payload, "<payload> on <launcher>" (PAY-15)
  stages: [CraftStage]     // the composed vehicle's, in firing order, each with its preview; `parts` empty
  mass                     // kg at launch; stages empty and 0 while it cannot be composed
  launchable, problem      // whether LaunchMission would launch it; if not, why (display text)
  seats: [LaunchSeat]      // every seat of the composed vehicle: titled seats first, then untitled, each in part and seat order
  available: [RosterKerbal { name, trait, veteran }]   // who can be picked: alive and in no vessel, in roster order
}
LaunchSeat {
  slot, part, seat         // as SeatPick names it
  part_title, payload      // the part's title; the payload craft's title, "" for the launcher's
  title, console           // the seat's title ("" untitled); "flight", "engineering", "remote" or ""
  kerbal                   // who sits there: the player's choice, or the suggestion while set_crew is false; "" for nobody
  warnings: [text]         // what is odd about it, never refusing (CREW-15); the first row also carries the vehicle's own
}
LaunchSlot {
  slot, position           // index; "top" (on a stack node) or "side" (on a surface)
  diameter, length, rating_kg   // the Payload part's contract
  craft                    // the craft file chosen; "" if none
  mass_kg                  // its mass at launch without its adapter; 0 if none
  outside: [Outside { part (title), metres }]   // its parts outside the envelope (PAY-17)
  adapter_diameter, interface_mismatch          // its adapter, and whether it is not the node's size
  node_diameter            // m: the stock diameter of the size of the node the Payload part is on; 0 on a surface
}
```

- The checks of a slot (`mass_kg` against `rating_kg`, `outside`, `interface_mismatch`) never make `launchable` false (PAY-17). An empty slot does ("Payload 2 has no craft", PAY-13); so does a Payload part or Payload Adapter that would go up in the composed craft ("Kerbal X carries a Payload Adapter", PAY-13); so does a craft chosen that is not a payload craft, or a file that cannot be read, named by its name.
- The stages' figures are the editor's preview (§5.4, *Previews*) of the craft as composed.
- **The crew** (`design/crew.md` CREW-2, CREW-14, CREW-15). A pick naming a seat the vehicle does not have is dropped. A draft that changes a slot's payload drops that slot's picks, even those sent with it, and suggests its seats again from the kerbals the other picks leave; the other slots' picks are kept where their seats still exist. Another launcher clears `crew` and `set_crew`. `draft` shows the result. A pick of a kerbal who is unknown, dead or not available, or one kerbal in two seats, makes `launchable` false with the reason, naming the kerbal ("Jebediah Kerman is not available"). The warnings never do.

| Command | Effect | Refusals |
|---|---|---|
| `SetLaunchDraft { draft }` | Sets the launch being set up; with no `draft`, clears it, and `LAUNCH_SETUP` goes absent (the dialog sends this as it closes). With a launcher other than the draft's, each slot the draft leaves empty is filled with the craft last launched in it from that launcher in this server session (PAY-21; not saved). The frame precedes the result. | `INVALID_ARGUMENT`: more than 1024 payloads. |
| `LaunchMission { draft }` | Launches the mission: the launcher with a payload craft in each slot, composed into one vessel (`design/payloads.md` PAY-9), named `name` or `default_name`, on the launch pad, its crew as the draft says (`set_crew`), or the server's suggestion; the game goes to flight. From the space centre a launcher craft file becomes the editor's document, as `OpenCraft` would open it, so that `RevertToEditor` opens it (PAY-16). | `UNAVAILABLE`: not in the space centre or the editor. `REFUSED`, with `problem`'s reason: it cannot be launched; nothing changes. |

### 5.13 A vessel's attitude control: `VESSEL_CONTROL`

`TopicRef { kind: VESSEL_CONTROL, id: vessel }`. The vessel's SAS and RCS switches, its reference frame, the part it is controlled from, whether it is in control, and its attitude authority (`design/control.md` CTL-24). Never a delta: resent whole when a switch, the mode, the frame, the control point or whether it is in control changes, and when its authority changes; authority changes frame to frame (an engine throttling, a centre of mass moving as tanks drain) and is sent as a player-driven quantity (§6.4).

```
VesselControl {
  vessel
  sas, sas_mode            // SAS on or off (CTL-7); its mode, HOLD (CTL-8)
  rcs                      // RCS on or off (CTL-11)
  frame                    // SURFACE or ORBIT (CTL-25): what SAS and the navball measure against
  control_point            // part id (CTL-12)
  in_control               // CTL-1 (POW-20)
  torque_pos, torque_neg   // N·m about pitch, yaw, roll, each way; all >= 0 (CTL-5)
  force_pos, force_neg     // N along right, ventral (KSP's "down"), forward, each way; all >= 0; zero with RCS off
}
```

- The axes are the control point's (CTL-12).
- **`SetSas { vessel, on }`** switches SAS on or off (CTL-7); switched on, it holds the attitude the vessel has then (CTL-9). **`SetRcs { vessel, on }`** switches RCS (CTL-11). Both are saved with the vessel and act on any vessel in flight, the flown one or another; a switch already as asked is left as it is. `UNKNOWN_TARGET`: no such vessel. The frame showing the change precedes the result.
- **`SetReferenceFrame { vessel, frame }`** puts the vessel in `frame` (CTL-25), on any vessel in flight. The choice stands until the vessel next passes the height at which its frame switches by itself, which also resends this topic. `UNKNOWN_TARGET`: no such vessel. `INVALID_ARGUMENT`: no such frame.

### 5.14 The editor's aerodynamics: `EDITOR_AERO`

`TopicRef { kind: EDITOR_AERO, id: 0 }`: world scope. The aerodynamic analysis of the craft open in the editor (`design/aero.md` AERO-19) at a flight condition the player chooses, in the air of the launch site's body. `TopicAbsent { UNKNOWN }` while no document is open, as `EDITOR_CRAFT` is. Never a delta: resent whole when the document or the condition changes, and never twice for the same document and condition (a save, which changes only `unsaved`, sends nothing here). It is also resent under the same `revision` when what it is worked out from changes without the document's revision moving (a new or opened document starts its revisions again; KSP reporting a part's shape; the launch site's body): do not drop a frame because its revision is the one already held. It is worked out on those changes, never per frame.

```
AeroCondition { mach, altitude_m, alpha_deg }   // altitude above the body's radius; no sideslip
EditorAero {
  revision                 // the EditorCraft.revision it is of
  condition                // the condition it is at
  lift_n, drag_n, lift_over_drag   // at the condition's α; L/D 0 where there is no drag
  drag_area: [MachPoint { mach, drag_area_m2 }]   // drag over dynamic pressure at α 0, at each Mach knot
  area: [AreaPoint { x_m, area_m2 }]              // cross-section along the craft, nose first
  stall_angle_deg, stalls, stall_of_body          // the α of greatest lift, 0° to 90°
  margins: [StageMargin { stage, com_start_m, com_end_m, cop_m, margin_start, margin_end }]
  trimmed, trim_alpha_deg  // level flight at the condition; the α the derivatives and modes are at
  derivatives: AeroDerivatives
  modes: [AeroMode { name, real, imag }]
  reference: AeroReference { area_m2, chord_m, span_m }
  problem                  // why there are no figures; "" if there are (display text)
  unshaped_parts: [part id]   // parts with no shape, left out of the body
}
```

- **The same as flight** (AERO-15). The model is the one the craft flies on once launched: its parts as they are launched (a panel, folding radiator or antenna that unfolds is folded), its shape the parts' meshes. The air is the server's for the launch site's body at `altitude_m` (density, speed of sound, temperature), gravity the body's there. Lift and drag are taken about the first stage's centre of mass at ignition.
- **Lengths** are metres from the nose along the craft's main axis. Forces are newtons, areas square metres, angles degrees.
- **Margins** (AERO-14): one per stage of `EditorCraft.stages` that fires, in firing order (`stage` its id; a craft with no stage has one, stage 0, of the craft as launched). The centre of mass when the stage has fired (after what it drops) and when its propellant is spent, as the editor's burn (§5.4, *Previews*) finds them; the centre of pressure at the condition's Mach number and α 0; the margin `(cop − com) / length`, positive where the craft is stable.
- **Stall.** `stalls` is false, and the angle 0, where the lift still rises at 90°. With no wing on the craft (`stall_of_body`), the angle is where the body's own lift peaks, not a wing's stall.
- **Trim, derivatives and modes.** `trimmed` says whether some α within ±30° makes lift carrying the first stage's weight at ignition; `trim_alpha_deg` is that α, or the condition's where there is none. The derivatives (against α and β per radian, against the non-dimensional rates `p̂ = pb/2V`, `q̂ = qc/2V`, `r̂ = rb/2V`, and against Mach) and the linear modes (eigenvalues in s⁻¹, one of each complex pair; stable where `real < 0`) are at that α, on `reference`: the wings' area, mean chord and span, or with no wing the largest section and the craft's length.
- **No figures** (`problem`, every figure zero and every list empty): the craft has no parts; no part of it has a shape; the launch site's body has no atmosphere ("Eve has no atmosphere" names the body); the craft cannot be burnt stage by stage (the reason `EditorCraft.preview_problem` gives). A part with no shape is listed in `unshaped_parts` and the rest has its figures.

| Command | Effect | Refusals |
|---|---|---|
| `SetAeroCondition { condition }` | Sets the condition the analysis is at, for this server session: not part of the document or its file, not saved. The default is Mach 0.5, 1,000 m, 5°. The frame precedes the result; a condition that is already set sends no frame. | `INVALID_ARGUMENT`, and nothing changed: no condition; a Mach number outside 0 to 25; an altitude below 0 or above the top of the launch site's body's atmosphere; an angle of attack outside −90° to 90°. The message says which, in the player's terms ("Mach 30 is outside 0 to 25"). |

### 5.15 A vessel's joint stress: `VESSEL_STRESS`

`TopicRef { kind: VESSEL_STRESS, id: vessel }`. The joints of the vessel that carry a tenth of their strength or more (`design/vessels.md` VES-2), each the joint between a part and its parent, named by the part on the child's side. Never a delta: resent whole when a joint comes over a tenth, drops back under it, or one of its shares moves by more than 0.02. Loads change every physics step, so it is a player-driven quantity (§6.4): at most 20 frames a second of real time while it changes, none while it is steady; a change held back by that is sent all the same, in the next frame.

```
VesselStress {
  vessel
  joints: [JointStress { part, force, torque }]   // in part order; empty while no joint carries a tenth
}
```

- **The shares** are of the joint's strength (1: it breaks), smoothed over 0.1 s: `force` the larger of tension and shear, `torque` the larger of bending and torsion. Compression is not counted: it never breaks a joint.
- They are the same numbers KSP is sent for the bars it draws on the parts (`nova_control.proto`, `PartOutput.gauge`), so the UI and the bars never disagree.

### 5.16 A vessel's landing legs: `VESSEL_LEGS`

`TopicRef { kind: VESSEL_LEGS, id: vessel }`. What each landing leg is doing, what it bears and how much of its travel is used (`design/landing-legs.md` LEG-17). Never a delta: resent whole when a leg's state changes, or a figure moves by more than 0.02 of its range; like §5.15 at most 20 frames a second of real time while it changes, and none while the vessel stands.

```
VesselLegs {
  vessel
  legs: [Leg { part, state, extended, position, down, load, strength, pressed, travel }]   // in part order
}
```

- **State**: `FOLDED`, `EXTENDING`, `RETRACTING`, `OUT`, or `STALLED` (asked to move and held: by its load, by the ground, or for want of power). `extended` is what was last asked for, which is what a control offers the opposite of; `position` how far it is, 0 folded to 1 out.
- `down`: its foot is on the ground. `load` (N, along the leg) is of `strength`; `pressed` (m) is of `travel`.
- **`SetLegs { vessel, extended, parts }`** extends or retracts the named legs, or with no parts all of the vessel's (LEG-1). It names the state wanted, never a change: a leg already asked for it is left as it is, and one on its way the other way turns back. `UNKNOWN_TARGET`, and nothing changed: no such vessel, a vessel with no legs, or a named part that is not a leg of it.
- **`SetLegsAtLaunch { parts, extended }`** sets whether legs of the editor's document are out at launch (EDIT-38): one step of history. `UNKNOWN_TARGET`: a part that is not a landing leg.

## 6. Time-varying values

### 6.1 The clock

`CLOCK` is a topic like any other, except that the client library subscribes to it for the life of the connection.

```
Clock { ut, rate, paused, server_time, epoch }

server_now = local_now + offset
ut(now)    = ut + (paused ? 0 : rate) × max(0, server_now − server_time)
```

- `rate` is UT seconds per real second: 1 at normal speed, the warp factor under warp. `paused` overrides it. `rate` is kept while paused so the UI can show the warp setting.
- `paused` is true whenever UT is not advancing, whatever the reason: the game is paused; no KSP client is connected to the server; or the timeline has just been replaced (§6.5) and the server holds its clock while KSP rebuilds the scene. In the last case `ut` is the UT of the restored world, so the UI shows the loaded time at once and holds it until the clock runs again.
- A server whose clock its control client steps (`--lockstep`, for tests) is not paced by real time: between two steps UT stands for as long as the client likes. Its `Clock` is therefore always `paused`, `rate` still the warp setting, and a frame after every step states UT exactly. Nothing is extrapolated, so a view shows the same values however late it is read. With no control client `paused` means what it does on any server.
- The server sends a `Clock` frame when `rate`, `paused` or `epoch` changes, and whenever the UT this formula would give has drifted from the true UT by more than a tolerance. The server is the master clock (architecture D30, §6); its ticks are paced from the wall clock and a late tick slows the game rather than skipping a step, so `rate` should be the rate actually achieved, and drift corrections are expected. Tolerance: §12, Q4.
- On a new `Clock` frame the client simply uses it. UT may step slightly; it is not slewed.
- `max(0, …)`: a frame stamped slightly in the client's future (offset error) holds its `ut` until the client catches up, instead of running UT backwards.
- Before the first `Clock` frame UT is unknown. While the connection is down UT is frozen at its last value.

### 6.2 Ramp

A quantity that is linear in UT between events (every store level; solver-spec §6.1) is sent as:

```
Ramp { ut, value, rate, min?, max? }

v(t) = clamp(value + rate × max(0, t − ut), min, max)
```

- `rate` is in units per second of **UT**. Warp and pause need no special handling: they change how fast `t` moves, not the frame.
- The server sends a new frame when `rate` changes, which is when the solver produces a new result. Each frame restates `value` at its own `ut`, so error does not accumulate across frames.
- **Bounds.** When a store empties the solver fires an exact event and the server sends `rate = 0`. Until that frame arrives the client would overshoot; clamping to `min`/`max` prevents it. A bound that is not sent does not clamp. While pinned at a bound the effective rate is zero, and a client showing the rate should show zero.
- **No backward extrapolation.** For `t < ut` the value is `value`: the frame's rate did not apply before its `ut`. This occurs only briefly, when the server is ahead of the client's clock estimate.
- **Late frames.** Under high warp the server may be behind (`simulated_through_ut`, architecture §6) and a frame may arrive with `ut` well in the client's past. The formula is still right: the client was extrapolating the old rate and now steps to the corrected value.
- With UT unknown the client shows `value`.

### 6.3 Approach

State following a first-order law (thermal lag; solver-spec §6.3) is sent as:

```
Approach { ut, value, target, tau }

v(t) = target + (value − target) × exp(−max(0, t − ut) / tau)
```

`tau ≤ 0` means constant. Exponential decay is `target = 0`. A linear slew with clamp is a `Ramp`. The server sends a new frame when `target` or `tau` changes.

### 6.4 Player-driven quantities

Throttle, attitude demand and live thrust change frame to frame and have no law to extrapolate. They are sent as plain values on their topic, at no more than 20 Hz while changing and not at all while steady. The client may smooth them for display.

### 6.6 Orbits

`VESSEL_ORBIT` follows the same principle as a `Ramp`: the server sends the law, the client evaluates it.

- A trajectory is a list of **patches**, the one the vessel is on first. A patch is Keplerian elements about a body, with the body's `mu` (so it can be evaluated by itself), the UT it starts and the UT and manner in which it ends: `FINAL` (it does not), `ESCAPE` to the parent body, `ENCOUNTER` with a daughter body, `IMPACT`, or `HORIZON` (encounters have been looked for this far and none found; the patch carries on). Position and velocity at any UT inside a patch follow from its elements in closed form (`orbitState` in the reference client).
- **Events** are what is coming: the next periapsis and apoapsis of the current patch, atmosphere entry, and what ends each patch. An event that comes round again carries its `period` and the client steps it forward (`ut + k·period`, up to `until`); no frame is sent when a periapsis passes.
- **When a frame is sent.** For a vessel on rails: when it goes on or off rails, when it crosses into another sphere of influence (the first patch drops off the front; until that frame arrives the client is already on the next patch, by its `start_ut`), when a later patch becomes known, when it lands or is placed. A vessel in a parking orbit sends one frame and then nothing, at any warp rate.
- **Under physics** (`on_rails` false) the one patch is the osculating orbit from the state KSP last reported. It is a §6.4 quantity: resent at most once a second of real time while it is changing (a burn, drag), and not while the vessel coasts.
- A vessel standing on the ground has no patches and a `surface` position (body, latitude, longitude, altitude).

### 6.5 Discontinuities: load, quickload, revert

`Clock.epoch` identifies a timeline. Any operation after which UT is not a continuation of what came before (load, quickload, revert to launch, revert to editor) changes it.

Server: in **one** `ServerMessage`, send the `Clock` frame with the new epoch first, followed by a fresh answer (`TopicData` with `delta = false`, or `TopicAbsent`) for every live subscription of that connection. If a command on this connection caused the reset, its `CommandResult` is the last event of the same message.

Client: on a `Clock` frame whose epoch differs from the one it holds, discard the data of every other topic (they become *pending*), then continue applying the message. Because the replacements are in the same message, views go from the old timeline to the new one in a single step with nothing in between. A subscription the server has not re-answered stays pending; it never shows old-timeline data.

Subscriptions survive the reset. A view watching a vessel that no longer exists in the restored world receives `TopicAbsent`; one watching a vessel that exists again receives its data.

Epoch numbers are meaningful only within one server instance. A reconnect is handled by §4.3, not by comparing epochs.

## 7. Structure changes

Structure is server state (architecture §3). The UI learns of changes only through topics; it does not interpret KSP events.

| Event | What subscribers see |
|---|---|
| Vessel created (launch, split) | `VESSELS`: delta adding it. Subscriptions already registered for its id receive `TopicData`. A launch also makes it the active vessel: `SESSION` is resent. |
| Vessel split (decouple, undock, breakage) | The original id keeps the part set containing the root. Its `VESSEL_STRUCTURE` is resent in full with a new `revision`; each of its subsystem topics sends a delta whose `removed` lists the departed parts (all of them, whether or not they had that subsystem: removing a key that is absent does nothing). The new vessel appears as above. All in one message. |
| Vessels docked | The surviving vessel's `VESSEL_STRUCTURE` is resent and its subsystem topics send deltas adding the arriving parts. Every topic of the absorbed vessel sends `TopicAbsent { MERGED, successor }`. `VESSELS` removes it. `SESSION.active_vessel` changes if it was the active one. |
| Part destroyed | `VESSEL_STRUCTURE` resent; subsystem topics send deltas with the part in `removed`; a part-scoped subscription receives `TopicAbsent { DESTROYED }`. |
| Vessel destroyed, recovered, terminated | Every topic of the vessel sends `TopicAbsent { DESTROYED }`. `VESSELS` removes it. |
| Active vessel changes | `SESSION` is resent. |

`VESSEL_STRUCTURE` is never sent as a delta: structure changes are rare and a whole tree is easier to get right than a patched one.

A view that follows the active vessel subscribes to `SESSION` and derives its vessel topics from `active_vessel`. When that changes, the old topics are released and the new ones requested; the view shows nothing from the old vessel in between.

## 8. Commands

Player operations from the UI go to the server on this socket (architecture §3). They never pass through Dragonglass; the few that only KSP can carry out (`EditorAction`, §5.4) the server passes on to KSP itself.

- `Command { id, op }`. `id` is chosen by the client and unique among its unanswered commands. `op` is a `oneof` with one message type per operation; the target (vessel, part, component index) is in the operation's own fields.
- The server answers every command with exactly one `CommandResult { id, status, message }`.
- **Ordering guarantee.** Topic frames describing the command's immediate effect are sent before its result, in the same `ServerMessage`. When the client's promise resolves, the views already show the effect. The UI therefore needs no optimistic state and no timers to bridge the gap (compare the pending map in the old `PowerView`, issue #23).
- `OK` means the operation was applied to the world. It does not mean a consequence has finished (a panel commanded to extend is extending).
- **A result may be late.** `Quicksave` needs KSP's kinematic snapshot (architecture §8), so with a KSP client connected and in flight its result is sent only after KSP's next frame, and `OK` means the file is on disk. With no KSP client it is immediate. Two consequences are not settled: KSP must keep answering snapshot requests while the game is paused, or a quicksave from the UI while paused will hit the client's 5 s timeout; and if the timeline is replaced or KSP disconnects first, the result is `UNAVAILABLE`.

| Status | Meaning | Client behaviour |
|---|---|---|
| `OK` | Applied. | Resolve. |
| `UNKNOWN_TARGET` | No such vessel, part or component. | Reject; usually a race with a structure change. |
| `INVALID_ARGUMENT` | Malformed or out of range. | Reject; a UI bug. |
| `REFUSED` | Well-formed, but the rules of the game say no (no control link, no power). | Reject; show `message` to the player. |
| `UNAVAILABLE` | Not now: loading, wrong scene. | Reject. |
| `INTERNAL` | Server fault. | Reject; log. |

Local failures, with no `CommandResult`: `disconnected` (not connected, or the connection dropped before the result) and `timeout` (no result within 5 s; the command may still have been applied). The client never queues and never resends a command.

A control that produces a stream of values (a slider being dragged) must not send one command per pointer event. It should keep at most one command in flight per control and send the latest value when that one returns.

Commands on this channel are operations on world state. The game-level commands the UI may send are `Quicksave`, `Quickload`, `LoadGame`, `RevertToLaunch`, `RevertToEditor`, `SwitchVessel`, and for a fleet view `FlyVessel` (the tracking station's Fly: the vessel becomes active and the game enters flight with it materialised where the server has it), `RecoverVessel` and `TerminateVessel` (as the control channel's; Recover is `REFUSED` unless the vessel stands on the home body). The four that replace the timeline are answered as §6.5 describes; the server tells KSP separately (a `Reconcile` on the control channel), and `OK` does not wait for KSP to have rebuilt the scene. `UNAVAILABLE` covers "there is no quicksave", "there is no save of that name" and "there is no launch to revert to".

## 9. Client behaviour

The TypeScript client library:

- `core/` has no framework dependency: `TopicClient` (connection, handshake, reconnect, ref-counted subscriptions, commands), `SimClock`, and the pure sampling functions `sampleRamp`, `rampRate`, `sampleApproach`.
- `svelte/` binds it to Svelte 5:
  - `useTopic(def, () => id)` holds a subscription for the lifetime of the calling component and follows a reactive id. It exposes `data`, `status` (`pending`, `live`, `absent`), `stale` and `absent`.
  - `useSimClock()` exposes `ut` (re-read every display frame), `utAt(hz)` (re-read at most `hz` times a second), `rate`, `paused`, `epoch`. Readers are re-run only while UT is actually moving.
  - A view computes what it shows as `$derived(sampleRamp(frame.amount, clock.utAt(10)))`. Frames are immutable; all motion comes from the clock.
- `CommandTracker` (`core/`) and `useCommands()` (`svelte/`) keep, per control, whether a command is awaiting its result, and why the last one was not carried out, with a sentence for the player per status (`describeFailure`).
- Keyed topics are held as an immutable map. A delta yields a new map in which untouched entries keep their identity.
- A subscriber's callback is never invoked from inside `subscribe()`; the caller reads the current state from the returned handle. (The old transport's synchronous replay caused the editor context-menu bug in issue #23.)

## 10. Schema sharing

The requirement: one definition of every message, from which both the Rust server and the TypeScript UI are generated, with no hand-written decoder on either side.

| Option | Source of truth | For | Against |
|---|---|---|---|
| **A. Protobuf** (`proto/nova_topics.proto`; prost in Rust, protobuf-es in TypeScript) | `.proto` | `proto/` and prost are already in the build, and the control channel is protobuf too, so the server has one serialisation stack. Language-neutral: a C# or Python tool can read the same stream. `oneof` gives checked tagged unions on both sides. `double` carries NaN and ±Infinity (the old JSON writer turned them into `0`, issue #22). Compact. | Binary frames are not readable in browser devtools. No required fields: every message field is optional on the wire and must be checked. `uint64` becomes `bigint` in TypeScript. Adds a runtime to the UI bundle (about 34 kB gzipped, client and generated code included) and a generation step. |
| B. Rust types with `serde`, TypeScript generated by `ts-rs` or `typeshare`, JSON on the wire | Rust source | Readable frames. No UI runtime: `JSON.parse` and a type assertion. | TypeScript generation needs the Rust toolchain in the UI build, or generated files committed. Nothing validates what `JSON.parse` returns. JSON cannot carry NaN or Infinity. A second serialisation stack in the server. |
| C. JSON Schema or a custom IDL, generating both | Schema file | Readable frames. | Weak Rust generators; tagged unions are awkward; another tool to own. |
| D. Hand-maintained positional JSON (the old mod's) | Two copies | None. | The problem being solved. |

**Recommendation: A.** It is the only option that adds no new source of truth and no new serialisation stack to the server, and the two objections that matter have cheap answers: the client can log decoded messages (protobuf-es has a canonical JSON form), and the UI's generation step needs only `npm` (`buf` ships its own compiler; no system `protoc`).

Conventions adopted in the schema:

- Topic messages live in their own file, `proto/nova_topics.proto`, package `nova.topics`, separate from the persistence schema. A save file's shape and a display frame's shape change for different reasons.
- Vessel and part ids are `uint32` (D18); zero means none. They are `number` in TypeScript, and keyed topics are held as `Map<number, …>`.
- Bounds and other "may be absent" scalars use `optional`.
- Generated TypeScript is not committed (`ui/packages/topic-client/src/gen/`, rebuilt by `just ui-proto`), matching the C# bindings.
- The protocol version is an enum value in the schema, so both sides get the same constant from the same file.

## 11. Developing without the game

The UI is developed against the real protocol with no KSP: `nova-server --dev` serves it, and the scripted client stands in for KSP (a demonstration flight on a loop: launch, first-stage burn to burn-out, staging, upper-stage burn, coast, revert to launch; or, for the editor, a craft built in the editor scene). A page in a browser is given the server's address with `?nova=ws://127.0.0.1:47601/topics` (§2), and `?scene=editor` for the editor. `just ui-dev-server` and `just ui-dev-editor [craft]` start the pieces.

The scripted client takes `pause`, `resume` and `warp <n>` as lines on a loopback port and sends them to the server as `SetPaused` and `SetWarp`; `just ui-dev-server` opens that port at 127.0.0.1:47602: `echo "warp 10" | nc 127.0.0.1 47602`.

## 12. Open questions

Resolved 2026-12-10: protobuf is accepted (architecture D17). The Nova mod sets KSP's part and vessel ids from the server's (D18), so part and vessel ids are `uint32` in the schema. Vessel topics are per subsystem. The UI may send quicksave, load, revert and switch-vessel as `Command` ops.

Still open:

1. **Who is told the active vessel first?** The UI takes the active vessel from the server's `SESSION` topic; KSP knows a frame earlier. One frame of disagreement between the navball (KSP) and the panels (server) is assumed acceptable.
2. **Clock drift tolerance.** Proposed: 20 ms of real time (so `0.02 × rate` seconds of UT) before the server sends a correction.
3. **Catalogue contents.** `CATALOG` (§5.5) carries resources, insulation tiers and part definitions. Proposed: all static data, so the editor's duplicated physics leaves the UI.
4. **Editor.** The craft document, its staging, configuration and previews are `EDITOR_CRAFT` (§5.4). Decoupler options are not designed on the wire. Whether `RemoveStage` should take a stage that still holds parts (and where they would go) is the owner's to say; it refuses.
5. **Rate shown to the player under warp.** Per UT second or per real second? Proposed: per UT second.
6. **More than one UI client.** Proposed: supported, and any authenticated client may send commands; a browser beside the game is useful for development and tests.
