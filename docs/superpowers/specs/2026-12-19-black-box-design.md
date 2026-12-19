# Black box: journals of the server's inputs, and their replay

## Intent

Nova is developed by testing features in a running game (the laptop, a
headless harness, a hand-started KSP on the VNC display). When something
unexpected happens, the server's log and a look at its state afterwards are
often not enough to tell why, and the event may not happen again on demand.

nova-server is deterministic: the same inputs give the same outputs
(`core.rs`; `Core::handle(now, input)` is its one entry point). So a record of
what it was fed is a complete record of what it did. This work adds:

1. **A black box, always recording.** While developing, the server writes
   *journals*. A journal starts at a load, with the full state the server
   loaded, and then holds every input it was fed. It records inputs only:
   because the binary is deterministic, the inputs are all a replay needs.
   That makes it cheap enough to leave on all the time, in case something
   goes wrong.
2. **A replay tool that explains.** It feeds a journal through the same
   binary and writes detailed, timestamped logs of the subsystems asked for:
   physics, the resource solver, attitude, aerodynamics, trajectories,
   structure. None of that detail is computed or written while playing. It
   also gives the server's whole state at any point, through the debug
   channel's `inspect`.
3. **Artifacts that outlive the build.** A journal dies with its binary. So
   what a replay finds that is worth keeping is extracted into forms any
   later build can read: the subsystem logs themselves, and the world at a
   chosen tick as an ordinary save file (a starting point for a regression
   test or a later look).

It is a development tool for Nova's developers (the owner and the agent).
It is not a player feature.

## Goals

- **Every journal is self-contained.** One file holds everything needed to
  recreate every event that follows exactly: the loaded world as serialized
  bytes (never a reference to a save file), and all other state the server
  carries across a load (below). A journal copied to another machine or
  kept after the data directory is wiped replays the same.
- **A new journal starts at every load**: a new game, the resume of the
  persistent save on entering a game scene, a load, a quickload, a revert to
  launch (restored from memory, so its world is written out from that
  snapshot), a revert to the editor.
- **Journals capture everything from KSP that the server cannot recompute**,
  because they record the inputs that carried it: terrain quads, launch
  sites' scenery, `ReportInstall` (which parts exist, attach nodes, bounds,
  bodies, launch site), `ReportPartGeometry` (with its meshes resolved as the
  network layer resolved them), the player's input samples, editor reports,
  and the UI's and debug channel's commands. All of this also goes in the
  header for state that came before the load.
- **Replay reproduces the run exactly**, because the binary is
  deterministic. Nothing is checked live: the tests below prove it on
  recorded runs.
- **Recording costs nearly nothing.** The live server does no tracing and
  no extra computation. It copies each input, and a writer thread does the
  rest.
- **Ground truth out of a replay**, by subsystem: timestamped logs (tick,
  UT) of what each subsystem computed, narrowed to vessels and a time
  window. There is also `--until`, which stops at a point and leaves the
  debug channel open.
- **Extraction**: a replay writes the world at a tick as a save file, and
  keeps its subsystem logs as files that do not depend on the build.
- **On whenever development commands are on** (`--dev`, `--dev-commands`,
  `NOVA_DEV_COMMANDS=1`: the laptop server, the harness clones,
  `just server-dev`). It can be switched off with a flag.

## Non-goals

- Recording a player's ordinary server. With development commands off, no
  journal is written.
- Replaying KSP. Replay is of the server alone; what KSP drew is not
  reproduced, only what the server sent it.
- Reverse stepping or editing a journal's inputs to try a variant. A later
  piece of work may add them, and the format should not prevent them.
