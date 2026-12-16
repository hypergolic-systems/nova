# CLAUDE.md

Guidance for Claude Code when working in the Nova repo.

## What this is

Nova is a KSP 1.12.5 core mod that replaces stock KSP's simulation, persistence and UI to support true background multi-mission play. It is one of the HGS (Hypergolic Systems) mods; "Hypergolic Systems" was also Nova's old name and still appears in some identifiers.

All Nova work happens in this repository, on `main`: specs, server, KSP plugins, UI and tools. See "Where work happens" below.

Sibling projects:
- **Dragonglass** (`~/dev/dragonglass`, `$DRAGONGLASS_PATH`) — CEF + web UI for KSP. A UI layer only. Nova's UI is a Svelte app hosted by it.
- **kspcli** — agentic bridge for driving a running game (protobuf over UDP, Rust CLI + KSPAddon listener). Not checked out on the Linux dev box.

## Nova is mid re-architecture. Read this first.

The project is moving from a simulation embedded in KSP to a simulation server with KSP as its client. The new side is `server/` (Rust) and `plugins/Nova.Client` (KSP as a client of it). **The old design is in `legacy/`**, kept only as the reference for porting and because some of the flight rack's sections are still fed by the old mod's topics.

| | Old (`legacy/`) | New |
|---|---|---|
| Simulation | `Nova.Core`, a C# engine loaded inside KSP | `nova-server`, a standalone Rust process (`server/nova-server`, `server/nova-solver`) |
| KSP mod | Owns vessels, saves, ticking, component state | A client: rendering, rigid-body physics, input, editor assembly. `plugins/Nova.Client` does this for a vertical slice (one craft: launch, burn, stage, breakage, quicksave, quickload, revert) and for the world beyond one flight (vessels on rails as ghosts, the tracking station, time warp, SOI changes, physics range); `tools/scripted-client` stands in for it in server tests |
| Saves, vessel construction, quickload, revert | Harmony surgery on stock KSP | Owned by the server; KSP's save path is a no-op |
| UI data | Topics published by the mod through Dragonglass | Topics served by the server, event-driven (`ui/packages/topic-client`): the flight rack's Tanks and Power, the top bar, the staging stack, the whole editor |

The design documents are the source of truth for direction:
- [`specs/architecture.md`](specs/architecture.md) — ownership, channels, vessel lifecycle (reconcile), saves, editor, open questions; [`specs/roadmap.md`](specs/roadmap.md) is the order of work.
- [`specs/solver-spec.md`](specs/solver-spec.md) — what the resource solver and its time layer must compute, and the invariants that test it.
- [`specs/topic-protocol.md`](specs/topic-protocol.md) — the UI's channel.
- `proto/nova_control.proto` and `proto/nova_topics.proto` are the normative definitions of the two channels.

