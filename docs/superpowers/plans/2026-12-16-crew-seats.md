# Crew Seats Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Seats with consoles in part definitions, seat titles in the craft document, kerbals chosen per seat in the Launch dialog's Crew tab, authority from a pilot at Flight Controls, and Remote Consoles that generate stored commands.

**Architecture:** `crew_capacity` becomes an ordered `[[seat]]` list on `PartDef`. A part's seat titles are craft configuration (`PartConfig.seat_titles`), carried into flight on `world::Part` beside the kerbals, now held per seat (`Part::crew: Vec<Option<String>>`). The mission (`Core::mission`) works out the seats of the composed craft, pre-fills them and checks the player's picks; `World::seat_crew` seats them by seat. `Vessel::authority`/`controllable` gain the pilot rule; `Core::sync_command_jobs` gains one broadcast per vessel with a manned Remote Console and feeds that vessel's own store first.

**Tech Stack:** Rust (nova-server, prost), protobuf, Svelte 5 + TypeScript (ui/apps/nova, topic-client), C# only if the materialiser needs it (Task 2 checks).

**Spec:** `docs/superpowers/specs/2026-12-16-crew-seats-design.md`

## Global Constraints

- Work in `.worktrees/crew` on branch `crew`; merge to `main` at the end.
- Units in key names: `remote_command_bytes_per_s`.
- `console` values exactly `"flight"`, `"engineering"`, `"remote"`; absent = plain seat.
- Title presets exactly `Pilot`, `Engineer`, `Scientist`, `Passenger`; stored untitled is the empty string; shown as `Passenger`.
- Default titles: flight → `Pilot`, remote → `Pilot`, engineering → `Engineer`, plain → untitled. Applied wherever a part's configuration is first made (editor and `CraftPart` for fixtures).
- A kerbal "can fly" iff trait is `Pilot` (`Trait::Pilot`); write it as one function `Kerbal::can_fly()` so later attributes slot in.
- Bump `PROTOCOL_VERSION_CURRENT` in each `.proto` changed (`nova_control.proto`, `nova_topics.proto`). No migration code for old saves or crafts.
- Player-readable text names parts by title and kerbals by name, never by id.
- Specs change in the same work; gaps become `porting` issues; close #38 and #161 when built.
- Tests cite rule ids (new ones from Task 9's spec wording: name them `CREW-n`/`CMD-n` as written there; until then cite the design section, e.g. `seats §4`).

## Review Focus

1. **A seat-by-seat crew with gaps** (Passenger empty between two occupied seats) must survive save/load, quickload, staging and a break-up with each kerbal in the same seat index. → Task 2 test `crew_seats_keep_their_index_through_save_and_breakup`.
2. **The draft names a kerbal who has since died or launched** (two dialogs, or a launch from the editor between `SetLaunchDraft` and `LaunchMission`): refused with the kerbal's name, nothing launched. → Task 4 test `launch_refuses_a_pick_who_is_no_longer_available`.
3. **Payload changed after crew picked**: picks on the launcher's seats stay; picks on the removed payload's seats go, and their kerbals return to the pre-fill pool. → Task 4 test `changing_a_payload_keeps_launcher_picks_and_drops_the_old_payloads`.
4. **A definition with seats but `command = false`** (the cupola) seats crew, makes the vessel a Ship, but never gives authority or controllability. → Task 2 test `a_crewed_non_command_part_gives_no_authority`.
5. **Remote Console's own store is full**: everything goes to the broadcast and the vessel has no receive job; when the store draws down again the on-board share returns and the broadcast shrinks. → Task 6 test `a_full_own_store_sends_the_whole_budget_to_the_broadcast`.

---

### Task 1: Seats in definitions

**Files:**
- Modify: `server/nova-server/src/defs.rs` (doc block, `PartDoc`, `UNUSED_ATTRIBUTES` drops `crew_capacity`, reading, tests)
- Modify: `server/nova-server/src/catalog.rs` (`PartDef.seats`, `SeatDef`, `Console`; fixture list)
- Create: `server/nova-server/fixtures/GameData/Nova/Data/Parts/crewPod.toml`, `server/nova-server/fixtures/GameData/NovaFixture/Parts/crewPod.cfg`
- Modify: the 14 crewed definitions in `data/Parts/Stock` and `data/Parts/Restock`; `data/Parts/Stock/cupola.toml`
- Modify: `server/nova-server/src/topics.rs`, `world.rs`, `tests/crew.rs`, `tests/definitions.rs`: every `crew_capacity` reader becomes `seats.len()`
- Modify: `specs/part-data.md`, `tools/stock-census/README.md` (mentions of `crew_capacity`)

**Interfaces:**
- Produces (catalog.rs):
  ```rust
  #[derive(Copy, Clone, Debug, PartialEq, Eq)]
  pub enum Console { Flight, Engineering, Remote }
  #[derive(Clone, Debug, Default, PartialEq)]
  pub struct SeatDef { pub console: Option<Console>, pub remote_command_bytes_per_s: f64 }
  // PartDef: `pub seats: Vec<SeatDef>` replaces `crew_capacity`.
  impl Console { pub fn key(self) -> &'static str /* "flight" | "engineering" | "remote" */ ; pub fn default_title(self) -> &'static str /* Pilot | Engineer | Pilot */ }
  ```
- Format (defs.rs doc block):
  ```toml
  [[seat]]
  console = "flight"                 # optional: flight, engineering (no effect yet) or remote
  [[seat]]
  console = "remote"
  remote_command_bytes_per_s = 200   # required for remote, > 0; refused on any other seat
  ```

- [ ] **Step 1: Write failing tests in `defs.rs` tests**: `seats_are_read_in_order_with_their_consoles` (three seats flight/none/remote 200 → `seats == [Flight,None,Remote{200}]`); add to the existing problems table: `("a remote seat with no rate", "[[seat]]\nconsole = \"remote\"", "... remote_command_bytes_per_s ...")`, `("a rate on a flight seat", ...)`, `("an unknown console", "console = \"helm\"", "`console = \"helm\"` is not flight, engineering or remote")`, and `crew_capacity = 2` now refused as an unknown key.
- [ ] **Step 2:** `cargo test -p nova-server --lib defs` — FAIL.
- [ ] **Step 3: Implement** `SeatDoc { console: Option<Spanned<String>>, remote_command_bytes_per_s: Option<Spanned<f64>> }`, `#[serde(default)] seat: Vec<SeatDoc>` in `PartDoc`; remove `crew_capacity`. At most 1000 seats. Engineering is read and kept; document under "Declared, not yet simulated" that an engineering console has no effect.
- [ ] **Step 4:** Replace every `crew_capacity` reader with `seats.len()` (topics.rs `crew_payload`, world.rs `seat_crew`, tests). Update `tests/crew.rs` catalogue: pod = `[flight, engineering, plain]`, cabin = two plain seats.
- [ ] **Step 5: Data.** Per the design's table: Mk1 pod (`mk1pod.v2`), `Mark1Cockpit`, `Mark2Cockpit`, `restock-pod-sphere-1`, `landerCabinSmall` → `[flight]`; `mk1-3pod`, `restock-pod-sphere-3` → `[flight, engineering, plain]`; `mk2Cockpit.Standard`, `mk2Cockpit.Inline`, `restock-mk2-pod`, `restock-pod-sphere-2`, `mk2LanderCabin.v2` → `[flight, flight]`; `mk3Cockpit.Shuttle` → `[flight, flight, engineering, plain]`; `cupola` → one plain seat and `command = true` removed (comment: observation, science and wellness hardware is a later design). Fixture `crewPod` (title "Fixture Crew Pod", 1000 kg, `command = true`, group as probeCore's): `[flight, remote 200]`, no `[probe]`; its `.cfg` like the other `NovaFixture` configs; add to `catalog.rs`'s file list.
- [ ] **Step 6:** `just server-test` — PASS (fix `tests/definitions.rs` counts the fixture adds).
- [ ] **Step 7:** Update `specs/part-data.md` (seat table replaces `crew_capacity`) and the census README mention. Commit `feat(defs): seats with consoles replace crew_capacity`.