- Starting a journal anywhere other than at a load (no mid-session
  checkpoints of the server's whole internal state).
- Compatibility across builds. A journal replays only on the binary that
  wrote it. The recorder stamps the journal with a hash of its own
  executable, and replay refuses a journal stamped by another binary (the
  owner's choice). Binaries are not archived: whatever is worth keeping past
  the next rebuild is extracted as an artifact first. There is no migration.

## Anti-goals (failure even if it works)

- **A journal that replays differently from what happened.** Determinism
  and a complete header are what make replay true. The tests prove both on
  every kind of load, because nothing checks them live.
- **Recording that changes what the server does**: no change to the
  timing of ticks, to the core's outputs, or to its determinism. Writing a
  journal must not stall the tick loop; it is done off the core's thread.
- **A second code path for replay.** Replay drives the same `Core::handle`
  with the same inputs. There is no replay-only simulation or shortcut in the
  core. The replay-aware piece is the pair that writes and restores a
  journal's starting state (below). It does not change what the core does
  with an input.
- **IO in the core.** The core stays free of IO for the journal too: it
  hands what it needs to record to the network layer in its `Output`, as it
  does scenery for the cache.
- **Journals that fill the disk.** Retention is bounded.

## Constraints (from the code as it is)

- **Inputs.** `net.rs` calls `core.handle(start.elapsed().as_secs_f64(),
  input)` for every input. `now` is wall time and must be recorded with each
  input. `ReportPartGeometry` meshes are resolved by `net.rs` before the
  call. The journal records the input as the core receives it, after
  resolution.
- **Disk reads are not recorded** (the owner's call: the black box is for
  simulation bugs). A load is covered anyway, because the header holds the
  world as it was after the load. Replay runs in a scratch data directory,
  emptied of an earlier replay's saves and craft files. The craft files
  the data directory held at the load travel in the header (they are part
  of what the server carries across it), so a craft saved before the load
  and opened after it is reproduced; every other file is the replay's own
  writing.
- **What survives a load** (`replace_world`, `core.rs:2032`, resets the
  rest). The header must hold it all, in serialized form:
  - the ground the old timeline kept (`world.terrain`, merged into the new
    world);
  - the catalogue as KSP's reports left it: rebuilt in replay from its
    sources, meaning the definition files' bytes, the `PART` configs' titles,
    the meshes the server read, and the recorded `ReportInstall` and
    `ReportPartGeometry`, put through the same code;
  - the scenery cache's records;
  - the editor's document, its history and saved-craft state, the
    pre-launch document and history, `launch_snapshot`,
    `prelaunch_snapshot`, `last_payloads`;
  - the connections and their state: which control client is welcomed,
    each topic connection's subscriptions, debug connections, the real-time
    session key and epoch;
  - the clock (tick, `now`, warp, pause), the server's `Config` and
    announcement, the worker count (which must not matter: replay may use
    any).

  That list is a reading of the code today, not a promise. The test is that
  a journal taken at each kind of load replays to the same outputs as the run
  that recorded it. Whatever that test finds missing goes into the header.
- **The load happens partway through a `handle` call**, and much happens
  after `replace_world` in the same call: `save_persistent`, the scene
  change and `reset_bubble`, the editor state restored by a revert, and
  `solve_dirty`, `tell_active` and `flush_topics` at the end of `handle`.
  So a journal starts from the core's state **just before the load**: the
  state the load does not reset (the list above), and the bytes the load
  reads. Its first input is the loading input itself, so the load and
  everything after it in that call run again through `handle` in replay,
  and nothing a load resets or works out again needs serializing. The core
  gets one pair of functions (our call):
  - one takes the carried state into the header as the load op goes ahead,
    before `replace_world`;
  - the other builds a `Core` from a header, and holds the header's save
    bytes for the loading input to read in place of the file.

  This puts the core in states no input reaches (the editor's undo history,
  topic subscriptions), and that is intended. `Core` has about 70 fields,
  and the builder goes through every one of them: each is either carried
  or noted in the code (`core/carry.rs`) as reset by the load, set by each
  input, or worked out again. Where Rapier's state would carry the old
  timeline's history (its handles, its broad phase), the load builds each
  body's physics anew from the ground it keeps, in a fixed order, as a
  restored core does.
- **The aero model cache** (`AeroModels::kept`) survives a load on purpose
  and is not serialized (our call). A kept model is the same bits as a
  rebuild from the same inputs, by the aero design. Replay starts with an
  empty cache and must still give the same outputs. If the test shows a
  difference (a rebuild's timing showing in outputs), the cache's keys are
  put in the header and the models rebuilt from them at restore.
- **Size.** Inputs are small per tick (a 50 Hz sample, a few commands). The
  large items are terrain quads, scenery and the world at the start. Records
  are length-delimited protobuf. They are compressed if size calls for it.

## Approaches

Three ways were considered:

- **A. One journal per server run, from startup.** Faithful by
  construction, but reaching an event an hour in means replaying the hour
  through every quickload, and a journal does not start with the loaded
  world.
- **B. A new journal at every load** (chosen). Each journal starts with the
  full loaded world and everything else the server carries across a load,
  then the inputs. It is short (from the last quickload before the oddity)
  and self-contained. Its one risk is carried state that is missed, which
  the record-and-replay tests catch.
- **C. Periodic checkpoints of the server's whole state.** This needs every
  internal structure serializable (Rapier's contact caches, the solver's
  state), which the save does not hold today. Ruled out.

The owner chose B and added that the journal is self-contained: it starts
with the save's bytes, and holds all other state needed to recreate every
following event exactly.

## The design

### Format

`proto/nova_journal.proto` is the normative definition, like the other
channels. A journal file, `<data dir>/journal/<server start>-<n>-<kind>.nvj`
(kind: `new-game`, `resume`, `load`, `quickload`, `revert-launch`,
`revert-editor`), is a sequence of length-delimited records:

1. **Header**: the hash of the server's executable, the build string, the
   kind of load, the server's `Config`, the bytes the load reads (the save
   file, or a revert's snapshot; none for a new game), the catalogue's
   sources, and the state carried across the load (above).
2. **Input**: `now`, and the `Input` as the core received it: connection
   id, and the control, topic, debug or real-time message, or a tick.
   Opened and closed connections are inputs too.

A journal ends where the next begins, or when the server exits. A server
that dies mid-write leaves a journal that is readable up to its last
complete record.

### Recording

- The core marks the start of a journal in its `Output` (with the header's
  contents) in the call that loaded.
- `net.rs` hands inputs and headers to a writer
  thread over a channel, so the tick loop never waits on the disk.
- Retention: the journals of the latest run (a run is one server process),
  plus the run before it (our call). On the laptop, KSP's `Goodbye` ends the
  server and the loop starts a fresh one at once, so keeping the latest run
  alone would delete the evidence the moment the owner quits KSP to report
  something. Older runs are deleted when a server starts.
- `--journal off` switches it off. `nova-dbg status` names the current
  journal's file.

### Replay

Replay is a subcommand of the server, `nova-server replay <journal>`, so the
binary that replays is the binary whose hash it checks. It refuses a journal
stamped by another executable and names both hashes.

- **Subsystem logs**: `--trace <subsystem,...> [--vessel N ...] [--from
  <tick|ut=..>] [--to <tick|ut=..>] --out <dir>`. Replay writes one JSON-lines
  file per subsystem, `<dir>/<subsystem>.jsonl`. Every record carries the
  tick and the UT, and the vessel or resource group it is about. The first
  subsystems, each logging what that code already computes:
  - `physics`: per vessel in the physics, per step: pose, velocity and spin;
    the forces and moments on it by source (gravity, thrust, aero, contact);
    contacts; each joint's load against its limit; breakage and crash
    decisions.
  - `attitude`: per controlled vessel, per step: mass properties, the
    actuator columns, each level of the allocation's linear program and its
    result, and SAS's target and error.
  - `aero`: model builds (key, why, which parts), and per step each part's
    flow (Mach, angles, dynamic pressure) and force.
  - `resources`: per group, per advance: the solver problem's summary, the
    flows and levels it gave, the events that bounded the advance, and
    shortages.
  - `trajectory`: patches made, SOI changes, impacts, rails transitions.
  - `structure`: separations, destroyed parts, active-vessel choices,
    materialisation and reconciles, with the directives sent.

  The builder adds more as they are wanted (comms and command ledger,
  thermal, science, the editor's previews), each in the same form.
- **Stop and look**: `--until <tick | ut=...>` replays to there, then serves
  the debug channel on a free port, with a `server.json` the same as a live
  server's, so `nova-dbg --data-dir <replay dir> ...` works (our calls):
  - `inspect` reads the core directly, without going through `handle`. It is
    read-only, so it does not disturb the replay.
  - `advance <n>` feeds the journal's next n ticks' inputs, writing traces.
  - `control` and `op` go through `handle` as live and are logged, with
    their tick, in the trace output and in `status`. Replay goes on from the
    state they made: `advance`, the traces and `--save-at` all keep working.
    The journal's later inputs no longer match what happened, which is the
    developer's lookout (the owner's call: a debugging tool, not a
    certification).
- **Extract**: `--save-at <tick | ut=...> --out <file>` writes the world at
  that point as an ordinary `.nvs` save. Like the subsystem logs, it is an
  artifact any later build can use: loaded to look again, or made the start
  of a regression test.
- `--sim-threads <n>`: replay on another worker count, which must give the
  same results (the core's same-bytes-on-any-workers rule).

**How tracing reaches the subsystems** (our call): the core holds an
optional tracer, absent in a live server. Each traced subsystem checks it
and, only when it is present, records what it has just computed. The
tracer is write-only: nothing reads it back, so traced and untraced runs give
the same outputs. Records pass from the core to `replay` in `Output`, like
everything else the core hands out (no IO in the core). Workers on the
pool record into per-group buffers, which are merged in group-id order, so
trace files are also the same bytes on any number of workers.

### Tests

- End-to-end tests (`--lockstep` with the scripted client) record a journal
  for every kind of load, then replay it. Every output of the replay must
  equal the recorded run's, which the test captured, on 1 and on several
  worker threads. This is the test that the header holds everything carried
  across a load.
- A journal truncated mid-record replays up to its last complete record.
- Tracing changes nothing: a replay with every subsystem traced gives the
  same outputs as one with none.
- Replay refuses a journal stamped by another executable.
- A save extracted with `--save-at` and loaded gives the world the replay
  had at that tick.
- With development commands off, no journal is written.

## Left to the builder

- The hash of the executable (any strong hash of the file's bytes).
- The exact fields of each subsystem's records beyond the lists above
  (named for what the code already computes; no new computation for a
  log's sake beyond what makes it readable).
- Compression.
- How replay rebuilds the catalogue from its recorded sources: by the
  same functions startup and the report handlers use.
- Updating `CLAUDE.md` (the debug-channel section) and
  `specs/architecture.md` where it describes development tooling.