Working rules during the transition:
- **Do not extend the old design.** `legacy/Nova.Core` and the simulation parts of `legacy/Nova` are the porting reference for the Rust server. Fix them only when asked.
- **The old resource solvers are known to be wrong** in specific cases (GitHub issues #1–#3). Do not copy their algorithms; implement to `specs/solver-spec.md`.
- **`legacy/` holds only what porting still uses**: `Nova.Core` and `Nova` (the specs cite them as the source of their rules; specs not yet written will be extracted from them). Delete from it once nothing cites it; it stays in git history. The old `Nova.Sim`, `Nova.Tests` and `lp_hygiene.md` were removed on 2026-12-14; the old ModuleManager patches (`configs/overrides`) and the converter that ported them into `data/Parts` on 2026-12-15.
- **Resource simulation is `server/nova-solver`**, and nothing else: `fast` is the static solver, `sim` the event-driven time layer. `server/nova-sim` (with `nova-highs` and `nova-telemetry`) is imported from an earlier spike; its ephemeris, orbit and comms code is in use or the starting point, but its staging and process solvers (`nova-sim/src/systems`) are ports of the old designs, superseded by `nova-solver`. Do not use or extend them.
- **The server core is synchronous and deterministic** (`server/nova-server/src/core.rs`): no IO, no wall clock, the same inputs give the same outputs. Nothing a peer sends may make it panic.
- **Resources are simulated per resource group, in parallel** (`specs/architecture.md` §6, D25, D26). A resource group is the vessels joined by logistics links: one solver problem, one `Sim`, one clock. It is not the physics bubble. There are no links yet, so every group is one vessel; do not build linking, merging or splitting until it is designed, but keep everything keyed by group (`resources::GroupId`, `Sims::group_of`). Groups are advanced by fork-join on a fixed worker pool (`pool.rs`, one thread per core, `--sim-threads`): the core hands out groups, waits, and merges in group-id order. The simulations stay owned by the core's thread; a task gets `&mut` to its own group and its own vessels and nothing else mutable. The result must be the same bytes on any number of workers (`tests/threads.rs` and the `drive` tests in `resources.rs` state this; `benches/threads.rs` measures it). Sockets and the core are still one thread (a current-thread tokio runtime).
- **A HiGHS handle is `Send`, not `Sync`** (`server/nova-highs`): one thread at a time, any thread. Keep `highs-sys` pinned to `=1.14.2` and every handle at `threads = 1` (`Highs::new` sets it); the safety argument at the `unsafe impl` was read from that version's source and must be checked again before the pin moves.
- **The world is plain data that mirrors the simulation** (`world.rs`, `resources.rs`). Topics, frame outputs and saves are built from the mirror, and only the parts a simulation event names are sent.
- **Who changes a vessel's structure** (`specs/architecture.md` §5.5): what the server decides (staging a decoupler; later undocking, action groups) it does in its own world first and sends as a directive carrying the resulting vessels (`Separate`); what physics decides (breakage, destruction) the client reports as events naming the resulting part sets. Neither side works out the other's result: the server has no rule for which piece of a broken vessel is which, and the client never reports a server-decided separation back.
- **What a part is lives in Nova's own files, in Nova's own format** (`specs/architecture.md` §5.6): TOML, one file per part, each naming the KSP part it is for (`part = "..."`), whether Nova's, stock's or a third party's. Resources are `[[resource]]` files. The format is documented once, in `server/nova-server/src/defs.rs`; units are in the key names (`dry_mass_kg`, `capacity_l`, `capacity_j`, `power_w`, `thrust_n`, `isp_s`). Shipped definitions are in `data/` and install to `GameData/Nova/Data`. Do not put Nova data into KSP `PART` configs, derive it from stock `MODULE` nodes, send it over the protocol, or work it out in C#.
- **No part has a Nova definition unless it has been explicitly designed.** Definitions are checked in and hand-owned; nothing is auto-generated into `data/`, and there is no fallback or default rule for a part without one: it is not a Nova part (not simulated, not launchable). The definitions that exist are the old design's data for stock and ReStock Plus parts, ported once from its ModuleManager patches (both deleted; in git history) and maintained by hand from then on; `specs/part-data.md` is the spec for part data; `tools/stock-census/README.md` lists what has a design, what does not (the backlog), and what the old data got wrong. The census's generator writes drafts under `target/` as analysis only.
- **A definition states everything designed about a part, simulated or not.** What the server does not act on yet is still read strictly and kept: a whole component is *inert* (`defs::INERT_COMPONENTS`: RCS, reaction wheels, docking ports, the ion engine, landing legs, ...), an attribute is *unused* (`defs::UNUSED_ATTRIBUTES`: gimbal, tank volume, ...). Teaching the server one means taking it off the list, not changing the files.
- **Each fact has one source** (table in `specs/architecture.md` §5.6): Nova's files for everything simulated, including dry mass; KSP's `PART` config for the title only (read with `server/ksp-cfg`); KSP itself, in `ReportInstall`, for which parts exist, their attach nodes (per variant), the bodies and the launch site. Nova uses no ModuleManager for its own data (it may be installed for other mods) and no file-by-file consistency check: a definition for a part KSP did not load is a warning and the game goes on; a definition file that is wrong refuses every game, naming file, line and column.
- **The server chooses the active vessel** (`specs/architecture.md` §5.7; `world::choose_active`). KSP follows `Reconcile.active_vessel` and `SetActiveVessel`; stock's ways of switching vessel are patched into `SwitchTo` requests. Never let KSP's own choice stand. When the active vessel ends: a controllable piece of that break-up, else the nearest controllable stable vessel in physics range, else the server ends the flight to the tracking station with a `Notice`. Wreckage is never flown.
- **The server owns every trajectory KSP's physics does not hold** (`trajectory.rs`, `specs/architecture.md` §6, §7): patched conics in f64, worked out ahead and evaluated at the frame's UT, never stepped. On rails (time warp, out of unpacking range) the client hands the orbit over (`OnRails`) and takes the server's back (`SetOrbit`), SOI changes included; stock's own change of body is patched off for vessels on rails. Do not let KSP propagate a vessel the server holds.
- **A vessel that is not materialised is a ghost**: a stock `Vessel` that is never loaded, one `PART` entry, the server's id, name, type and orbit (`Ghosts.cs`, `Materialiser.GhostNode`). Stock's tracking station and map view are the UI for them and are not to be replaced. Nova draws nothing over them; `Pointer.cs` reports which vessel is hovered or selected, by server id (the `NovaVesselPointer` topic), for a layer over them that is a design issue.
- **The editor's craft is a document on the server** (`specs/architecture.md` §9; `server/nova-server/src/craft.rs`; `plugins/Nova.Client/Editor.cs`). Assembly stays in stock's editor: after every change the client sends everything the editor holds (`StructureChanged`: the craft and the loose subtrees), and the answer carries the server's id for every part, which the client writes into `Part.persistentId`. A detached part keeps its id, configuration and place in the staging order; only deleting the part ends them. Configuration is the server's alone, keyed by part id: never a `KSPField`, never sent by the client.
- **A tank starts empty and is loaded for the first engine connected to it** (`craft.rs`: `starts_uninitialised`, `engine_loadout`, `load_new_tanks`; `specs/architecture.md` §9). "Connected" is the flight's reach rule, `world::tank_feeds_stage`, which the solver problem is built from too: never write a second rule for which engine draws from which tank. A tank that has a loadout (from an engine or the player) is never loaded again by the server. Which parts instead hold their definition's `[[tank]]` list from the start is declared, never worked out: `[tank_volume] fixed_contents = true` (a solid motor's grain, a monopropellant or xenon tank). For every other tank that list is only what a fixture craft's tanks hold.
- **Each tank of a loadout has a starting amount** (`TankDef.amount`, `LoadoutTank.amount`): a launch fills the tank to it and the document's mass counts it. What the server loads is full; Balance keeps fill fractions. `PartConfig.tanks` is `None` for "nobody has chosen" (automatic) and `Some` of no tanks for a tank volume the player emptied: keep the two apart. `SetTankLoadout.automatic` is the way back to the first.
- **A decoupler cuts the joint on its explosive node** (`world::decoupler_cuts`, specs/design/staging.md STAGE-10): the one function behind a flight's separation and the editor's `leaves_with`. A craft that does not say how the decoupler is attached (fixtures, most tests) falls back to the joint to its parent. Feed marks are set with `SetTankFeeds`, by stage number.
- **The craft's name and description are the document's**; stock's two fields report them and are written from `SetEditorCraft` and `SetCraftInfo`. "Unsaved" is a comparison with what was last saved or opened, kept by the core (`SavedCraft`), not a dirty bit. Craft files are deleted and renamed by topic commands.
- **A solid motor** (`chemistry = "srb"` in its definition) ignites when staged, ignores the throttle and burns until empty, also after it is dropped: `world::engine_demand` is the one place an engine's demand is decided.
- **What stock's editor holds, when the server says so, is the server's to say** (`SetEditorCraft`; `Editor.cs`: `CraftNode`, `HoldCraft`): on entering the editor, a new craft, an opened craft file, an undo, a redo. The client writes a stock craft node from the directive and has stock's own craft loader build it; it does not keep a craft of stock's across scenes. A report that restates the document changes nothing in it (`craft::placement_close`), so a rebuild is not a step of history.
- **Undo, redo and craft files are the server's** (`craft::History`, 64 steps, not saved; `<data dir>/crafts/*.nvc`). Stock's undo keys are patched into commands. Where Nova's UI is installed (`NovaClient.NovaUiPresent`: `Nova.Client.Dragonglass` loaded, or `NOVA_UI=1`) stock's whole editor toolbar is hidden and Nova's draws it: craft commands, and `EditorAction` (tool, symmetry, snap, coordinate space, launch, exit; and the parts browser's `PICK_PART` and `DISCARD_HELD`), which the server checks and passes to KSP as a directive (`EditorActions.cs`); KSP's tool state comes back read-only on the Dragonglass topic `NovaEditorState`, a frame `[tool, symmetry, mirror, snap, space, held]` (`held` the KSP name of the part in hand, or null). Without Nova's UI stock's toolbar stays, its Save and New are patched into commands and its Load button and craft browser are hidden. Do not use stock's `ShipConstruction.backups` or `.craft` files for anything.
- **Insulation and cryocoolers are simulated as the old design had them** (`catalog::tier_data`, `cooler_watts_per_litre`; the solver problem in `resources.rs`): passive and active shares of boil-off per tier, a cooler as an electrical consumer in the avionics' priority class whose shortage of power, or of radiator capacity for its heat (TANK-14), moves the loss back toward the passive share. The fixture's cryo tank carries a radiator of its own for that reason. The fixture's hydrogen is exaggerated on purpose (43 % a day; the designed resource loses 3 %).
- **Electrical power is simulated as the old design had it** (`specs/design/power.md`): batteries limited to their rate, solar panels at the share their layout gives (`world::solar_fraction`; KSP measures each panel's axis and deploy animation, `ReportPartGeometry`), panels that unfold on the player's command (`SetSolarDeployed`; the client only poses the animation from `PartOutput.deploy`), RTG decay, a fuel cell on the batteries' total with its own manifold (`Sim::watch_total`), lights and test loads, charge gauges. Parts that change on their own (a panel ending a move, an RTG step) bound each advance like the end of a sunlight window (`resources::next_local_change`). Wheels and legs stay inert until attitude control and landing legs exist.
- **A probe core's store of commands is simulated** (`specs/design/command.md`; `world::Ledger`, outside the solver: a ramp that refills at what the comms network delivers to a `Receive` job on home's `StoredCommands` broadcast, `Core::sync_command_jobs`, and decays): a throttle change spends it (`input_cost_bytes` times the change), and while the vessel's primary store is empty `world::engine_demand` gives its liquid engines nothing (ENG-12, `Vessel::authority`). Served on `VESSEL_COMMS` (`stores`, `authority`). Only parts with a `[probe]` table have a store.
- **The roster is the server's** (`specs/design/crew.md`): `World.roster` (four at a new game), and each part's `crew`, the names in its seats, which go where the part goes. A launch seats kerbals (`World::seat_crew`, `Launch.crew` or the available ones); a destroyed part's kerbals die; a recovered vessel's become available. `Reconcile.crew` gives KSP the roster and every seat (`Materialiser.SyncRoster`, `crew =` lines in each part node). Served on `VESSEL_CREW`.
- **Science is simulated in part** (`specs/design/science.md`; `science.rs`): data storages hold files (`Part::files`), a thermometer's atmospheric profile widens its layer's file while it is on and the vessel is in physics range (`Core::observe_science`, from the frame's kinematics), and a complete file goes home as a comms packet, one per vessel at a time (`Core::sync_science`), into the game's archive (`World::archive`, the best per subject, saved). Served on `VESSEL_SCIENCE`. Long-term study and Mystery Goo are not built.
- **Heat is simulated** (`specs/design/thermal.md`): one heat bus per vessel, a solver resource with no store (`catalog::HEAT`, `resources.rs`); radiators take heat off it up to their rating (`CLASS_RADIATOR`, last, so they take what is made and no more), their pumps drawing power; an RTG's waste heat goes into a store of its own (its temperature), which it sheds by itself first (`CLASS_PASSIVE`) and passes to the bus ahead of coolers (`CLASS_THERMAL`), venting what it cannot hold at its limit. Folding radiators unfold on `SetRadiatorDeployed`. Served on `VESSEL_THERMAL`.
- **The editor's previews are the server's** (`preview.rs`): each stage's delta-v and thrust-to-weight from launching the document into a scratch world and burning it on the solver (never a second rule for reach or drain order), and the power budget from each part's rated figures; recomputed when the document's revision changes, never per frame, and served on `EDITOR_CRAFT`. A vessel in flight has the same figures from the same burn on a copy of it (`preview::vessel_stages`), on `VESSEL_STAGING`, recomputed when its stages change. Part definitions for part information are on `CATALOG`.
- **Staging is Nova's own, not stock's.** The order lives in the document, and in flight in the vessel (`Vessel.stages`, stage ids saved), is given a default by the server when a part first joins the craft, and is edited by topic commands (`SetPartStage`, `MoveStage`, `AddStage`, `RemoveStage`, with `vessel` 0 for the editor's craft or a vessel's id in flight; `SetTankFeeds` for feed marks). One rule does it in both places (`staging.rs`; `Vessel::restage` keeps feed marks with their stages). It is drawn by Nova's KSP-style staging stack (`components/staging/`): in the editor as the first section of the rack, wide (`EDITOR_CRAFT`, `specs/topic-protocol.md` §5.4), in flight at the right edge where stock's stager is, capped to the next stage and two after it (`VESSEL_STAGING`, §5.7; `specs/ui-design.md` STAGE-63, STAGE-64). Do not read or write stock's staging (`inverseStage`, `StageManager`'s stack, which is hidden in the editor, and in flight where Nova's UI is installed), and do not build on stock's editor undo, craft files or part action window: each is replaced by a server operation.
- **Parts with no Nova definition are not offered in the editor.** Where Nova's UI is installed the parts list is Nova's parts browser, drawn from `CATALOG` alone (categories from `data/Parts/groups.toml` and each definition's `group`), and stock's parts list, category bar and tooltip are hidden (`EditorActions.cs`; stock's list stays alive, filtered, since stock's own code reaches it). `PICK_PART` is carried out as a tap on stock's icon for the part (`EditorLogic.OnPartListIconTap`: with something held it throws that away and picks nothing up) and `DISCARD_HELD` as a tap on the list's background; neither touches the document, which a part enters when stock's editor attaches it. Without Nova's UI stock's list stays, filtered to the defined parts. `Launch` with an empty craft name launches the open document; the fixtures in `crafts.rs` remain for tests and development, and both go through `World::launch_craft`.
- **Text a player may read names things by title, never by id**: a refused command's message and a craft's `problem` are shown by the UI as they are.
- **The server decides which vessels are materialised**, by distance from the active vessel (`core.rs`, `proximity`; 2.3 km in, 2.5 km out). A change is a `Reconcile`; on the same timeline the client never re-places a vessel it keeps.
- The architecture review that led here is recorded as GitHub issues #1–#28.

Decisions that are settled (details in `specs/architecture.md` §2):
- Native code is Rust.
- KSP owns rigid-body physics for vessels in the physics bubble. This is hardcoded; do not design an abstraction for moving physics authority.
- The server owns all orbital mechanics, including SOI crossings. While a vessel is off rails, KSP's own recomputed orbit is suppressed in favour of the server's.
- Quickload and revert reconcile against the live scene and reuse existing part trees. Never rebuild the world.
- Part modules render from current server state, never from transitions, and hold no gameplay state.
- Nova replaces all stock behaviour modules, action groups and career state. No PAW controls (`UI_Toggle`, `[KSPEvent]`, `guiActive` fields) and no `[KSPField(isPersistant)]` state.
- No classic fuel lines. A tank feeds its own stage and can be marked as feeding others; drain order follows staging order (`specs/solver-spec.md` §3.5).
- The client owns SAS and the fast attitude loop for now; the server owns the mode, the targets and the resource accounting. Not built.
- No backwards compatibility for save or craft files, or for the protocol. Old files can break freely.

## Design specs

Game mechanics are specified in `specs/design/`, one file per system (start at [`specs/design/README.md`](specs/design/README.md)); presentation is in `specs/ui-design.md`; the vision is [`specs/game-design.md`](specs/game-design.md). Specs are aspirational intent, not contracts.

- **Read the spec for a system before changing it.** A change to player-visible behaviour updates the spec in the same commit.
- **Specs state intent only**, in the present tense: never implementation status or history. Mechanics specs carry no UI.
- **Gaps between code and spec go in GitHub issues labelled `porting`**, titled with the rule id (`gh issue list --label porting`). GitHub holds the difference between intent and the code; the specs never do. Changing a spec (including `topic-protocol.md` and `architecture.md`) files or updates an issue for everything in the code that no longer matches, and closes the issues the change makes moot, in the same piece of work. Closing a gap closes its issue.
- **A designed feature the code cannot support yet is a gap to build**, not something to drop or to ask about.
- **Tests cite rule ids** where the behaviour is testable. Numbers come from the design, never from test fixtures.

## Build and test

```
just test             # the Rust tests: cargo test --workspace (building HiGHS needs cmake and libclang)
just plugins-build    # Nova.Client and the test driver (client-dragonglass-build for the Dragonglass topic)
just legacy-build     # proto + Waterfall + the old mod (legacy/Nova, legacy/Nova.Core)
just proto            # regenerate the old mod's C# bindings from proto/nova.proto (output is gitignored)
just save-cli-build   # Rust save-file inspector
just ui-bootstrap     # symlink Dragonglass into ui/external + npm install
just ui-proto         # regenerate TypeScript bindings from proto/nova_topics.proto (output is gitignored)
just ui-typecheck
just ui-build
just dist             # release/Nova.zip of the OLD mod
just install ./game   # build + install the old mod into a KSP directory
```

The server and the UI against it:

```
just server-build     # nova-server and nova-scripted-client into target/debug
just server-test      # nova-proto, nova-server, scripted-client: unit tests, the core in-process, end-to-end flights
just server-dev       # run the server standalone: control 127.0.0.1:47600, topics ws://127.0.0.1:47601/topics
just server-dev-stock # the same on the stock parts' definitions and extracted attach nodes (the `slice` craft)
just server-demo      # fly the scripted demonstration flight against a running server-dev, on a loop
just ui-test          # topic-client tests (vitest); includes the real-server test if the binaries are built
just ui-test-server   # builds the binaries, then the TypeScript client against a real server process
just ui-dev           # Vite dev server with the TypeScript mock topic server; no Rust needed
just ui-dev-server    # Vite dev server + nova-server --dev + the scripted flight; pause and warp on 127.0.0.1:47602
```

KSP-in-the-loop tests (headless, stock KSP is enough):

```
just harness-smoke          # build + install driver, boot KSP, new game -> pad -> launch, quit. Exit 0 = pass (~100 s)
just harness-smoke-fast     # the same on the fast-boot install (~50 s, ~20 s of it boot); see "Fast boot" below
just harness-run <scenario> # scenarios live in tools/ksp-harness/src/scenarios.rs; "a b c" runs several in one KSP
just harness-run-fast <scenario> [crafts]
just harness start          # detached instance; then: just harness status | cmd <name> k=v | wait <cond>... | log | stop
just harness cmd help       # list driver commands
just harness clone <dir> [--no-expansions] [--no-kspedia] [--keep-craft a,b] [--keep-parts x,y]
```

- The driver (`plugins/Nova.TestDriver`, stock-only) is inert unless `NOVA_TESTDRIVER_PORT` is set. Line-delimited JSON over TCP on 127.0.0.1.
- **One KSP per install directory**, any number of installs side by side. The harness only sees and stops KSP processes of the install it is pointed at (`--ksp-dir` / `KSP_HARNESS_KSP_DIR`, default `./game`), picks a free driver port per instance, and records it in the run directory (`--run-dir`; give each concurrent instance its own). For more instances, `ksp-harness clone` makes a symlink copy of an install in under a second.
- Harness saves are named `nova-harness*`; never touch other saves.
- Wait for `flight_ready==true` before actuating. Staging in the first frames after a vessel unpacks leaves its situation stuck at LANDED.
- Wait for `transitioning==false` before leaving a scene. The driver holds it true until the scene has settled (30 frames after GUI-ready and every app-launcher app registered); leaving the space centre earlier makes stock KSP log errors.

Fast boot (test-only; each switch gives something up):

- Where stock boot time goes: the expansions' asset bundles (about half), loose textures, part compilation, KSPedia bundles, and a fixed ~15 s of Unity loading its own scene assets (first scene, then the planet system). Loading is not frame-paced; do not look for a frame-rate cap. `ksp-harness run <scenario> --boot-profile` prints the breakdown.
- `ksp-harness clone --no-expansions --no-kspedia --keep-craft <crafts>` builds an install with only the content a test needs. `--fast-boot stub-textures` (driver, `plugins/Nova.TestDriver/FastBoot.cs`) replaces every loose GameData texture with a 4x4 placeholder. `just harness-smoke-fast` uses both.
- What that gives up: no expansion parts or modules, only the listed parts (plus kerbals, flags, asteroids), no KSPedia, and no real textures (nothing that reads pixels, texture sizes, flags or agency logos is meaningful). Physics, colliders, drag cubes (from `PartDatabase.cfg`), resources and staging are unchanged.
- **Parts that are not in `PartDatabase.cfg` get their drag cubes rendered at boot, which the headless null graphics device cannot do properly.** That file is copied from the base install; for new parts (Nova's own), generate it on a machine with a GPU or give the parts explicit `DRAG_CUBE` nodes.
- Reuse beats restart: keep one KSP and reset between tests. `ksp-harness run a b c` does that (main menu between scenarios). `scene name=MAINMENU`, then `new_game start=false` + `launch`, gives a clean vessel on the pad in ~10 s; `revert` gives one in ~6 s. Both are exercised by the `cycle` scenario. The first launch of a process must go through the space centre (it instantiates the launch sites), and a new game cannot be launched into from inside a flight (the old flight leaks into it); the driver refuses both.

The mod as a client of the server (`plugins/Nova.Client`; replaces `legacy/Nova`, never install both):

```
just client-build           # C# bindings for nova.proto + nova_control.proto, then Nova.Client.dll
just client-install <ksp>   # GameData/Nova: the mod, Harmony, protobuf-net, bin/nova-server (release build), Data/ (from data/); where GameData/Dragonglass_Telemetry exists, also Nova.Client.Dragonglass.dll and UI/
just harness-nova [scenarios]  # clone ./game with only the simulated stock parts + Nova.Client, run the nova-* scenarios in one KSP (~3 min)
just harness-nova-fleet [scenarios]  # ghosts, tracking station, warp on rails, SOI change, physics range, saves with several vessels, the wreck rule (~5 min)
just harness-nova-failures  # the server cannot start; a definition names a part KSP lacks (a warning, the game goes on); the server dies in flight (one KSP each)
just harness-nova-attach    # the mod attached to a server the recipe runs (connect, launch, KSP's log streamed to the server's data directory), then to an address nothing listens on, then with a setting that has no port
just harness-nova-full      # the whole of stock (expansions, real textures) with all of data/: every defined stock part taken over, only ReStock Plus warnings, the slice flies, every scene (~2.5 min)
just harness-nova-editor [scenarios]  # (eight scenarios, ~14 min; nova-editor-browser: stock's parts list hidden, parts picked up and thrown away from the UI's channel through the server, a pick while a part is held throwing it away, a part the catalogue lacks refused; nova-editor-preview: the slice craft's delta-v previewed in the editor against KSP's flight, within 1 %; nova-editor-power: panels unfolded and folded from the UI with KSP posing them, a fuel cell cycling on the batteries' total under warp; nova-editor-files: save, new, open, the craft rebuilt from the document, launched, reverted, stock's toolbar hidden and the toolbar's actions carried out by KSP, leaving through EXIT; nova-editor-history: undo and redo behind stock's keys, copies, the root, offset and rotate tools; nova-editor-loadout: a quarter-full tank launched and burnt out on time, rename and description from the UI's channel, craft files renamed and deleted, an upside-down decoupler) on the same full install: a craft built in stock's editor (symmetry, held parts, deletion), its tank loaded for its engine, staged by the server, launched from the document, flown (solid boosters burning with the throttle shut and after they are dropped), reverted to the editor; then 53 kinds of defined part stood on the pad in five craft, whose methane, hydrogen and hypergolic engines burn with no loadout edited (~4.5 min)
just extract-attach-nodes   # regenerate the checked-in attach nodes from a real KSP (server/nova-server/fixtures/extracted)
```

- Scenarios are in `tools/ksp-harness/src/nova.rs`, `nova_fleet.rs` and `nova_editor.rs`. The editor scenarios work stock's editor with no mouse through the mod's test hooks (`plugins/Nova.Client/EditorHooks.cs`: `editor_pick`, `editor_attach`, `editor_detach`, `editor_drop`, `editor_delete`, `editor_launch`, `editor_undo`, `editor_redo`, `editor_copy`, `editor_reroot`, `editor_offset`, `editor_rotate`, `editor_save`, `editor_new`, `editor_open`; `just harness cmd nova op=editor` shows what the editor holds), which supply what the pointer would have chosen and then run stock's own editor events; wait for `synced` before the next step. Without KSP, `tools/scripted-client/src/editor.rs` stands in for the editor and `server/nova-server/tests/editor.rs` drives the document through both channels. The fleet scenarios put vessels straight into orbit with the server's development command `DevPlace` (control channel; refused unless the server has `--dev`, `--dev-commands` or `NOVA_DEV_COMMANDS=1`, which both harness recipes set). From the scripted client: `place_in_orbit`, `place_on_site`; its binary takes `--fleet <n>`. `nova-ephemeris` is the check of the server's ephemeris, rotation, Sun direction, Kepler propagation and patched conics against KSP's own.
- Scenario counters in the mod's status are cumulative over a KSP process: wait on state (`unpacked`, `wait_vessels`), not on absolute counts. A topic probe is dropped by the server after 30 s of silence: make a new one after a long warp. Stock grants no warp in the first moments after a vessel unpacks: `set_warp` asks until it does.
- Earlier scenarios are in `tools/ksp-harness/src/nova.rs`. They assert on KSP through the driver's `nova` command (`plugins/Nova.Client/TestHooks.cs`: `just harness cmd nova op=status`, `op=vessels`) and on the server through the topic channel and the save file. Without KSP, `server/nova-server/tests/definitions.rs` covers the definition files, what KSP reports and attach nodes, and `tests/structure.rs` the structure rule (including the window between a `Separate` directive and KSP carrying it out) and the choice of active vessel.
- Nova.Client is installed into the clones (`target/ksp-nova`, and `target/ksp-nova-full` for `harness-nova-full`) only; `./game` keeps NovaTestDriver + Squad + SquadExpansion.
- Nova has no parts of its own yet. `data/Parts/Stock` (146 parts) and `data/Parts/Restock` (77, ReStock Plus) hold Nova's design for other people's parts: real propellants (`data/Resources/Nova.toml`: RP-1, Liquid Oxygen, Liquid Hydrogen, Methane, Hydrazine, NTO, Xenon, Solid Propellant), tanks as volumes with a default loadout, dry masses left as stock's. A part without a definition keeps its stock modules and cannot be launched. On an install without ReStock Plus each of its definitions is a warning at start.
- The harness's pruned clone keeps the seven parts of the `slice` craft (`nova_parts` in the justfile) and is given the definitions of those seven only, so that its scenarios can require that the server warns about nothing. `slice` is a fixture in `server/nova-server/src/crafts.rs`, stacked from attach nodes; it fills its upper tank with methane and oxygen for the LV-909 (a fixture craft's tanks hold their definition's loadout, kerosene and oxygen, unless it says otherwise; a craft built in the editor has its tanks loaded for its engines). Cryogens boil off under a tank's default insulation (oxygen 1 % of capacity a day): expected tank levels and mass rates include it.
- **Attach nodes come from KSP**, never from config files. With no KSP the server reads them from `server/nova-server/fixtures/extracted/attach-nodes.toml`, which is generated: `just extract-attach-nodes` boots KSP and writes what it reported for the simulated parts (`just extract-attach-nodes all <file>` for every loaded part). `nova-launch` fails if the checked-in file is stale. Regenerate it after adding a stock part to `data/` and `nova_parts`.
- Fixtures for tests are in `server/nova-server/fixtures`: `GameData/` (fourteen parts of the server's own, among them a solid motor whose tank `holds` only its grain and a tank volume larger than its default loadout: `PART` configs under `NovaFixture/`, definitions under `Nova/Data/`; compiled into the server as the catalogue it runs on with no directories given, and `catalog.rs` lists the files), `stock-shaped/` (the slice's seven stock parts' `PART` configs, hand-written in stock's format: the server takes names and titles from them; tests pair it with the shipped definitions of those seven, `tests/common::slice_definitions`) and `extracted/`. `server/ksp-cfg/tests/stock.rs` and one test in `definitions.rs` read a real install when there is one at `./game/GameData` or `$KSP_GAMEDATA`, and pass without checking anything otherwise.
- `nova-server --gamedata <dir>` gives KSP's GameData (titles; which parts exist until KSP reports) and `--definitions <dir>` (repeatable) Nova's definition files; with `--gamedata` alone the definitions are `<dir>/Nova/Data`, with neither the built-in fixture. `just server-dev-stock` runs the stock parts with no KSP.
- Environment: `NOVA_SERVER_BIN`, `NOVA_DATA_DIR` and `NOVA_DEFINITIONS` override where the mod finds the server binary, where the server keeps saves and its log (default `<KSP>/NovaData`), and which definitions directory the server reads (default `GameData/Nova/Data`). `NOVA_SERVER_ATTACH` (`<host>:<port>`) with `NOVA_SERVER_TOKEN`, or `GameData/Nova/attach.txt` (`control=`, `token=` lines), makes the mod attach to a server it did not start instead (`Attach.cs`). `NOVA_UI=1` makes the mod act as if Nova's UI were installed (stock's editor toolbar, parts list and flight stager hidden) without `Nova.Client.Dragonglass`; `harness-nova-editor` sets it. KSP's log is streamed to the server (`LogForwarder.cs`, `KspLog` on the control channel) and written to `<data dir>/ksp.log`, truncated at each KSP session; stock's `KSP.log` is off once the mod loads (boot lines before that stay in it). Unity's `Player.log` is turned off only by a launch option, `-logFile /dev/null` (`open KSP.app --args -logFile /dev/null` on the Mac), at a price: a native crash, or one before the mod connects, then leaves no log. For the harness: `KSP_HARNESS_KSP_DIR` (the base install, default `./game`), `KSP_HARNESS_NOVA_DIR` (the clone), `NOVA_EXTRACT_OUT` and `NOVA_EXTRACT_PARTS` (set by `just extract-attach-nodes`).
- Stock facts this depends on: KSP does not look into directories named `zDeprecated`, `PluginData` or `.svn`; a part's name has `_` replaced by `.` (a definition names the part with the `.`); a variant holds a copy of every attach node and applying it overwrites the part's node of the same id; when the active vessel's root part is destroyed stock picks the nearest controllable vessel half a second later (`FlightLogger.AttemptVesselSwitch`, switched off) and ends the flight after four if it is still on the dead vessel.
- More stock facts: the tracking station and map view work on a `Vessel` that was never loaded (its list rebuilds on `onVesselCreate`/`onVesselDestroy`, and hides debris until its filter is on); a vessel with no part entry at all makes stock's progress tracking throw; stock reads vessel ids as it parses a `VESSEL` node and renumbers one that is in use, so the id dictionaries are cleared before the `Game` for a scene is built; a vessel more than 350 m from the active one stays packed (on rails) though it is loaded; stock's `Orbit` vectors need the same frame conversion as world vectors (`Frames.OrbitState`); stock does not turn the bodies outside flight.
- Stock facts the editor depends on: stock keeps its own lists of cargo parts (`PartLoader.cargoParts`), and its inventory code destroys a listed part that has lost its `ModuleCargoPart` as the part is attached in the editor, so parts Nova takes over come off the lists; `HighLogic.LoadScene` says the new scene is loaded at once while the old scene's objects live to the end of the frame, so a scene is left after the Update phase (a coroutine), as stock's own UI leaves one; `Game.Start` forgets stock's cached editor craft (`ShipConstruction.ShipConfig`); a part's children are in attach order, so a part attached again is its parent's last child; in the editor a part's colliders are triggers; stock renders a picture of every part picked up, which the null graphics device cannot (blanked under `-batchmode` by the test hooks only); `VesselDeltaV.CheckDirtyAndRun` runs whatever `DELTAV_CALCULATIONS_ENABLED` says and is patched off.
- Things learned the hard way, all commented where they are handled: a live reconcile happens at the start of a physics frame (before stock computes forces) and a scene is only left from `Update`; stock carries a vessel's velocity in the world frame's own motion above 5 m/s (Krakensbane), so a position read at the end of a physics frame is one step of that motion ahead; the space centre, tracking station and editor re-read `persistent.sfs` on entry (answered with the in-memory `Game`); a library DLL must sort before the mod's in its GameData folder, and protobuf-net must be its `net20` build.

The debug channel and `nova-dbg` (the agent's way into a running server, with or without KSP attached; design in `docs/superpowers/specs/2026-12-15-debug-channel-design.md`, wire in `proto/nova_debug.proto`):

```
just dbg --data-dir <dir> status            # finds the server by <dir>/server.json (or NOVA_DATA_DIR); --addr/--token override
just dbg ... inspect world|vessel N|group N|trajectory N|proximity|craft|clients|config [--raw]   # the server's state as {:#?} text, read-only
just dbg ... control '{"dev_place": {...}}' # any control-channel command as KSP would send it (JSON in the .proto's names; `-` reads stdin)
just dbg ... op '<topic op JSON>'           # any UI operation, over the topic channel
just dbg ... topic vessel_tanks 1 [--watch] # a topic as JSON
just dbg ... ksp 'FlightGlobals.ActiveVessel.parts.Count' [--depth N] [-f file.cs]   # C# evaluated in the attached KSP, value as JSON
just dbg ... screenshot -o tmp/shot.png     # KSP's screen, Nova's UI included (a real graphics device only: headless answers "no graphics device"; on this box see "Screenshots" below)
just dbg ... advance <s> | run <rate> | stop   # the clock, only while no KSP is attached
```

- The channel exists only with development commands on (`--dev`, `--dev-commands`, `NOVA_DEV_COMMANDS=1`): the laptop server (port 47603, data dir `nova-data/laptop`), the harness clones (`target/ksp-nova/NovaData`, `target/ksp-nova-full/NovaData`), `just server-dev` (47603). A debug connection never keeps a server alive.
- Data directories: the laptop's is `nova-data/laptop`; a harness clone's is `<clone>/NovaData`. A detached headless KSP to work against: `target/release/ksp-harness --ksp-dir target/ksp-nova --run-dir target/ksp-dbg start --fast-boot stub-textures --ksp-env NOVA_DEV_COMMANDS=1` (after `just harness-nova-install`), then `nova-dbg --data-dir target/ksp-nova/NovaData ...`; `... stop` when done.
- Control commands from the debug channel go through the core's one dispatch (`control_command`); KSP's own reports (ReportInstall, ReportPartGeometry, StructureChanged) are refused from it. Editor commands are allowed: an editor report based on a `SetEditorCraft` other than the last sent (`StructureChanged.based_on`, `SetEditorCraft.directive`) is answered SUPERSEDED and changes nothing.
- Evaluation is Mono's C# evaluator (NuGet `Mono.CSharp` 4.0, installed as `GameData/Nova/0Mono.CSharp.dll`; `plugins/Nova.Client/DevEval.cs`, the JSON in `DevJson.cs`, relay in `DevTools.cs`), run from `Update`, only when the server's `Welcome.dev_commands` says so. Variables persist for the KSP process; a statement with no value answers `{"$statement":true}`; its parser reads `a * b` as a pointer declaration, so code that fails and does not end in `;` or `}` is retried in parentheses. The test hooks are reachable from it: `Nova.Client.TestHooks.Call("editor_pick", new Dictionary<string, object> { {"part", "fuelTank"} })`, so the editor can be built part by part on the laptop too. The driver's `nova op=eval` evaluates the same way on test installs.
- The relay (DevEval, DevScreenshot) lives in `net.rs` outside the core, like `KspLog`: 10 s default timeout, refused at once with no KSP. `nova-debug` (`tools/ksp-harness/src/nova_debug.rs`, in `harness-nova`) is its KSP-in-the-loop check.
- **Screenshots on the Linux box.** KSP can run with graphics on the VNC display `:1` (TigerVNC, Mesa llvmpipe), with Dragonglass compositing Nova's UI, so `nova-dbg screenshot` gives what a player sees. The harness stays headless (`-nographics` is hardcoded); this is a hand-started KSP. Install once: `target/release/ksp-harness --ksp-dir ./game clone target/ksp-dg --force --no-expansions --no-kspedia`, then `just install <abs path>/target/ksp-dg` from `$DRAGONGLASS_PATH` (builds Dragonglass's Linux HUD and sidecar), then `just client-install target/ksp-dg`. Start from the clone: `DISPLAY=:1 NOVA_DEV_COMMANDS=1 NOVA_TESTDRIVER_PORT=47690 NOVA_TESTDRIVER_FASTBOOT=stub-textures setsid nohup ./KSP.x86_64 -force-glcore -logFile <file> > /dev/null 2>&1 < /dev/null &`. It reaches the main menu in about 3 minutes; `setsid` keeps it alive when the agent's shell goes. Then `just dbg --data-dir target/ksp-dg/NovaData screenshot -o tmp/shot.png` (1280×720, the clone's `settings.cfg`). Drive it with `just dbg ... ksp` and the test hooks.
  - `stub-textures` (the test driver's fast boot; needs `NOVA_TESTDRIVER_PORT` set) blanks loose GameData textures such as parts, not Unity's scenes or Nova's UI; leave both variables out for real textures and a slower boot.
  - Dragonglass uses its CPU shared-memory fallback there (no DRI3, so no zero-copy); the HUD's `applied N fps` lines in the log show it working. Zero-copy is not usable on this box: it is an LXC container on host `crt` with a GT 710 on nouveau, Xvnc and Xvfb have no DRI3, and on a headless Weston's Xwayland (which has DRI3) nouveau GL and NVK report different device UUIDs and zink runs at about 0.5 fps.
  - A fresh install opens stock's What's New dialog over the main menu: `just dbg ... ksp 'foreach (var d in UnityEngine.Object.FindObjectsOfType<WhatsNewDialog>()) typeof(WhatsNewDialog).GetMethod("OnCloseButton", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).Invoke(d, null);'`.
  - Stop it with `kill $(pgrep -x KSP.x86_64)`; `pkill -f KSP.x86_64` also matches, and kills, the shell running it.

Nova on the laptop (KSP on the owner's Mac, the server on this box over Tailscale; design in `docs/superpowers/specs/2026-12-15-laptop-dev-loop-design.md`, the Mac's side in `~/dev/workspace/laptop.md`):

```
just laptop [gamedata]       # Nova.Client, Nova.Client.Dragonglass and the UI into game-laptop/GameData/Nova (synced to the Mac by Mutagen), with attach.txt
just laptop-server [gamedata]  # nova-server on this box's tailnet address, control 47600, topics 47601, in the foreground
```

- `game-laptop/GameData` (gitignored) is the Mac's `~/devbox/nova/game-laptop/GameData`, synced both ways while the owner plays: whatever is written there is installed on the laptop at once. `just laptop` copies file by file (written aside, then renamed), leaves `PluginData/` alone, installs no `bin/` or `Data/` (the server reads the repository's `data/`), and writes `attach.txt` with `tailscale ip -4` and the token in `nova-data/laptop/token` (made once and reused, so a restart does not lock out a KSP holding it). A build takes effect at the next KSP start (the UI at the next page load).
- `just laptop-server` (`tools/laptop-server.sh`) requires the token, has development commands on, keeps saves, crafts and its log in `nova-data/laptop`, and reads definitions from `data/` and titles from the laptop's GameData. Every second it checks `server/`, `proto/` and `data/`: on a change it rebuilds (release) and restarts the server; a failed build prints the error and leaves the running server alone. KSP's `Goodbye` ends a server and the loop starts a fresh one (one server per KSP session: what was not saved is gone); a dropped connection does not. A server that exits within 2 s (it cannot bind: the tailnet address is gone, or the ports are taken) is retried after 10 s.
- A KSP that ends without `Goodbye` (a crash, a force-quit) leaves the server running with its world (it lingers 86400 s for a reconnect), and so does using the scripted client against it; the next KSP is then refused (`op_report_install`: "the install cannot be reported while the world holds vessels"). Ctrl-C and restart `just laptop-server` then.
- A server restart (any change under `server/`, `proto/` or `data/`) ends the laptop's KSP session: there is no resume yet, so restart KSP after one.
- Rerun `just laptop` whenever `nova-data/laptop/token` is new (a fresh checkout, a deleted token): the laptop's `attach.txt` holds the old one.
- Logs: the server's is `nova-data/laptop/nova-server.log`; KSP's is streamed to the server, which writes it to `nova-data/laptop/ksp.log` (truncated at each KSP session). KSP.log is off; Player.log is off only with the launch option `-logFile /dev/null` (`open KSP.app --args -logFile /dev/null`), and then a native crash or one before the mod connects leaves no log.
- Every server answer reaches the laptop's KSP about 70 ms (3 to 4 physics frames) late; a local server answers within a frame. Faced with an oddity on the laptop, first ask whether it also happens against a local server.

Requirements:
- `$DRAGONGLASS_PATH` set to a Dragonglass checkout, for anything touching stubs or the UI.
- The Waterfall submodule initialised (`git submodule update --init external/waterfall`). `legacy-build` fails without it.
- Mono, to run anything built for .NET Framework 4.8.
- `Nova.sln` at the root holds the plugins (not `Nova.Client.Dragonglass`, which needs `$DRAGONGLASS_PATH`) and the legacy projects; the recipes build projects one by one.

Known state:
- CI builds the plugins and the legacy mod, and runs the Rust and UI tests. There are no C# tests. The .NET SDK is pinned to 8.0 in `global.json`. Waterfall builds against `stubs/` unless `KSP_ROOT` is set.
- **`just dist` (the old mod) packages macOS native libraries only** (issue #26).

## Layout

```
specs/                  # what Nova is and does. game-design.md (vision); design/ (behaviour specs: start at
                        #   design/README.md); architecture.md, solver-spec.md, topic-protocol.md, ui-design.md,
                        #   part-data.md; superpowers/ (designs and plans for pieces of work)
server/                 # Rust, the simulation (Cargo workspace members, with tools/)
  nova-server/          # the server: core.rs (both protocols, no IO), world.rs, resources.rs (one Sim per
                        #   resource group; sunlight), pool.rs (the worker threads groups are advanced on),
                        #   orbit.rs (Kepler), trajectory.rs (patched conics: patches,
                        #   SOI changes, impacts, events), topics.rs, save.rs, defs.rs (Nova's definition files: the TOML format,
                        #   read strictly), catalog.rs (the catalogue: definitions + titles from PART
                        #   configs + what KSP reports), craft.rs (the editor's craft document: structure,
                        #   staging, configuration), staging.rs (the firing order and its commands, editor and flight), preview.rs, crafts.rs (fixture crafts), net.rs, main.rs; fixtures/
  nova-solver/          # the resource solver: model, invariant checkers, oracle, fast solver, sim (time layer)
  nova-proto/           # generated Rust bindings for the three schemas, and control-channel framing
  ksp-cfg/              # KSP's ConfigNode text format, parsed as stock parses it; reads a GameData directory
  nova-sim/             # imported spike: ephemeris, orbits, comms. Its staging/process solvers are superseded
  nova-highs/           # HiGHS wrapper used by nova-solver
  nova-telemetry/       # imported spike; unused by the server
plugins/                # KSP mods (C#, .NET Framework 4.8)
  Nova.Client/          # the new mod: KSP as a client of nova-server. NovaClient.cs (lifecycle, messages,
                        #   scenes), FrameExchange.cs (per-frame exchange, structure events), Reconciler.cs (§7),
                        #   Editor.cs (§9: structure reports, ids, launch; EditorHooks.cs works stock's editor for tests),
                        #   Materialiser.cs (definition -> stock VESSEL node), Frames.cs (frame conversions),
                        #   Install.cs (report of what KSP loaded, with attach nodes; prefab stripping), Patches.cs (all
                        #   Harmony patches, with reasons), Ghosts.cs (ghost vessels, SetOrbit, warp limit, notices),
                        #   Pointer.cs (hovered/selected vessel for the UI), EditorActions.cs (Nova's editor toolbar's
                        #   actions; stock's toolbar hidden), NovaPartModule.cs, TestHooks.cs
  Nova.Client.Dragonglass/  # the mod's side of Dragonglass, installed only beside it: the NovaVesselPointer, NovaEditorState,
                        #   NovaServer, NovaPartIcons (still pictures of parts, PartIconCapture.cs) and NovaPartPreview
                        #   (op show: the part turning on the browser's card, punch-through stream nova-part-preview)
                        #   topics on its telemetry, SceneRoutes (Nova's UI for KSP's scenes)
  Nova.TestDriver/      # in-game test driver addon for the headless harness (stock KSP only)
ui/apps/nova/           # Svelte UI. Vite library build with one entry per scene
ui/packages/topic-client/  # TypeScript client for the topic channel (core + Svelte bindings), its tests,
                        #   and mock/: a temporary TypeScript stand-in for the server
ui/tools/hud-shots/     # screenshot lists for the UI review (pictures go in tmp/)
tools/                  # Rust, development tools (Cargo workspace members)
  ksp-harness/          # launches headless KSP and drives it: CLI + scripted scenarios + install clones;
                        #   nova.rs, nova_fleet.rs and nova_editor.rs hold the scenarios for Nova.Client
  scripted-client/      # stands in for KSP: point-mass physics, the control protocol, a stand-in for the
                        #   editor (editor.rs), a topic probe for tests
  save-cli/             # nova-save-cli: inspector for .nvs / .nvc (prints a subset of part state)
  stock-census/         # writes its analysis into its README.md (`just stock-census`): stock's parts and modules,
                        #   which parts have a Nova design, delta-v against stock
legacy/                 # the OLD design, kept for porting only. Do not extend
  Nova.Core/            # old C# engine, no KSP references
  Nova/                 # old KSP integration: KSPAddons, Harmony patches, PartModules, telemetry topics
data/                   # Nova's definition files (TOML), installed as GameData/Nova/Data. Checked in and
                        #   hand-owned: Resources/Nova.toml, Parts/Stock/ and Parts/Restock/ (one file per part
                        #   that has a design; maintained by hand)
proto/
  nova.proto            # persistence schema for .nvs (save) and .nvc (craft); shared by C# and Rust
  nova_control.proto    # control channel, KSP client <-> server
  nova_topics.proto     # topic channel, UI <-> server; shared by Rust and TypeScript
external/waterfall/     # git submodule: engine plume effects, a dependency of the legacy mod
stubs/                  # KSP/Unity reference DLLs; stubs/dragonglass/ holds vendored Dragonglass DLLs
tmp/                    # gitignored scratch: review screenshots and other throwaway output
Nova.sln, Cargo.toml, justfile
game -> ~/games/KSP     # local KSP 1.12.5 install (Linux)
```

## Where work happens

- **`main` in `~/dev/nova` is the trunk.** Nova has no other long-lived branch and no checkout outside this directory.
- **Parallel work goes in a worktree under `.worktrees/`** (gitignored): `git worktree add .worktrees/<name> -b <name> main`, merged back into `main` and removed when done. Never create sibling checkouts such as `~/dev/nova-<name>`.
- Dragonglass is a separate repository (`$DRAGONGLASS_PATH`), not part of this one.

## KSP facts

- KSP 1.12.5 runs Unity 2019.4 with a bundled Mono; mod assemblies target .NET Framework 4.8.
- KSP 1.x will never be patched again. Decompiled stock source is at `~/dev/ksp-src/Assembly-CSharp/`; read it freely, never modify it.
  - Transpilers and reflection against private members are safe: nothing upstream will move.
  - Still prefer the lightest patch that works. Under the new architecture the aim is fewer and simpler patches, concentrated in materialising and tearing down vessels.
- **KSP runs headless on the Linux dev box:** `./KSP.x86_64 -batchmode -nographics` from the install directory selects Unity's null graphics device and reaches the main menu in about a minute (verified with stock only). This is the basis for KSP-in-the-loop tests.
  - The flight scene and PhysX run under the null device with no errors: about 70 s to main menu, 82 s to a vessel on the pad, 3.2 GB resident.
  - `Time.timeScale` runs physics 10–20x faster than realtime at the normal 0.02 s step (CPU-bound; KSP resets it when the warp rate changes). Rails warp and physics warp work. Frame rate is capped at 120 by `settings.cfg`.
  - Nova with Dragonglass does not yet run cleanly headless: Dragonglass throws `DllNotFoundException: DgHudNative` every frame on the null backend, and the OR-Tools native library and protobuf-net fail to load (see issue #26). A full install also needs ModuleManager and `npm install` for the UI, neither present on the Linux box.
- ModuleManager config module names must match C# class names (for example `name = NovaBatteryModule`).

## UI

The UI lives in `ui/apps/nova/` and is hosted by Dragonglass's CEF sidecar.

- There are six scene entries: `mainmenu.ts`, `flight.ts`, `editor.ts`, `spacecenter.ts`, `rnd.ts`, `tracking.ts`. Each default-exports a Svelte component. For the new mod, `Nova.Client.Dragonglass`'s `SceneRoutes` registers `mainmenu`, `flight`, `editor` and `spacecenter` (only the Launch dialog, `components/launch/LaunchDialog`, opened when the Dragonglass topic `NovaSpaceCentre`'s pad counter rises; the editor's LAUNCH opens the same dialog) with Dragonglass's `SceneMapTopic` (`rnd` was the old mod's virtual scene, registered by its `NovaUiOverrideAddon`); `tracking.ts` is not registered (registering it would map `TRACKSTATION` → `@nova/tracking`). `client-install` and `just laptop` install the bundle as `GameData/Nova/UI`.
- The design and the look are in [`specs/ui-design.md`](specs/ui-design.md): Dragonglass's tokens re-declared in `theme/nova-overrides.css` (translucent teal-dark panels, the `.nova-surface` grain, Dragonglass's mint accent), IBM Plex Sans and Mono bundled (`theme/fonts.ts`, never fetched), a hue and short code per resource (`components/resource/resource-codes.ts`), the old shared pieces (`components/common/`: `Chip`, `AccordionSection`, `Subheading`; `SegmentGauge`, `Modal`, `SideRack`). No new visual language: a control the old UI never had is drawn with these.
- **Layering: the UI never takes an action in the game through Dragonglass.** Every action goes to nova-server's WebSocket and the server directs KSP (`EditorAction` for what only KSP's editor can do). Dragonglass carries only what KSP owns visually to the UI (the navball's attitude, which vessel or part the pointer is on, the editor's tool state and the part in hand, part highlights) plus host configuration (scene routes, capabilities). Visual composition is between the UI and the C# side over Nova's Dragonglass topics, with no server: the still pictures of parts (`NovaPartIcons`) and which part the browser's card shows turning (`NovaPartPreview`). It changes nothing in the game; the plugin never knows what a part is (every fact the player reads is the server's).
- **Flight**: `FlightHud` = the top bar (`FlightTopBar`; mission time, warp, orbit, link), the vessel rack (`VesselPanel` in `SideRack`, right edge: the vessel's name, then the System, Crew, Power, Thermal, Propulsion, Tanks and Science sections), Nova's staging stack under the rack, and Dragonglass's navball and tapes bottom left with Nova's propulsion readout beside them (`components/staging/PropulsionReadout`, the server's stage figures and KSP's throttle; never stock's delta-v). A view is presentational and drawn from a model built by one adapter per source (`tanks/tanks-model.ts` with `TanksViewServer` / `TanksViewLegacy`; `power/power-model.ts` with `PowerViewServer` / `PowerViewLegacy` / `PowerViewEditor`; `topbar/topbar-model.ts`): the server's when a nova-server address is known and the server has not refused the handshake (`util/server-mode.ts`, one rule for every view), the old mod's topics otherwise. System and the top bar's link cell are the server's `VESSEL_COMMS`, Propulsion's engines `VESSEL_PROPULSION` (`prp/PropulsionViewServer`, rows drawn by `EngineRow`), Thermal `VESSEL_THERMAL` (`thermal/ThermalViewServer`), Crew `VESSEL_CREW` (`crew/CrewViewServer`, drawn by `CrewList`), Science `VESSEL_SCIENCE` (`science/ScienceViewServer`). Every rack section has a server source. Add a server adapter beside the legacy one; do not build another presentation of a vessel.
- **Editor**: `EditorHud` = Nova's toolbar across the top (`components/editor/EditorToolbar`: the craft, history, files, launch, exit; open and save dialogs in `components/craft/`) and its tools bar across the bottom (`EditorToolsBar`: tool, symmetry, align; the two share one `useEditorActions`), Nova's parts browser at the left edge between them (`components/editor/parts/`: `PartsBrowser`, `PartTile`, and `PartCard`, the hover card with the turning part; the tree, search and click rules are pure functions in `browser-model.ts`; a click on a tile is `PICK_PART`, and while a part is held a click on a tile or the background is `DISCARD_HELD`), the rack (`EditorVesselPanel`: Staging, the staging stack in its wide layout; Tanks with the tank loadout editor `TanksView`/`TankRowEditor`; and Power), the part menu (right-click: part information, `PartInfoPopup`; the browser's card and it share `PartSheet`). All of it is nova-server's craft document, its previews and the catalogue (`staging/editor.svelte.ts`, `loadout/`, `craft/`); it reads no topic of the old mod.
- **The staging stack** (`components/staging/StagingStack`, `StageCard`) is Nova's own, KSP-style, copied once from Dragonglass and not shared with it: the same component in the editor (`EDITOR_CRAFT`; `layout="wide"`, a section of the rack, which scrolls it: a drag compensates for and auto-scrolls the nearest `[data-scroll-root]`) and in flight (`VESSEL_STAGING`, `staging/flight.svelte.ts`; compact, at the right edge where stock's stager is, placed by `StagerDock`, with a `cap`). Its menu and drag ghost are portalled to `<body>` (`util/portal.ts`). Where a drop goes and what a menu item asks for are pure functions (`staging/drop.ts`, `staging-actions.ts`).
- **The tracking station and map view are KSP's own**; Nova draws nothing over them (`tracking.ts` mounts an empty component and is not registered). **Nova UI never tracks a moving 3D position**: the page is composited a frame or more behind the camera. The game draws what lives in 3D; Nova's panels sit still; the link is which part or vessel is meant, by id.
- `src/sim/nova-sim.ts` is the dev stand-in for the old mod's topics (`?nova=off`, `&craft=full`); `dev.ts` serves `?scene=flight|editor|rnd|mainmenu|tracking` and the editor's `?doc=` fixtures against the topic-client mock.
- The bundle externalises `svelte`, `three`, `@threlte/core` and every `@dragonglass/*` specifier so it shares Dragonglass's runtime. Do not bundle Svelte.
- There are two data paths. **New:** server topics over WebSocket, protobuf generated from `proto/nova_topics.proto`, through `@nova/topic-client`. New views use this; nothing is hand-maintained. **Legacy:** topics published by the C# mod through Dragonglass, as positional JSON arrays with single-character kind prefixes, hand-maintained on both sides (C# in `legacy/Nova.Core/Telemetry/` and `legacy/Nova/Telemetry/`, TypeScript in `ui/apps/nova/src/telemetry/nova-topics.ts`; change both together). In flight the rack's sections without a server adapter are still fed by it (`telemetry/`, the `*Legacy` views); delete each legacy path once the server serves its subsystem.
- Player controls are topic operations plus a Svelte view. Never the stock part action window.
- Screenshots for a review, or any other picture made while working, go in `tmp/` at the root (gitignored), never into `specs/` or elsewhere in the tree.
- Pointer drags go through `util/drag.ts` (capture asked for, moves heard on the document): KSP's CEF was found to drop captured moves.
- The UI needs substantial further work; that is tracked separately from the re-architecture.

### Cross-repo ordering

CI checks out Dragonglass at `main` beside Nova. When a Nova change depends on a Dragonglass change, land the Dragonglass change on its `main` first.

## Conventions

- **Proto:** edit the `.proto` files, never the generated code. Field numbers can be reused; nothing needs to be `reserved`. Rust regenerates on `cargo build`; run `just proto` for C# (`nova.proto`) and `just ui-proto` for TypeScript (`nova_topics.proto`). Bump `PROTOCOL_VERSION_CURRENT` in `nova_control.proto` or `nova_topics.proto` when changing that file: both ends require equality.
- **No migration or fallback code** for old saves, crafts or protocol versions. If a schema change breaks a save, rebuild the craft.
- **Units:** SI, in the key names of the definition files: kg, N, J, W, s, litres. Electric charge is joules, its rate is watts. Fluids are litres and litres per second; densities are kg/L. A tank is a volume in litres with a default loadout, never stock units.
- **ModuleManager** is expected on a modded install and Nova runs alongside it, but Nova's own data is never a ModuleManager patch (D20). Other mods patch parts in memory only, so for anything KSP knows about a part, KSP's report is the truth and raw `.cfg` files are the offline fallback (`specs/part-data.md` §2). A modded install for reading ReStock's files is `~/games/KSP-restock` (made with CKAN: `mono ~/.local/opt/ckan/ckan.exe`, instance `restock`); never mod `~/games/KSP`.
- **Part data:** `data/Parts` is maintained by hand: edit the definition directly. Do not add a definition for a part nobody has designed, and do not tune numbers to make a comparison come out: `specs/part-data.md` §6 and `tools/stock-census/README.md` §3.4, §10 record where the old design misses its own goals.
- **Tests state invariants** (conservation, reach, limits, fairness), not just example outcomes. See `specs/solver-spec.md` §8. Server behaviour is tested through the protocol: the core driven in-process (`server/nova-server/tests/core.rs`, `power.rs`) or a real server process flown by the scripted client (`flight.rs`, `topics.rs`).