### Task 2: Kerbals per seat; authority and controllable

**Files:**
- Modify: `server/nova-server/src/world.rs` (`Part::crew`, `Kerbal::can_fly`, `Vessel::authority`, `authority_source`, `controllable`, `crew_count`, `available_crew`, `seat_crew` temporarily adapted)
- Modify: `server/nova-server/src/save.rs` (`crew_to_proto` uses the seat index; load puts each kerbal at `seat_index`)
- Modify: `server/nova-server/src/core.rs` (throttle spending at ~2064: skip when `authority_source` is `Pilot`)
- Modify: `server/nova-server/src/topics.rs` (`crew_payload`, VesselSummary `crew`)
- Test: `server/nova-server/tests/crew.rs`, `tests/structure.rs`, `world.rs` unit tests near 1875

**Interfaces:**
- Produces:
  ```rust
  // world::Part
  pub crew: Vec<Option<String>>,          // one entry per seat of its definition, None = empty
  // world::Kerbal
  pub fn can_fly(&self) -> bool           // trait Pilot and alive
  // world
  #[derive(Copy, Clone, Debug, PartialEq, Eq)]
  pub enum AuthoritySource { Pilot, Store, Unlimited, None }
  impl Vessel {
      pub fn authority_source(&self, roster: &[Kerbal], ut: f64) -> AuthoritySource;
      pub fn authority(&self, roster: &[Kerbal], ut: f64) -> bool;   // != None
      pub fn controllable(&self, roster: &[Kerbal]) -> bool;
      pub fn pilot_at(&self, roster: &[Kerbal], console: Console) -> bool; // a kerbal who can fly in a seat with that console
  }
  ```
