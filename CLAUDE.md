# CLAUDE.md

Guidance for Claude Code when working in the Nova repo.

## What this is

Nova is a KSP 1.12.5 core mod that replaces stock KSP's simulation, persistence and UI to support true background multi-mission play. It is one of the HGS (Hypergolic Systems) mods; "Hypergolic Systems" was also Nova's old name and still appears in some identifiers.

Sibling projects:
- **Dragonglass** (`~/dev/dragonglass`, `$DRAGONGLASS_PATH`) — CEF + web UI for KSP. A UI layer only. Nova's UI is a Svelte app hosted by it.
- **kspcli** — agentic bridge for driving a running game (protobuf over UDP, Rust CLI + KSPAddon listener). Not checked out on the Linux dev box.

## Nova is mid re-architecture. Read this first.

On 2026-12-09 the project committed to a new architecture. **The code on `main` still implements the old one.**

| | Old (what `main` contains) | New (what we are building) |
|---|---|---|
| Simulation | `Nova.Core`, a C# engine loaded inside KSP | `nova-server`, a standalone Rust process |
| KSP mod | Owns vessels, saves, ticking, component state | A client: rendering, rigid-body physics, input, editor assembly |
| Saves, vessel construction, quickload, revert | Harmony surgery on stock KSP | Owned by the server; KSP's save path is a no-op |
| UI data | Topics published by the mod through Dragonglass | Topics served by the server, event-driven |

The design is in two documents. They are the source of truth for direction:
- [`docs/architecture.md`](docs/architecture.md) — ownership, protocol, vessel lifecycle (reconcile), saves, editor, milestones, open questions.
- [`docs/solver-spec.md`](docs/solver-spec.md) — what the resource solver must compute, and the invariants that test it.

