# Debug channel and `nova-dbg`: the development agent's way into a running nova-server

## Intent

Nova is developed largely by an agent (Claude Code) working on the Linux dev
box. Today the agent sees a running nova-server only through its log, the
topic channel's protobuf over WebSocket (unusable from a shell), and, on a
headless harness install, the test driver. It cannot look at what the server
holds while the owner plays on the laptop, cannot set up a situation in a
live session, and cannot ask the attached KSP about its own objects.

This work gives the agent a side door: a **debug channel** on nova-server and
a **CLI, `nova-dbg`**, that speaks it and prints JSON. It serves three uses:

1. **Debugging a live session.** The owner meets something odd on the laptop;
   the agent queries what the server believes at that moment.
2. **Setting up a scenario for the owner** to look at in game ("a station in
   LKO with a tanker 2 km behind it"), in the live session.
3. **Autonomous testing against a headless KSP**: driving the server and
   reading KSP interactively, without first writing a harness scenario.

It works whether or not a KSP is attached, and while one is.

A central capability is **evaluating C# inside the attached KSP**: the agent
sends an expression to the server, the server relays it to Nova.Client over
the control channel, the mod evaluates it with Mono's C# evaluator against
live objects (GameObjects, MonoBehaviours, PartModules, stock singletons),
and the result comes back as structured JSON.

## Goals

- Read the server's state: the world, vessels, resource groups and their
  simulations, trajectories, materialisation (proximity), the craft
  document, connected clients.
- Act on the server as a player and as a developer: every topic-channel
  command (the UI's operations) and every control-channel command (Launch,
  Stage, RequestScene, Quicksave, DevPlace, ...), whether or not KSP is
  attached.
- Read topics as JSON, once or as a stream.
- Evaluate C# in the attached KSP and get JSON back, on the laptop over
  Tailscale and on a headless install alike.
- Take a screenshot of the attached KSP (a PNG written where the CLI is
  run). Only a KSP with a real graphics device can: on the headless null
  device the request is answered with an error saying so.
- Drive the editor: every command on the craft document, from the debug
  channel, while the owner's KSP is in the editor; part-by-part building
  through stock's editor via evaluation (calling `EditorHooks`).
- Advance the world's clock with no KSP attached.
- Find a server without being told its ports: the laptop's fixed one and a
  harness instance's free ones alike.
- Generic over the protocols: a new command or topic in a `.proto` file is
  usable from `nova-dbg` with no CLI change.

## Non-goals

- An MCP server. A thin MCP wrapper over `nova-dbg` may come later; it is not
  part of this.
- Replacing the harness, its scenarios or the test driver. `nova-dbg` is for
  interactive work; scenarios stay the regression tests.
- A debugger for the UI, or reading Dragonglass.
- Changing what the topic channel serves to the UI.
- Time-travel, recording or replaying the core's inputs.

## Anti-goals (failure even if it works)

- **Any of it reachable without development commands on.** A player's
  ordinary server must not open the debug listener, and the mod must not
  evaluate code unless its server asked under that mode.
- **Breaking the core's determinism or making it panic.** Nothing a debug
  peer sends may make the core panic; introspection must not mutate state.
- **A second rule for anything.** Commands from the debug channel go through
  the same code paths as from KSP or the UI, not debug-only shortcuts that
  change the world in ways the protocols cannot (DevPlace already exists for
  that purpose).
- **Hand-maintained mirrors of the protocols** in the CLI, which would rot the
  first time a `.proto` changes.
- **Slowing KSP's frames** when nobody is evaluating anything.

## Constraints (from the code as it is)

- The control channel admits one KSP; a second Hello is refused `Busy`
  (`core.rs`, "another KSP client is connected"). The debug channel is a
  separate listener, not a second control client.
- The topic channel admits any number of clients and carries the UI's
  commands. `tools/scripted-client/src/topics.rs` already implements its
  client (handshake, subscribe, command).
- The core is synchronous and IO-free (`core.rs`); `net.rs` owns sockets and
  already handles one message outside the core (`KspLog`, routed to the
  welcomed control connection).
- Development commands are on with `--dev`, `--dev-commands` or
  `NOVA_DEV_COMMANDS=1`; the harness recipes and `just laptop-server` set
  them. The server announces itself as one JSON line on stdout
  (`main.rs`: control, topics, token, pid, log, ...).
- Server state types derive `Debug`, not `Serialize`.
- KSP's Mono ships no C# evaluator (`Mono.CSharp.dll` is not in
  `KSP_Data/Managed`); it must be shipped in `GameData/Nova`. Library DLLs
  must sort before the mod's in its GameData folder (CLAUDE.md).