- Rules (seats §4): `Pilot` if `pilot_at(Flight)`; else `Store` if the primary store holds commands; else `Unlimited` if a part with `command` and no seats and no store exists; else `None`. A store that is empty with no pilot → `None`. `controllable`: `pilot_at(Flight)` or any part with `command` and no seats. `classify` uses the new `controllable`; Ship whenever `crew_count() > 0`.
- Callers that need the roster pass `&world.roster` (`engine_demand` at world.rs ~939, `choose_active`, `topics.rs` 657, `core.rs` 3214 and 4423).

- [ ] **Step 1: Write failing tests** in `tests/crew.rs` (via the existing `Rig`): `an_empty_command_pod_has_no_authority_and_is_debris` (a `world.rs` unit test: a vessel of one pod with no crew → `authority_source == None`, `!controllable()`, `classify() == Debris`); `a_pilot_at_flight_controls_gives_authority_and_spends_nothing` (throttle 0→1 on a pod+probe-store vessel with Jebediah at seat 0: store level unchanged, engine demand non-zero); `a_scientist_at_flight_controls_gives_none`; `a_crewed_non_command_part_gives_no_authority` (cupola-like part, kerbal aboard: Ship, `!controllable`, `authority_source == None`); `crew_seats_keep_their_index_through_save_and_breakup` (pod crew `[Some(J), None, Some(B)]` → save/load and a break-up separating the pod keep the same vector); in `tests/structure.rs`: `choose_active_skips_an_empty_pod`.
- [ ] **Step 2:** Run them — FAIL.
- [ ] **Step 3: Implement** the interfaces above. `Part::crew` is sized to `def.seats.len()` at launch (`World::launch_craft`) and in save load; `seat_crew` for now writes the n-th name into the n-th empty seat in the existing order (Task 4 replaces it). `crew_to_proto` writes `seat_index` from the vector index; load places by `seat_index` (refuse an index ≥ seats as a corrupt save, the same way other load errors are reported).
- [ ] **Step 4:** In core.rs's throttle branch, spend only when `v.authority_source(..) == AuthoritySource::Store`.
- [ ] **Step 5:** `just server-test` — PASS. Update tests whose fixtures relied on an uncrewed command part being controllable only if they used a crewed part; probe-core fixtures are unaffected.
- [ ] **Step 6:** `just client-build`, then read `Materialiser.VesselNode` (sorts by `SeatIndex`, writes `crew =` lines in order): no change needed unless the build fails. Note in the commit that KSP seats a kerbal at its next free seat, so a gap shifts the IVA seat only.
- [ ] **Step 7:** Commit `feat(crew): kerbals per seat; authority from a pilot at flight controls`.

### Task 3: Seat titles in the craft document and in flight

