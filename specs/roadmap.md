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
8. **Comms, science, crew, career.**