- Every change to `nova_control.proto` bumps its protocol version; no
  backwards compatibility.

## Approaches considered

- **A. A debug channel plus a CLI (chosen).** A third listener on
  nova-server, defined in `proto/nova_debug.proto`, on only with development
  commands; a Rust CLI printing JSON. Works from any shell, composes with
  `jq` and scripts, usable from harness scenarios and Rust tests, and
  survives server restarts (the laptop loop restarts on every change) and
  harness instances on free ports, since each call names its server.
- **B. MCP inside nova-server.** Nicer as tools, but Claude Code connects to
  MCP servers at session start: a server not running then, or restarted
  later, is gone for the session. Each harness instance's free ports would
  need configuring; Rust tests could not use it.
- **C. CLI over the topic channel, with debug topics added.** No new
  listener, but puts debug internals and KSP evaluation into the UI's
  normative protocol.

The owner picked A.

For the language of KSP expressions, two options were weighed: **real C# via
Mono's evaluator (chosen)**, which ships `Mono.CSharp.dll` and allows
lambdas, LINQ and statements; or a small path language interpreted by
reflection (no DLL, read-only, no filtering). The owner picked C#.

## Design

### The pieces

```
nova-dbg ──debug channel (TCP, framed protobuf)──► nova-server ──control channel──► Nova.Client (KSP)
   │                                                   │                              evaluates C#
   └──topic channel (WebSocket)────────────────────────┘
```

- **`proto/nova_debug.proto`**: the debug channel's normative definition,
  with its own `PROTOCOL_VERSION_CURRENT`.
- **The debug listener** in nova-server (`net.rs`), opened only when
  development commands are on.
- **Two additions to `nova_control.proto`**: the server asks the client to
  evaluate (`DevEval`), the client answers (`DevEvalResult`).
- **The evaluator in Nova.Client**, with `Mono.CSharp.dll` installed beside
  the mod.
- **`nova-dbg`**, a Rust CLI in `tools/nova-dbg`, a workspace member.

### The debug channel

- **Transport:** TCP, the control channel's framing (`nova_proto::framing`),
  protobuf messages from `nova_debug.proto`. Request/response with ids, plus
  a stream for watches (below).
- **Opened only when development commands are on.** Bound on the same
  listen address as the other two listeners. Port: `--debug-port`; default
  any free port, 47603 with `--dev` (47602 is the scripted client's command
  port). `just laptop-server` gives it 47603 on the tailnet address.
- **Authentication:** a Hello carrying the server's token (the same token as
  the other channels) and the debug protocol version; refused otherwise, as
  on the control channel. Any number of debug connections at once.
- **Announcement and discovery:** the stdout announcement gains `"debug":
  "<host>:<port>"`. The server also writes the announcement to
  `<data dir>/server.json` at start (and removes it on a clean exit), so
  `nova-dbg` finds a server by its data directory: `nova-dbg --data-dir
  nova-data/laptop ...`, or `target/ksp-nova/NovaData` for a harness clone.
  `NOVA_DATA_DIR` is honoured, and an explicit `--addr` plus `--token`
  overrides discovery.

### What the debug channel carries

1. **Control-channel commands from a debug peer.** A debug request may carry
   any `nova_control.Command` (Launch, Stage, RequestScene, SwitchTo,
   Quicksave, DevPlace, ...). The core handles it exactly as from KSP
   (directives such as Reconcile, EnterScene, Separate go to the attached
   KSP as usual), and the `CommandResult` goes back to the debug peer. With
   no KSP attached, commands that need one (Quicksave's snapshot, a scene
   change) answer as they would on a server with no client: the builder
   makes each refuse with a clear message rather than wait forever.
   Commands that only KSP may send (ReportInstall, ReportPartGeometry,
   StructureChanged and the frame exchange itself) are refused from a debug
   peer: those are KSP's reports of its own state, not requests.
   **Editor commands are allowed** (NewCraft, OpenCraft, Undo, Redo,
   SaveCraft, Launch, and the topic channel's document operations). The mod
   already holds a `SetEditorCraft` it did not ask for until no report of
   its own is in flight; what it lacks is protection from its own stale
   report: a `StructureChanged` sent before a debug peer's change reaches
   the server after it and would overwrite it. `StructureChanged` therefore
   carries the revision of the last `SetEditorCraft` the editor held
   (`based_on`), and the server ignores (answers as stale, changing nothing)
   a report based on an older directive than the last it sent. A harness
   scenario swaps the craft under a live editor while a report is in flight.
4. **Advancing the clock with no KSP.** `Advance { ut | seconds }` and
   `Run { rate }` / `Stop`: with no control client the core advances the
   world as a frame would (resources, trajectories, events), the server's
   time driving `Run` (a timer in `net.rs` feeding the core ticks, so the
   core stays deterministic in its inputs). Refused while a KSP is attached:
   then KSP's frames own the clock. A KSP joining a world prepared without
   it is the resume design's problem (the laptop doc's next piece of work)
   and is not built here.