**Files:**
- Modify: `proto/nova.proto` (`PartConfiguration.seat_titles = 7`, `PartState.seat_titles = <next>`, both `repeated string`)
- Modify: `proto/nova_topics.proto` (`CraftPart.seat_titles = 30`; `PartInfo.seats = 13` as `repeated SeatInfo { string console = 1; double remote_command_bytes_per_s = 2; }`; new op `SetSeatTitle { uint32 part = 1; uint32 seat = 2; string title = 3; }` at `ClientMessage` op 70; bump version)
- Modify: `server/nova-server/src/craft.rs` (`PartConfig.seat_titles: Vec<String>`, defaults when a part joins, `CraftDoc::set_seat_title`, `to_craft`, file read/write)
- Modify: `server/nova-server/src/catalog.rs` (`CraftPart.seat_titles: Vec<String>`; fixture crafts get defaults)
- Modify: `server/nova-server/src/world.rs` (`Part.seat_titles: Vec<String>` from `CraftPart`), `save.rs`, `core.rs` (op dispatch next to `SetPartShape` at ~4231), `topics.rs` (`CraftPart`, `PartInfo`)
- Test: `server/nova-server/tests/editor.rs`

**Interfaces:**
- Produces: `pub fn default_seat_titles(def: &PartDef) -> Vec<String>` in `craft.rs` (uses `Console::default_title`, `""` for plain); `CraftDoc::set_seat_title(&mut self, part: PartId, seat: u32, title: &str) -> Result<(), DocError>` (trims; `Passenger` (case-insensitive) stores `""`; at most 64 characters; UNKNOWN_TARGET unknown part, INVALID_ARGUMENT seat out of range, REFUSED a part with no seats).
- Consumes: `SeatDef`, `Console` (Task 1).

- [ ] **Step 1: Failing tests** in `tests/editor.rs`: `a_new_pods_seats_are_titled_from_their_consoles` (attach `mk1-3pod`-shaped fixture → `["Pilot","Engineer",""]` on `EDITOR_CRAFT`); `set_seat_title_is_undoable_and_saved` (set seat 2 "Commander", undo → "", redo → "Commander"; save, open → "Commander"); `passenger_clears_the_title`; `seat_title_out_of_range_is_invalid_argument`; `titles_go_to_flight` (launch; the launched part's `seat_titles` in the saved world equal the document's).
- [ ] **Step 2:** Run — FAIL.
- [ ] **Step 3:** Implement. Titles are carried through detach/re-attach like other `PartConfig`.
- [ ] **Step 4:** `just server-test` — PASS; `just ui-proto && just ui-typecheck` still pass.
- [ ] **Step 5:** Commit `feat(editor): seat titles in the craft document`.

### Task 4: Choosing the crew at launch

**Files:**
- Modify: `proto/nova_topics.proto`:
  ```proto
  message SeatPick { uint32 slot = 1; uint32 part = 2; uint32 seat = 3; string kerbal = 4; } // slot 0 = launcher, n = payload slot n-1; part = its id in that craft's document or file
  // LaunchDraft: repeated SeatPick crew = 4;  set_crew = 5 (bool: the player has touched the crew; false = pre-fill)
  message LaunchSeat { uint32 slot = 1; uint32 part = 2; uint32 seat = 3; string part_title = 4; string payload = 5; string title = 6; string console = 7; string kerbal = 8; repeated string warnings = 9; }
  // LaunchSetup: repeated LaunchSeat seats = 9; repeated RosterKerbal available = 10;
  message RosterKerbal { string name = 1; string trait = 2; bool veteran = 3; }
  ```
- Modify: `proto/nova_control.proto` (`Launch.crew` becomes `repeated nova.topics.SeatPick`-shaped `LaunchSeatPick` with the same fields; empty = pre-fill; bump)
- Modify: `server/nova-server/src/catalog.rs` (`CraftPart.source: (u32 slot, PartId)`), `craft.rs` (`to_craft` sets `(0, p.id)`), `compose.rs` (payload `i` parts get slot `i + 1`), `crafts.rs` (fixtures: `(0, index + 1)`)
- Create: `server/nova-server/src/crew.rs` (pure functions: seat rows, pre-fill, checks)
- Modify: `server/nova-server/src/core.rs` (`mission` → seats, `launch_setup`, `op_launch_mission`, `op_launch`, `launch_def(craft, site, picks: &[Seated])`), `world.rs` (`seat_crew` replaced)
- Test: `server/nova-server/tests/crew.rs`, `tests/payloads.rs`

