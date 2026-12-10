# Nova topic channel: UI ↔ nova-server

Status: **proposal for review** (2026-12-09). Nothing here is decided except what `architecture.md` already decides (D14, D15, §4). Open questions are collected in §12.

This document specifies the WebSocket protocol between the UI and `nova-server`. The schema is [`proto/nova_topics.proto`](../proto/nova_topics.proto); where this text and the schema disagree, fix one of them. A TypeScript client (`ui/packages/topic-client`) and a temporary mock server (`ui/packages/topic-client/mock`) implement this draft, and the flight Tanks panel runs on it.

It departs from `architecture.md` §4 in one respect: that section says the existing positional-JSON frames "stay for now". This proposal replaces them, because the task that produced it asked for a single shared schema and no compatibility is owed to the old format.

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

The server listens on the loopback interface only. Any web page open in a browser on the same machine can reach a loopback WebSocket, so the server requires the `token` in `Hello` and should also check the `Origin` header. A server started with a development flag accepts an empty token.

## 3. Transport and framing

- One WebSocket. Binary messages only; a text message is a protocol error.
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

### 4.2 Server-clock offset

All server timestamps (`server_time`) are seconds on the server's monotonic clock, not wall-clock time. The client estimates `offset = server_now − local_now`:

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

The server should treat a client that stops answering as gone; the client should close a socket on which three consecutive pings went unanswered. (The client in this repository does not implement the second yet.)

## 5. Topics

### 5.1 Addressing

A topic is `TopicRef { kind, id }`. `kind` is a `TopicKind`; each kind has a fixed **scope** that says what `id` is:

