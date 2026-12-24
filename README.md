# Nova

> ⚠️ **Early development.** Nova is pre-release and under active, breaking churn. Only the **macOS / Apple Silicon** path is implemented today — Intel Macs, Linux, and Windows are not yet supported. Expect sharp edges.

Welcome to KSP Nova! This is an ambitious project for KSP 1.x to overhaul the game's core mechanics and unlock its full potential.

Nova starts with a redesign of the core spacecraft simulation engine, with a focus on the spacecraft as a cohesive set of systems. Multi-vessel simulation is a core feature, so the system scales from small suborbital rockets to large space stations or even colonies (potentially).

Nova emphasizes science gathering over time. Missions and experiments build on each other to increase your understanding of the universe, and unlock new capabilities along the way.

Science also drives simulation capabilities, which play a core role in your space program. Initially, exploratory missions are shots in the dark, but as you gather information about the planets, your ability to simulate future missions and validate designs grows. The most ambitious missions should always be pushing the limits and carry that element of risk and excitement.

Supporting these shifts is an overhaul of the game's UI, leveraging [Dragonglass](https://github.com/hypergolic-systems/dragonglass) to replace stock's UI with a from-scratch modern interface.

## Build

Requires `dotnet`, `cargo`, `just`, `npm`, and a copy of KSP 1.12.5 for anything that runs the game.

```sh
just server-build      # build nova-server
just test              # run the Rust test suites
just plugins-build     # build the KSP plugins (Nova.Client, the test driver)
just ui-build          # build the UI (needs $DRAGONGLASS_PATH)
just harness-smoke     # boot KSP headless and launch a vessel
```

## Layout

- `specs/` — the game design, the behaviour specs (`specs/design/`), the architecture and protocols.
- `server/` — Rust: `nova-server`, which owns the simulation, and its crates.
- `plugins/` — KSP mods: `Nova.Client` (KSP as a client of the server) and the test driver.
- `ui/` — the Svelte UI, hosted by Dragonglass.
- `tools/` — Rust: the KSP test harness, the scripted client, the save inspector, the stock part census.
- `legacy/` — the old in-game engine and mod, kept as the reference for porting.
- `proto/` — schemas shared by the server, the plugins and the UI.
- `data/` — Nova's part and resource definitions.
- `stubs/` — stripped KSP/Unity managed DLLs used as build references.

## License

MIT — see [LICENSE](LICENSE).

The scanned surfaces the ground's textures are made from are in a repository of their own and are CC0 1.0: see [their credits](tools/terrain-shaders/CREDITS.md).