**Interfaces:**
- Produces (crew.rs):
  ```rust
  pub struct SeatRow { pub index: usize /* into CraftDef.parts */, pub source: (u32, PartId), pub seat: u32, pub part_title: String, pub payload: String, pub title: String, pub console: Option<Console> }
  pub fn seat_rows(catalog: &Catalog, craft: &CraftDef, payload_titles: &[String]) -> Vec<SeatRow>; // titled first (stable), then untitled; each group in craft part order then seat order
  pub fn prefill(rows: &[SeatRow], available: &[&Kerbal]) -> Vec<Option<String>>; // design §3 pre-fill
  pub fn resolve(rows: &[SeatRow], picks: &[SeatPick], available: &[&Kerbal], roster: &[Kerbal]) -> Result<Vec<Option<String>>, String>; // refusals
  pub fn warnings(row: &SeatRow, kerbal: Option<&Kerbal>) -> Vec<String>;
  pub fn authority_warning(catalog: &Catalog, craft: &CraftDef, seated: &[Option<String>], rows: &[SeatRow], roster: &[Kerbal]) -> Option<String>;
  ```
  - `world::World::seat_crew(&mut self, vessel: VesselId, seated: &[(usize, u32, String)]) -> Result<(), WorldError>` (craft part index, seat, name).
- Rules (design §3): pre-fill each titled seat whose title equals `Pilot`/`Engineer`/`Scientist` with the first available kerbal of that trait in roster order; then other titled seats with any remaining kerbal in roster order; untitled seats empty. With `set_crew` false the server uses the pre-fill; with it true, the picks as given (picks naming a seat that no longer exists are dropped silently; the UI resends). Refusals, text exact: `"{name} is not available"` (flying), `"{name} is dead"`, `"{name} is in two seats"`, `"there is no kerbal called {name}"`. Warnings, text exact: `"{name} is a {trait}, not a {title}"` (preset title, trait differs); `"{name} cannot fly: this seat is the flight controls"` (flight seat, `!can_fly`); vessel-level in `LaunchSetup.problem`-adjacent warnings list on the first row: `"{craft title} has no pilot at its flight controls and no probe core: it cannot be flown"`. Warnings never refuse.

- [ ] **Step 1: Failing tests** (`tests/crew.rs`): `the_dialog_prefills_titled_seats_by_trait` (two pods, titles Pilot/Engineer/""/Pilot → Jebediah, Bill, empty, Valentina); `custom_titles_take_whoever_is_left`; `titled_seats_are_listed_first`; `a_mismatch_warns_and_still_launches` (Bob in a Pilot seat: warning text exact, `launchable`, then launched with Bob at seat 0 and no authority); `launch_refuses_a_pick_who_is_no_longer_available`; `one_kerbal_in_two_seats_is_refused`; `an_empty_crew_launches_uncrewed`; `control_launch_with_no_crew_uses_the_prefill`. `tests/payloads.rs`: `a_payloads_seats_are_in_the_crew_tab_under_its_name`; `changing_a_payload_keeps_launcher_picks_and_drops_the_old_payloads`.
- [ ] **Step 2:** Run — FAIL.
- [ ] **Step 3:** Implement `crew.rs`, the source ids, and the mission's seats; `launch_def` seats from `resolve` (or `prefill`) and refuses before launching (nothing changed).
- [ ] **Step 4:** Update `tools/scripted-client` (`client.rs` ~1030 `crew: vec![]` still compiles as the new type), `tools/ksp-harness` callers of `Launch.crew`.
- [ ] **Step 5:** `just server-test` — PASS. Commit `feat(launch): the crew chosen seat by seat`.

### Task 5: What there is to know in flight

**Files:**
- Modify: `proto/nova_topics.proto`: `CrewPart` gains `repeated CrewSeat seats = 4 { string title = 1; string console = 2; CrewMember kerbal = 3; }` (`kerbals` and `seats` count removed); `VesselComms.authority_source = <next>` (`string`: `"pilot"`, `"store"`, `"unlimited"`, `""`)
- Modify: `server/nova-server/src/topics.rs` (`crew_payload`, `comms_payload`); resend VESSEL_CREW when titles change (they do not in flight) — only on structure/crew changes as now
- Modify: `tools/scripted-client/src/topics.rs` if it reads `kerbals`
- Test: `server/nova-server/tests/crew.rs`

- [ ] **Step 1: Failing test** `vessel_crew_lists_every_seat_with_title_console_and_kerbal` (pod with J at seat 0, seat 1 empty → `[{Pilot, flight, J}, {Engineer, engineering, none}, {"", "", none}]`), `comms_says_where_authority_comes_from`.
- [ ] **Step 2–4:** Run FAIL, implement, `just server-test` PASS.
- [ ] **Step 5:** Commit `feat(topics): seats in VESSEL_CREW; authority's source`.