5. **Screenshot relay.** As the evaluation relay: `DevScreenshot` to the
   client, `DevScreenshotResult { png | error }` back, at the end of a
   rendered frame (`ScreenCapture.CaptureScreenshotAsTexture`), optionally
   scaled down. The control framing's 16 MiB limit holds a 4K PNG. Whether
   Dragonglass's overlay appears in it depends on how Dragonglass
   composites; the builder reports what it finds.
2. **Inspection of the server's state.** A request names a root and an
   optional selector; the answer is text. Roots: `world` (the whole mirror),
   `vessel <id>`, `group <id>` (the resource group: its vessels, its
   solver problem, its `Sim`'s state and clock), `trajectory <vessel id>`
   (patches and events), `proximity` (what is materialised and why, with
   distances), `craft` (the editor's document and history depth),
   `clients` (control, topic and debug connections), `config` (the core's
   `Config` and catalogue summary: parts, resources, warnings). The text is
   Rust's `{:#?}` of the structures, since they derive `Debug`; making them
   `Serialize` is not part of this. Inspection never mutates the core.
3. **Relay of a KSP evaluation.** The debug peer sends C# source and a
   timeout; the server relays it as `DevEval` to the welcomed control
   connection; the `DevEvalResult` is returned to the debug peer that asked.
   With no KSP attached the request is refused at once. On timeout the debug
   peer gets an error; a late result is dropped. The relay lives in `net.rs`
   beside the `KspLog` handling, outside the core: evaluation does not touch
   the world, and keeping it out of the core keeps the core's inputs what
   the simulation depends on. (Anything an evaluation changes in KSP reaches
   the server the way any change in KSP does: through the frame exchange.)

The topic channel is **not** proxied: `nova-dbg` opens the topic WebSocket
itself, with the address and token from discovery, reusing the scripted
client's topic library (moved into a shared crate if that is cleaner).

### The control-channel additions

- `ServerToClient.DevEval { uint32 id; string code; }`
- `ClientToServer.DevEvalResult { uint32 id; oneof { string json; string error; } }`

The server sends `DevEval` only when development commands are on, and the
`Welcome` already tells the client whether they are (if it does not, it
gains a flag). The client evaluates only when its `Welcome` said so, and
otherwise answers with an error. Protocol version bumped.

### The evaluator in Nova.Client

- **Mono's C# evaluator** (`Mono.CSharp.Evaluator`), from a `Mono.CSharp.dll`
  that loads in Unity 2019.4's Mono. The builder chooses the build: the
  first task is a spike that loads it in the headless KSP and evaluates
  `FlightGlobals.ActiveVessel`. UnityExplorer ships a build known to work
  on this Mono; Mono's own 4.x/5.x `Mono.CSharp.dll` may also. Its licence
  (MIT/X11) must allow shipping it; installed by `client-install`, `just
  laptop` and the harness clones, sorting before `Nova.Client.dll`.
- **Created lazily**, on the first `DevEval` of a KSP process, with every
  loaded assembly referenced (`Assembly-CSharp`, UnityEngine modules,
  `Nova.Client`, other mods) and usual `using`s (`System`, `System.Linq`,
  `System.Collections.Generic`, `UnityEngine`). The evaluator's state
  persists for the KSP process, so a variable defined in one call is there
  in the next (`var v = FlightGlobals.ActiveVessel;` then `v.parts.Count`).
- **Runs on Unity's main thread**, in the client's message handling, one
  evaluation at a time. Exceptions, compile errors and an expression with no
  value are answered as errors (compile errors with their messages).
- **The result becomes JSON** by a serialiser in Nova.Client:
  - null, booleans, numbers, strings, enums (by name) as JSON values;
  - `Vector2/3/4`, `Vector3d`, `Quaternion`, `QuaternionD`, `Color` as arrays;
  - lists, arrays and other `IEnumerable`s as arrays; dictionaries as objects;
  - other objects as objects of their fields and properties, public and
    private, with the type name under `"$type"`;
  - `UnityEngine.Object`s as their type, name and, for components and
    GameObjects, the path in the scene hierarchy; their members are
    expanded only at the top level;
  - a depth limit (default 2, settable per request), a cap on elements per
    collection and on total size, and cycles cut (`"$ref"`); a member that
    throws on read is reported as its error, not fatal to the rest.
- Not running at all when no `DevEval` arrives: no per-frame cost.

### `nova-dbg`

A Rust binary in `tools/nova-dbg`. All output is JSON on stdout (one
document, or one per line for streams); errors on stderr with a nonzero
exit. Generic over the protocols: commands and topic payloads are JSON in
the `.proto` field names, converted by serde derives on the generated types
(`nova-proto`'s build adds them).

```
nova-dbg [--data-dir DIR | --addr HOST:PORT --token T] <subcommand>

  status                         the announcement, connected clients, KSP attached or not, scene
  inspect <root> [id]            world | vessel N | group N | trajectory N | proximity | craft | clients | config
  control '<Command JSON>'       any control-channel command, e.g. '{"dev_place": {...}}', '{"stage": {}}'
  op '<topic Command op JSON>'   any topic-channel command (the UI's operations)
  topic <kind> [id] [--watch]    a topic as JSON, once or as a stream (Ctrl-C ends)
  ksp '<C#>' [--depth N] [--timeout S]   evaluate in the attached KSP
  ksp -f file.cs                 the same from a file
  screenshot [-o out.png] [--width N]   a PNG of KSP's screen
  advance <seconds> | run <rate> | stop  the clock, with no KSP attached
```

Convenience subcommands for frequent things (`place`, `launch`, `stage`,
`scene`) may be added on top of `control` by the builder if they make
scenario setup markedly shorter; the generic forms come first.

### Tests

- **Core / server (Rust, `server/nova-server/tests`):** the debug listener is
  absent without development commands; a wrong token is refused; a control
  command from a debug peer has the same effect as from the control
  connection and its result reaches the debug peer; KSP-only messages from a
  debug peer are refused; inspection does not change the world (the save
  bytes before and after are equal); malformed debug input does not panic
  the core.
- **Relay:** the scripted client answers `DevEval` (it evaluates nothing; it
  echoes, or refuses with an error) so a test drives debug peer → server →
  client → server → debug peer, including the timeout and no-KSP refusal.
- **`nova-dbg`:** an end-to-end test against a real `nova-server --dev`
  process: discovery from the data directory, `status`, `inspect world`,
  `control` DevPlace, `topic` read.
- **KSP-in-the-loop:** a harness scenario on the pruned clone: the evaluator
  loads, `FlightGlobals.ActiveVessel.vesselName` matches the server's
  vessel, a compile error and an exception come back as errors, a variable
  persists between calls, and a deep object serialises within the limits.

### Documentation

- `CLAUDE.md`: a short section on `nova-dbg` (discovery, the laptop's data
  directory, the harness clones', the subcommands), in the build-and-test
  part.
- `specs/architecture.md` names the debug channel among the channels, as a
  development-only channel defined by `nova_debug.proto`.
- A project skill for the agent (`.claude/skills/nova-dbg/SKILL.md`) may be
  added so the agent reaches for it; the builder decides once the CLI
  exists.

## Calls made by the agent (not discussed with the owner)

- Wire format: framed protobuf like the control channel, not JSON lines.
- The topic channel is used directly by the CLI, not proxied.
- Server inspection is `Debug` text, not structured JSON (`Sim`, `Sims`
  get hand-written `Debug` impls where they lack one).
- JSON in the CLI uses the `.proto` names for fields, oneofs and enums
  (pbjson or an equivalent serde configuration), not prost's raw shape.
- A debug connection never keeps a server alive: it does not count for the
  linger or the laptop loop's restart.
- The KSP evaluation relay lives in `net.rs`, outside the core.
- Discovery through `<data dir>/server.json`.
- Port 47603 under `--dev` and for the laptop.
- Evaluator state persists across calls within a KSP process.

## Left to the builder

- Which `Mono.CSharp.dll` build, after the spike. If none loads in KSP's
  Mono, the fallback is the reflection path language (member access,
  indexers, calls with literal arguments, private members, static types),
  not dropping evaluation.
- The exact shape of `nova_debug.proto` messages and how the core attributes
  results to a debug peer.
- How each KSP-dependent command answers with no KSP attached.
- The serialiser's limits' defaults beyond depth.
- Whether to add convenience subcommands and the agent skill.