| Scope | `id` | Defined now | Planned (indicative) |
|---|---|---|---|
| World | empty | `CLOCK`, `SESSION`, `VESSELS` | `CATALOG` (resources, tiers, part definitions), `SCIENCE_ARCHIVE`, `CREW_ROSTER`, `CAREER`, `SAVES`, `EDITOR_CRAFT`, `EDITOR_PREVIEW` |
| Vessel | vessel id | `VESSEL_STRUCTURE`, `VESSEL_TANKS` | `VESSEL_SUMMARY`, `VESSEL_POWER`, `VESSEL_THERMAL`, `VESSEL_PROPULSION`, `VESSEL_COMMS`, `VESSEL_ORBIT`, `VESSEL_CREW`, `VESSEL_SCIENCE`, `VESSEL_STAGING` |
| Part | part id | none | `PART_DETAIL` (one part's full component state, for an inspector) |

Ids are opaque strings minted by the server. They are never reused within a save.

**Granularity.** Vessel topics are cut by subsystem, not by part. A panel subscribes to one topic for the vessel, and the topic lists only the parts that have that subsystem. This is the fix for issue #19, where each of six panels subscribed to three topics for every part. Subsystem topics are *keyed* by part id and send deltas (§5.3), so a change to one part costs one entry, not the vessel.

Static data does not ride on dynamic topics. Display names, units, densities and tier tables belong in `CATALOG`, sent once, which is what removes the tables duplicated in the UI (issue #22).

### 5.2 Subscribing

- `Subscribe { sub, topic }`. `sub` is a non-zero number chosen by the client, unique among its live subscriptions on this connection.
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

## 6. Time-varying values

### 6.1 The clock

`CLOCK` is a topic like any other, except that the client library subscribes to it for the life of the connection.

```
Clock { ut, rate, paused, server_time, epoch }

server_now = local_now + offset
ut(now)    = ut + (paused ? 0 : rate) × max(0, server_now − server_time)
```

- `rate` is UT seconds per real second: 1 at normal speed, the warp factor under warp. `paused` overrides it. `rate` is kept while paused so the UI can show the warp setting.
- The server sends a `Clock` frame when `rate`, `paused` or `epoch` changes, and whenever the UT this formula would give has drifted from the true UT by more than a tolerance. KSP is the time master (architecture §6) and does not hold its nominal rate under load, so `rate` should be the rate actually observed, and drift corrections are expected. Tolerance: §12, Q4.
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

### 6.5 Discontinuities: load, quickload, revert

`Clock.epoch` identifies a timeline. Any operation after which UT is not a continuation of what came before (load, quickload, revert to launch, revert to editor) changes it.

Server: in **one** `ServerMessage`, send the `Clock` frame with the new epoch first, followed by a fresh answer (`TopicData` with `delta = false`, or `TopicAbsent`) for every live subscription of that connection.

Client: on a `Clock` frame whose epoch differs from the one it holds, discard the data of every other topic (they become *pending*), then continue applying the message. Because the replacements are in the same message, views go from the old timeline to the new one in a single step with nothing in between. A subscription the server has not re-answered stays pending; it never shows old-timeline data.

Subscriptions survive the reset. A view watching a vessel that no longer exists in the restored world receives `TopicAbsent`; one watching a vessel that exists again receives its data.

Epoch numbers are meaningful only within one server instance. A reconnect is handled by §4.3, not by comparing epochs.

## 7. Structure changes

Structure is server state (architecture §3). The UI learns of changes only through topics; it does not interpret KSP events.

| Event | What subscribers see |
|---|---|
| Vessel created (launch, split) | `VESSELS`: delta adding it. Subscriptions already registered for its id receive `TopicData`. |
| Vessel split (decouple, undock, breakage) | The original id keeps the part set containing the root. Its `VESSEL_STRUCTURE` is resent in full with a new `revision`; each of its subsystem topics sends a delta whose `removed` lists the departed parts. The new vessel appears as above. All in one message. |
| Vessels docked | The surviving vessel's `VESSEL_STRUCTURE` is resent and its subsystem topics send deltas adding the arriving parts. Every topic of the absorbed vessel sends `TopicAbsent { MERGED, successor }`. `VESSELS` removes it. `SESSION.active_vessel` changes if it was the active one. |
| Part destroyed | `VESSEL_STRUCTURE` resent; subsystem topics send deltas with the part in `removed`; a part-scoped subscription receives `TopicAbsent { DESTROYED }`. |
| Vessel destroyed, recovered, terminated | Every topic of the vessel sends `TopicAbsent { DESTROYED }`. `VESSELS` removes it. |
| Active vessel changes | `SESSION` is resent. |

`VESSEL_STRUCTURE` is never sent as a delta: structure changes are rare and a whole tree is easier to get right than a patched one.

A view that follows the active vessel subscribes to `SESSION` and derives its vessel topics from `active_vessel`. When that changes, the old topics are released and the new ones requested; the view shows nothing from the old vessel in between.

## 8. Commands

Player operations from the UI go to the server on this socket (architecture §3). They never pass through KSP.

- `Command { id, op }`. `id` is chosen by the client and unique among its unanswered commands. `op` is a `oneof` with one message type per operation; the target (vessel, part, component index) is in the operation's own fields.
- The server answers every command with exactly one `CommandResult { id, status, message }`.
- **Ordering guarantee.** Topic frames describing the command's immediate effect are sent before its result, in the same `ServerMessage`. When the client's promise resolves, the views already show the effect. The UI therefore needs no optimistic state and no timers to bridge the gap (compare the pending map in the old `PowerView`, issue #23).
- `OK` means the operation was applied to the world. It does not mean a consequence has finished (a panel commanded to extend is extending).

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

Commands on this channel are operations on world state. Which of the game-level commands in architecture §5.3 the UI may also send here is Q5.

## 9. Client behaviour (reference implementation)

`ui/packages/topic-client`:

- `core/` has no framework dependency: `TopicClient` (connection, handshake, reconnect, ref-counted subscriptions, commands), `SimClock`, and the pure sampling functions `sampleRamp`, `rampRate`, `sampleApproach`.
- `svelte/` binds it to Svelte 5:
  - `useTopic(def, () => id)` holds a subscription for the lifetime of the calling component and follows a reactive id. It exposes `data`, `status` (`pending`, `live`, `absent`), `stale` and `absent`.
  - `useSimClock()` exposes `ut` (re-read every display frame), `utAt(hz)` (re-read at most `hz` times a second), `rate`, `paused`, `epoch`. Readers are re-run only while UT is actually moving.
  - A view computes what it shows as `$derived(sampleRamp(frame.amount, clock.utAt(10)))`. Frames are immutable; all motion comes from the clock.
- Keyed topics are held as an immutable map. A delta yields a new map in which untouched entries keep their identity.
- A subscriber's callback is never invoked from inside `subscribe()`; the caller reads the current state from the returned handle. (The old transport's synchronous replay caused the editor context-menu bug in issue #23.)

## 10. Schema sharing

The requirement: one definition of every message, from which both the Rust server and the TypeScript UI are generated, with no hand-written decoder on either side.

| Option | Source of truth | For | Against |
|---|---|---|---|
| **A. Protobuf** (`proto/nova_topics.proto`; prost in Rust, protobuf-es in TypeScript) | `.proto` | `proto/` and prost are already in the build, and the control channel is protobuf too, so the server has one serialisation stack. Language-neutral: a C# or Python tool can read the same stream. `oneof` gives checked tagged unions on both sides. `double` carries NaN and ±Infinity (the old JSON writer turned them into `0`, issue #22). Compact. | Binary frames are not readable in browser devtools. No required fields: every message field is optional on the wire and must be checked. `uint64` becomes `bigint` in TypeScript. Adds a runtime to the UI bundle (the shared chunk grew by about 34 kB gzipped, client and generated code included) and a generation step. |
| B. Rust types with `serde`, TypeScript generated by `ts-rs` or `typeshare`, JSON on the wire | Rust source | Readable frames. No UI runtime: `JSON.parse` and a type assertion. | TypeScript generation needs the Rust toolchain in the UI build, or generated files committed. Nothing validates what `JSON.parse` returns. JSON cannot carry NaN or Infinity. A second serialisation stack in the server. |
| C. JSON Schema or a custom IDL, generating both | Schema file | Readable frames. | Weak Rust generators; tagged unions are awkward; another tool to own. |
| D. Hand-maintained positional JSON (today) | Two copies | None. | The problem being solved. |

**Recommendation: A.** It is the only option that adds no new source of truth and no new serialisation stack to the server, and the two objections that matter have cheap answers: the client can log decoded messages (protobuf-es has a canonical JSON form), and the UI's generation step needs only `npm` (`buf` ships its own compiler; no system `protoc`).

Conventions adopted in the schema:

- Topic messages live in their own file, `proto/nova_topics.proto`, package `nova.topics`, separate from the persistence schema. A save file's shape and a display frame's shape change for different reasons.
- Ids are `string`.
- Bounds and other "may be absent" scalars use `optional`.
- Generated TypeScript is not committed (`ui/packages/topic-client/src/gen/`, rebuilt by `just ui-proto`), matching the C# bindings.
- The protocol version is an enum value in the schema, so both sides get the same constant from the same file.

## 11. Developing without the game

`just ui-dev` starts the Vite dev server, which also runs the mock topic server on the same port (`ws://<dev host>/nova-topics`). The mock plays a fixed script on a loop (first-stage burn, burn-out as an exact event, staging, upper-stage burn, coast with boil-off, revert) and accepts the one command defined so far. HTTP controls under `/nova-mock/` set warp, pause, force a revert, and drop connections.

The mock is temporary. When `nova-server` serves this protocol, `?nova=ws://…` points the same page at it and the mock is deleted. UI tests against the real server (architecture §11) then replace the mock-backed test.

## 12. Open questions

1. **Id agreement between the two sources.** Dragonglass's topics identify vessels and parts by KSP's own ids (`flight.vesselId`, `persistentId`), and its operations (part highlighting, staging) take them. The server mints its own ids (D13). For a view to combine the two, either the Nova mod sets KSP's ids from the server's when it materialises a vessel (which constrains part ids to 32 bits), or Dragonglass needs a way for a mod to supply the id it reports. Which?
2. **Who is told the active vessel first?** The proposal has the UI take the active vessel from the server's `SESSION` topic. KSP knows a frame earlier. Is one frame of disagreement between the navball (KSP) and the panels (server) acceptable? It is assumed so.
3. **Subsystem topics versus part topics.** §5.1 proposes one keyed topic per vessel per subsystem. The alternative is one topic per part with a `kinds` list on the structure so panels subscribe selectively. The first is one subscription per panel and scales to a thousand-part station; the second gives finer delivery. Confirm the first.
4. **Clock drift tolerance.** How far may the UI's extrapolated UT drift from KSP's before the server sends a correction? Proposed: 20 ms of real time (so `0.02 × rate` seconds of UT).
5. **Game-level commands from the UI.** Quicksave, load, revert, switch vessel and stage are listed in architecture §5.3 as KSP-client commands. Should the UI be able to send them on this channel (a save dialog in the UI, a vessel list)? If so they are `Command` ops here and the server relays the consequences to KSP.
6. **Catalogue contents.** How much static data moves to `CATALOG`: resources only, or part definitions and the tier tables too? This decides how much of the editor's duplicated physics disappears from the UI.
7. **Editor.** The craft document, its configuration ops and the server-computed previews (architecture §9) fit this protocol as world-scope topics and commands, but are not designed here.
8. **Rate of change shown to the player.** Under warp, should a readout show the rate per UT second (as now) or per real second?
9. **More than one UI client.** The protocol allows several connections (a browser beside the game). Is that a supported configuration, and may a second client send commands?
10. **`architecture.md` §4** says the positional-JSON frames stay for now. If this proposal is accepted that sentence should change.