### Task 6: Remote Console

**Files:**
- Modify: `server/nova-server/src/world.rs` (`Ledger.onboard: f64`; `rebase` uses `refill + onboard`; `Vessel::remote_budget(&self, roster) -> f64` = Σ `remote_command_bytes_per_s` of remote seats with a kerbal who can fly)
- Modify: `server/nova-server/src/core.rs` (`sync_command_jobs` ~939: `remote_broadcasts: BTreeMap<VesselId, (JobId, f64)>` field beside `command_jobs`; `apply_command_refill` sets `onboard`)
- Modify: `proto/nova_topics.proto` `VesselComms`: `double remote_budget`, `double remote_onboard`, `double remote_broadcast_offered`, `double remote_broadcast_delivered` (bytes/s)
- Modify: `server/nova-server/src/topics.rs`
- Test: `server/nova-server/tests/comms.rs`

**Interfaces / rules (design §5; the console's own share bypasses the comms network entirely):**
- `onboard = if store below capacity { min(budget, probe.receive_bytes_per_s) } else { 0 }`; it is added to the ledger directly (`Ledger.onboard`), never through a comms job.
- The vessel's network receive job is capped at `(ceiling − onboard) * 8` bps; cancelled when that is zero or when the vessel broadcasts.
- Broadcast target rate = `(budget − onboard) * 8` bps from `EndpointId::Vessel(v)` on `COMMAND_TOPIC`; none at zero. A vessel with a broadcast has no receive job (its need is met: `onboard` is its whole ceiling, or its store is full), so it never receives its own broadcast; no change to `comms.rs`. A target-rate change is a cancel + submit (there is no rate setter); only when the rate changed by more than 1e-9.
- The store reaching full already bounds an advance (`resources::next_local_change`); re-run `sync_command_jobs` after an advance in which any ledger hit a bound, so the on-board share moves to the broadcast and back.

- [ ] **Step 1: Failing tests** in `tests/comms.rs` (cite design §5): `a_manned_remote_console_fills_a_distant_probes_store` (home out of reach via `DevPlace` far away, a crewPod with a pilot at the remote seat and an antenna part within range of a probe with an empty store: the probe's store rises at the delivered rate ≤ 200 B/s); `an_unmanned_remote_console_broadcasts_nothing`; `the_console_fills_its_own_core_first_with_no_link` (crewPod + probe core on one vessel, no path home: own store refills at `min(200, ceiling)`, broadcast offered = remainder); `a_full_own_store_sends_the_whole_budget_to_the_broadcast`; `a_console_without_a_core_gives_no_authority` (crewPod with pilot only at the remote seat and no flight pilot, no core → `authority_source == None`).
- [ ] **Step 2–4:** Run FAIL, implement, `just server-test` PASS (also `tests/threads.rs`: the same bytes on any number of workers).
- [ ] **Step 5:** Commit `feat(command): remote consoles generate stored commands`.

### Task 7: The UI

**Files:**
- Create: `ui/apps/nova/src/components/editor/SeatsPopup.svelte`, `ui/apps/nova/src/components/editor/seats-popup.test.ts`
- Modify: `ui/apps/nova/src/EditorHud.svelte` (part menu item "Seats…" for a part whose `PartInfo.seats` is non-empty, beside "Shape…")
- Modify: `ui/apps/nova/src/components/launch/launch-model.ts` (+ tests), `LaunchDialog.svelte` (Crew tab replaces the placeholder)
- Modify: `ui/apps/nova/src/components/crew/CrewList.svelte`, `CrewViewServer.svelte` (rows per seat)
- Modify: `ui/packages/topic-client` ops for `setSeatTitle` and the draft's crew, following `setPartShape`; the mock server if it serves `EDITOR_CRAFT`/`LAUNCH_SETUP`

**Interfaces:**
- `launch-model.ts`:
  ```ts
  export interface CrewRow { slot: number; part: number; seat: number; partTitle: string; payload: string; title: string; console: '' | 'flight' | 'engineering' | 'remote'; kerbal: string; warnings: string[] }
  export function crewRows(setup: SetupView): CrewRow[];               // from LaunchSetup.seats, in the server's order; title '' shown 'Passenger'
  export function crewChoices(setup: SetupView, row: CrewRow): { name: string; trait: string; label: string }[]; // 'empty' first, then available kerbals not picked in another row, plus the row's own
  export function draftWithCrew(draft: Draft, setup: SetupView, row: CrewRow, kerbal: string): Draft; // set_crew = true, picks = every row's current kerbal with this row changed and any other row holding the same kerbal emptied
  ```
- `SeatsPopup` props: `{ part: EditorPart; def: PartInfo; x: number; y: number; onclose: () => void }`; one row per seat: console mark (`◉` flight, `⚙` engineering, `⇄` remote, `·` none) and a combo box (`<input list>` with the four presets); commits `setSeatTitle` on change/enter.

- [ ] **Step 1: Failing tests:** `launch-model.test.ts`: `crewRows shows untitled seats as Passenger`, `crewChoices hides kerbals picked elsewhere`, `draftWithCrew moves a kerbal instead of duplicating`; `seats-popup.test.ts`: `a preset or typed title sends setSeatTitle`, `Passenger sends an empty title`.
- [ ] **Step 2–4:** `just ui-test` FAIL, implement (the Crew tab as the design's §3 sketch, drawn with `Subheading`, `Chip` and the existing select used by the Payloads tab), `just ui-proto && just ui-typecheck && just ui-test && just ui-build` PASS.
- [ ] **Step 5:** Screenshot the editor's Seats popup and the Crew tab with `ui-dev` and the mock (or the VNC KSP if the mock lacks LAUNCH_SETUP), saved under `tmp/`; show them to the owner.
- [ ] **Step 6:** Commit `feat(ui): seat titles in the part menu; the Launch dialog's Crew tab; seats in the rack`.

### Task 8: KSP in the loop

**Files:**
- Modify: `tools/ksp-harness/src/nova_editor.rs` (new scenario `nova-editor-crew`), `justfile` recipe list for `harness-nova-editor`
- Modify: `plugins/Nova.Client` only if the scenario shows a seat/IVA problem

- [ ] **Step 1:** Scenario `nova-editor-crew`: build `mk1-3pod` on the `slice` stack in the editor via the hooks; `SetSeatTitle` seat 2 "Scientist"; `SetLaunchDraft` → assert `LAUNCH_SETUP.seats` pre-fill `[Jebediah, Bill, Bob]`; pick Valentina for seat 0 (`set_crew`), `LaunchMission`; assert in KSP (`nova op=vessels`) three crew aboard, and on VESSEL_CREW seat 0 = Valentina; throttle up: engine burns with no store spent; revert to launch.
- [ ] **Step 2:** `just harness-nova-editor nova-editor-crew` — PASS; then `just harness-nova` and `just harness-nova-fleet` (the empty-pod / choose_active change) — PASS.
- [ ] **Step 3:** Commit `test(harness): crew chosen in the Launch dialog and seated in KSP`.

### Task 9: Specs, issues, CLAUDE.md

**Files:**
- Modify: `specs/design/crew.md` (seats and consoles, titles, CREW-2 rewritten for per-seat choice and pre-fill, can-fly, empty pods), `specs/design/command.md` (authority sources, CMD-4 spends only from a store, Remote Console, the Open line answered), `specs/design/comms.md` (a vessel may broadcast commands), `specs/design/editor.md` (EDIT-34 → seat titles and the Crew tab), `specs/ui-design.md` (Seats popup, Crew tab, rack Crew rows), `specs/topic-protocol.md` (SetSeatTitle, LaunchDraft crew, LaunchSetup seats, VESSEL_CREW seats, VesselComms fields), `specs/architecture.md` §9 if it lists configuration kinds, `CLAUDE.md` (the roster bullet: seats, titles, authority, remote console; `crew.rs`)

- [ ] **Step 1:** Write the spec changes (intent only, present tense); give the new rules ids, and rename the `seats §n` citations in tests to them.
- [ ] **Step 2:** `gh issue close 38 161` with a line naming the commits; `gh issue create --label porting` for: the Engineering Console's effect (to be designed); any spec rule not met by this work found while writing Step 1. Update #148 if the rack's Crew section now fully has its server source.
- [ ] **Step 3:** `just test && just ui-test` — PASS. Commit `docs(specs): crew seats, titles, authority and remote consoles`.
- [ ] **Step 4:** Merge `crew` into `main` (`superpowers:finishing-a-development-branch`).