Working rules during the transition:
- **Do not extend the old design.** `mod/Nova.Core` and the simulation parts of `mod/Nova` are the porting reference for the Rust server. Fix them only when asked.
- **The old resource solvers are known to be wrong** in specific cases (GitHub issues #1–#3). Do not copy their algorithms; implement to `docs/solver-spec.md`.
- **`docs/lp_hygiene.md` describes the old LP** and is partly inaccurate. Historical only.
- Server work happens on the `nova-server` branch, which carries `crates/nova-sim`, `nova-highs` and `nova-telemetry` imported from the earlier `origin/rust-simulator` spike. Their world, ephemeris and comms code is the starting point; their staging and process solvers are ports of the old designs and are to be replaced.
- The architecture review that led here is recorded as GitHub issues #1–#28.

Decisions that are settled (details in `docs/architecture.md` §2):
- Native code is Rust.
- KSP owns rigid-body physics for vessels in the physics bubble. This is hardcoded; do not design an abstraction for moving physics authority.
- The server owns all orbital mechanics, including SOI crossings. While a vessel is off rails, KSP's own recomputed orbit is suppressed in favour of the server's.
- Quickload and revert reconcile against the live scene and reuse existing part trees. Never rebuild the world.
- Part modules render from current server state, never from transitions, and hold no gameplay state.
- Nova replaces all stock behaviour modules, action groups and career state. No PAW controls (`UI_Toggle`, `[KSPEvent]`, `guiActive` fields) and no `[KSPField(isPersistant)]` state.
- No classic fuel lines. Tanks are marked as feeding particular stages.
- No backwards compatibility for save or craft files, or for the protocol. Old files can break freely.

## Build and test

```
just proto            # regenerate C# bindings from proto/nova.proto (output is gitignored)
just mod-build        # proto + Waterfall + Nova.sln (Nova.Core, Nova, Nova.Tests, Nova.Sim)
just mod-test         # C# tests
just test             # C# tests + Rust tests
just save-cli-build   # Rust save-file inspector
just ui-bootstrap     # symlink Dragonglass into ui/external + npm install
just ui-typecheck
just ui-build
just dist             # release/Nova.zip
just install ./game   # build + install into a KSP directory
```

KSP-in-the-loop tests (headless, stock KSP is enough):

```
just harness-smoke          # build + install driver, boot KSP, new game -> pad -> launch, quit. Exit 0 = pass (~100 s)
just harness-run <scenario> # scenarios live in crates/ksp-harness/src/scenarios.rs
just harness start          # detached instance; then: just harness status | cmd <name> k=v | wait <cond>... | log | stop
just harness cmd help       # list driver commands
```

- The driver (`mod/Nova.TestDriver`, stock-only, not in `Nova.sln`) is inert unless `NOVA_TESTDRIVER_PORT` is set. Line-delimited JSON over TCP on 127.0.0.1.
- Only one KSP instance at a time. Harness saves are named `nova-harness*`; never touch other saves.
- Wait for `flight_ready==true` before actuating. Staging in the first frames after a vessel unpacks leaves its situation stuck at LANDED.

Requirements:
- `$DRAGONGLASS_PATH` set to a Dragonglass checkout, for anything touching stubs or the UI.
- The Waterfall submodule initialised (`git submodule update --init external/waterfall`). `mod-build` fails without it.
- Mono, to run anything built for .NET Framework 4.8.

Known state (2026-12-09):
- **CI is green** (fixed 2026-12-09, PR #29). The .NET SDK is pinned to 8.0 in `global.json` because newer SDKs refuse to run .NET Framework tests on Linux; do not unpin it while `Nova.Tests` targets net48. Waterfall builds against `stubs/` unless `KSP_ROOT` is set.
- **On the Linux dev box `dotnet test` cannot run the C# suite**: the Ubuntu-packaged SDK has no .NET Framework test host. The projects build. CI is where the C# tests run. Ask before downloading a test runner.
- **`Nova.Sim` cannot load any craft containing an engine** (issue #24).
- **`just dist` packages macOS native libraries only** (issue #26).

## Layout

```
docs/                   # architecture.md, solver-spec.md (current); lp_hygiene.md (historical)
proto/nova.proto        # persistence schema for .nvs (save) and .nvc (craft); shared by C# and Rust
crates/                 # Cargo workspace
  save-cli/             # nova-save-cli: inspector for .nvs / .nvc (prints a subset of part state)
  ksp-harness/          # launches headless KSP and drives it: CLI + scripted scenarios
mod/
  Nova.Core/            # old C# engine, no KSP references. Porting reference.
  Nova/                 # KSP integration: KSPAddons, Harmony patches, PartModules, telemetry topics
  Nova.Tests/           # MSTest, references Nova.Core only
  Nova.Sim/             # old headless host for Nova.Core, used as a UI fixture server
  Nova.TestDriver/      # in-game test driver addon for the headless harness (stock KSP only)
ui/apps/nova/           # Svelte UI. Vite library build with one entry per scene
configs/overrides/      # ModuleManager patches -> GameData/Nova/Patches/
external/waterfall/     # git submodule: engine plume effects, a compile and runtime dependency
stubs/                  # KSP/Unity reference DLLs; stubs/dragonglass/ holds vendored Dragonglass DLLs
game -> ~/games/KSP     # local KSP 1.12.5 install (Linux)
```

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

- There are four scene entries: `mainmenu.ts`, `flight.ts`, `editor.ts`, `rnd.ts`. Each default-exports a Svelte component. `NovaUiOverrideAddon` registers them with Dragonglass's `SceneMapTopic`.
- The bundle externalises `svelte`, `three`, `@threlte/core` and every `@dragonglass/*` specifier so it shares Dragonglass's runtime. Do not bundle Svelte.
- Wire frames are positional JSON arrays with single-character kind prefixes, hand-maintained on both sides: C# in `mod/Nova.Core/Telemetry/` and `mod/Nova/Telemetry/`, TypeScript in `ui/apps/nova/src/telemetry/nova-topics.ts`. Change both together.
- Player controls are topic operations plus a Svelte view. Never the stock part action window.
- The UI needs substantial further work; that is tracked separately from the re-architecture.

### Cross-repo ordering

CI checks out Dragonglass at `main` beside Nova. When a Nova change depends on a Dragonglass change, land the Dragonglass change on its `main` first.

## Conventions

- **Proto:** edit `proto/nova.proto`, never the generated code. Field numbers can be reused; nothing needs to be `reserved`. Run `just proto` for C#; Rust regenerates on `cargo build`.
- **No migration or fallback code** for old saves, crafts or protocol versions. If a schema change breaks a save, rebuild the craft.
- **Units:** electric charge is joules, its rate is watts. Fluids are litres and litres per second; densities are kg/L.
- **Tests state invariants** (conservation, reach, limits, fairness), not just example outcomes. See `docs/solver-spec.md` §8.
