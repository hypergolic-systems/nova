# Nova roadmap

The order Nova is built in. This is a plan, not a specification: what each piece must do is in the specs (`game-design.md` for the vision and its stages, `architecture.md` and `solver-spec.md` for the system, `design/` for behaviour). The plan changes as the work does.

## Server and client milestones

The order the server, the KSP client and the editor are built in. Section references are to [`architecture.md`](architecture.md).

1. **Foundations.** CI; a headless KSP harness that reaches flight with a scripted check; the `rust-simulator` crates (`nova-sim`, `nova-highs`, `nova-telemetry`) imported as files, the spike branch not merged.
2. **Solver.** The spec, an invariant test suite, a reference solver, a fast solver that matches it and meets the scale targets, and the event-driven time layer with cycle skipping.
3. **Server skeleton.** Process lifecycle, handshake, both channels, world, save and load, quickload and revert by reconcile, one resource simulation per resource group (D25) advanced on worker threads (D26), propellant reach and drain rank from staging; and the scripted client, the stand-in for KSP with point-mass physics, pause and physics warp.
4. **Vertical slice.** One craft with tanks, two engines, a decoupler, a battery and a probe core: launch, fly, stage, quicksave, quickload, revert, all through the server, with the Nova client in headless KSP. The server reads part definitions from Nova's own files and takes attach nodes from what KSP reports; it separates vessels itself and tells KSP the result; KSP reports breakage explicitly; the server chooses the active vessel and KSP follows.
5. **Lifecycle.** Staging, split, part destruction, docking and undocking (as `Separate`) in the game.
5a. **The world beyond one flight.** Every vessel on rails propagated on patched conics against KSP's body table, with SOI changes and impacts as events; the rails handoff both ways; background vessels as ghosts in KSP's tracking station and map view; physics range decided by the server; quicksave, quickload and revert with several vessels; a destroyed root ending at a controllable vessel or at the tracking station.
6. **Editor.** The craft built in stock's editor and held by the server as a document (§9): part ids, default staging, tank loading, staging and loadout commands, history, craft files, copies, previews, feed marks and decoupler options.
7. **Component port.** The remaining component kinds from `Nova.Core`, each on the trajectory primitives where they have nonlinear dynamics.
7a. **Aerodynamics** ([`design/aero.md`](design/aero.md), architecture §5.8; the plan in `docs/superpowers/specs/2026-12-16-aero-design.md`). Part shapes from KSP's models and the vessel's aerodynamic model built on the server, shown first as the editor's analysis with stock's aerodynamics still flying; then flight on the server's model with stock's drag and lift off; then wings' interactions, control surfaces, flaps and spoilers, parachutes and aerodynamic loads.
8. **Comms, science, crew, career.**

## Specs to write

Systems with no behaviour spec in [`design/`](design/README.md) yet, in the order they should be written, with what is already settled and the questions each must answer.

### Command and control

Probe cores and their store of commands, SAS, reaction wheels, RCS, attitude: [`design/command.md`](design/command.md) and [`design/control.md`](design/control.md). ENG-12, ENG-17 and ENG-19 depend on them.

- Settled: SAS, its modes and the sharing of attitude work among gimbals, reaction wheels and RCS are the server's, run in the same physics step as the motion they control; KSP reports the player's input (`architecture.md` D23). The server computes every force and every contact and integrates (D27, D30); KSP draws the result (D31).

### Thermal

The coolant loop, radiators, evaporators, and what puts heat on it: [`design/thermal.md`](design/thermal.md). ENG-18's heat waits on the ion engine.
- To write, in this order: reactors and a hotter loop for them (NaK, about 800 K); mining and resource conversion; cold, heaters, and loops shared by docked vessels.
- Settled: overheating holds equipment back and does nothing worse (THERM-7). Wear is one system for every kind of hardware, with a spec of its own, not a rule in this one.

### Vessel lifecycle, time and warp, the tracking station

Mostly settled in [`architecture.md`](architecture.md); a spec states it in the player's terms. Started in [`design/vessels.md`](design/vessels.md), which so far holds only break-up and what the player flies next (VES-1).
- Settled: the tracking station is stock's; Nova's UI never tracks moving 3D positions. A layer over it (hover cards) is a design issue.
- Settled: a background vessel's resources may lag the clock only while no UI is subscribed to them and nothing else is changing them, and an event that should stop time warp is never passed.
- Open: a background vessel in an atmosphere: follow its orbit to impact (provisional), destroy it below about 1 kPa as stock does, or apply the server's aerodynamics (D27, D28) to it on rails? (`architecture.md` §13 item 4, `design/aero.md` AERO-5.) Drag on rails would come from the server's aerodynamic model, but an unstable craft that would break up under physics would then aerobrake whole on rails; it is not a requirement.
- Open: which vessels are materialised: by distance from the active vessel, 2.3 km in and 2.5 km out? (`architecture.md` D22.)
- Open: which events are critical enough to stop warp? (`architecture.md` §13 item 10.)
- Open: background simulation on the workers, run ahead of the clock to a proven horizon? (`architecture.md` §13 item 10.)
- Open: approximate cycle skipping (`solver-spec.md` §6.5, §9 question 17).
- Open: one calendar: durations use the Kerbin six-hour day while boil-off uses the Earth day (`ui-design.md` §11 item 1).

### Science

Parts are physical instruments that observe the environment at the spacecraft; KSP's science system is discarded (`part-data.md` §10 decision 6).

### Crew and life support

- Settled: cabin atmosphere is a store distinct from tanks; cabin CO₂ is a hazard level and cannot be vented (TANK-21).
- Open: cabin CO₂ capacity: a full cabin store throttles the crew, which contradicts the above (`solver-spec.md` §3.4).

### Docking ports and landing legs

Docking and undocking (as a separation, STAGE-9), and the landing legs' motors and starting poses (POW-24, EDIT-38).

### Notices

- Open: who raises notices in flight, and with what severity?
- Open: how notices are presented (alerts, an annunciator) is a design issue.

### Career

- Open: what Recover is worth (`architecture.md` §13 item 8).
- Open: launch checks against career state (EDIT-31).
