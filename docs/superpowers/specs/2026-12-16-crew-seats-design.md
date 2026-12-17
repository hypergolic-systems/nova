# Crew seats, titles and assignment

Date: 2026-12-16. Status: design, approved in conversation; not built.

## Intent

Who sits where should matter. A crewed part's seats are hardware: some face the flight controls, some an engineering console, some a remote console that commands other craft over the network. The craft's designer plans the crew by giving seats titles (Pilot, Engineer, Scientist, Passenger, or anything else), and at launch the player picks a kerbal for each seat in the Launch dialog's Crew tab, titled seats first. What a seat does depends on who is in it, by the kerbal's attributes: today the trait (pilot, engineer, scientist, tourist), later more attributes of kerbals. The title is the plan, not a lock.

This answers questions the specs leave open: command.md's "does a crewed vessel need its store at all, and does a pilot change any of this?", and crew.md's "what a trait changes". It closes CREW-2's automatic seating as the only path (issues #38, #161) and fills the Launch dialog's Crew tab, a placeholder today.

## Goals

- **Seats in part definitions**, each with its console: Flight Controls, Engineering Console, Remote Console, or none.
- **Seat titles** in the craft document: set per seat in the editor, a combo box of presets (Pilot, Engineer, Scientist, Passenger) that also takes any text. Titles need not be unique. An untitled seat is a "Passenger".
- **The Crew tab** of the Launch dialog: one row per seat, titled seats first, a kerbal picked for each; pre-filled; warnings, never refusals, for a plan the crew does not match.
- **Flight Controls**: a pilot sitting at them gives the vessel authority (CMD-5) without spending a command store.
- **Remote Console**: a pilot sitting at one generates stored commands at a rate the part's definition gives: into its own vessel's store, and broadcast on the comms network, as home does, for other vessels' stores. Commands are only executed by a computer: a vessel still needs a core with a store to use them.
- **Engineering Console**: declared in definitions and shown, with no effect yet (inert, like other designed-but-unbuilt features).
- In flight, the rack's Crew section shows each seat's title and console beside who sits there.

## Non-goals

- **New kerbal attributes** (skills, experience, levels, courage, stupidity). Seats key off the trait now; the rules are written as "a kerbal who can fly" etc. so that further attributes slot in. Designing attributes is its own piece of work.
- **What an Engineering Console grants.** To be designed.
- **Moving crew in flight** (EVA, boarding, transfer between seats or parts). `CrewEva`/`CrewBoard`/`CrewTransfer` stay unimplemented.
- **Passenger cabins and other new crewed parts.** Only the 14 defined crewed parts get seat designs now; parts like the Hitchhiker stay without a definition until designed.
- **Editing titles from the Launch dialog.** Titles are the craft's; the dialog only reads them (a launch from the space centre must not rewrite a craft file).
- **Hiring.** The roster stays the four starting veterans.
- **SAS, attitude control loops.** Authority is about whether input is accepted, as today.

## Anti-goals

- A title that refuses a launch or blocks a kerbal. A tourist may sit in a seat titled "Pilot"; they just cannot fly.
- A seat's effect decided by its title. Effects come from the console and the kerbal; the title only orders and suggests.
- Two sources for seats. `crew_capacity` is replaced by the seat list; nothing counts seats any other way.
- A second rule for authority. `Vessel::authority` (and what calls it: `world::engine_demand`, attitude input) stays the one place.
- Seat configuration in KSP. Titles are server configuration keyed by part id (architecture §9), never a `KSPField`; consoles are definition data, never derived from stock's `ModuleCommand` or IVA.

## Constraints from the project

- Part data in Nova's TOML only; units in key names; `defs.rs` documents and strictly reads the format (CLAUDE.md, `specs/part-data.md`). No part is given seat consoles nobody designed, but every defined crewed part needs its seats stated, because `crew_capacity` goes away: the seat designs below are proposals for the owner to correct.
- The Launch dialog (`docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md`) is being merged now: `LaunchMission`, `SetLaunchDraft`, `LAUNCH_SETUP`, and composition of a launcher with payload crafts. Crew assignment extends the draft; a composed vessel's seats come from the launcher and every payload.
- Commands and comms: `Core::sync_command_jobs` submits one broadcast from home on `COMMAND_TOPIC` and a receive job per vessel with a store; COMM-14/15 divide broadcasts among receivers by topic. A Remote Console is one more broadcaster on that topic.
- Today a command part without a `[probe]` table (every crewed pod) is "commanded without limit" (CMD-1), so an empty pod can be flown. This design changes that: crewed command parts give authority only through a pilot.
- Specs to change in the same work: `design/crew.md`, `design/command.md`, `design/comms.md` (a vessel may broadcast commands), `design/editor.md` (titles, EDIT-34), `part-data.md` (the seat format), `ui-design.md` (part menu seats, the Crew tab, the rack's Crew section), `topic-protocol.md`. Gaps become `porting` issues; #38 and #161 close when built.

## Approaches considered

1. **Effects from the kerbal's attributes at the seat's console; the title is a plan** (chosen, agreed 2026-12-16). The seat says what hardware is there; the kerbal says what they can do with it. Titles organise the dialog and drive suggestions and warnings.
2. **Effects from the title** (whoever sits in the "Pilot" seat flies). Rejected: traits would mean nothing, and the owner intends to add attributes to kerbals.
3. **Titles that restrict who may sit** (only pilots in a "Pilot" seat). Rejected: titles are free text and need not be unique; a lock would make custom titles useless and refuse launches over what is a plan.

## Design

### 1. Seats in definitions

`crew_capacity` is replaced by an ordered list of seats:

```toml
[[seat]]
console = "flight"        # Flight Controls

[[seat]]
console = "engineering"   # Engineering Console (inert)

[[seat]]                  # no console: a plain seat

[[seat]]
console = "remote"        # Remote Console
remote_command_bytes_per_s = 200   # what a pilot here broadcasts
```

- `console` is one of `"flight"`, `"engineering"`, `"remote"`, or absent. One console per seat.
- A `"remote"` seat must give `remote_command_bytes_per_s` (> 0); no other seat may. Read strictly, like every table.
- `"engineering"` is on `defs::UNUSED_ATTRIBUTES` (or its equivalent for a value) until its effect is designed.
- Seat order is the order of the tables; a seat is addressed by (part id, index from 0) everywhere.
- Proposed seats for the defined crewed parts (owner to correct; my call, from what each part is):

  | Part | Seats |
  |---|---|
  | Mk1 pod, Mk1 and Mk2 cockpits (Mark1Cockpit, Mark2Cockpit), sphere-1, landerCabinSmall | flight |
  | Mk1-3 pod, sphere-3 | flight, engineering, — |
  | Mk2 cockpits (standard, inline), restock Mk2 pod, sphere-2, Mk2 lander can | flight, flight |
  | Mk3 cockpit | flight, flight, engineering, — |
  | Cupola | — (one plain seat; and no longer a command part, below) |

- **The cupola is not a command part** (`command = true` removed; agreed 2026-12-16): it is for observation, science and the crew's wellbeing, which are designed later; for now it is one plain seat. It keeps its battery, avionics load and reaction wheel. Its role as science or wellness hardware is a later design.
- **No shipped part has a Remote Console yet.** It belongs on a part designed for it (a station's control module, say); the test fixtures carry one so the rule is built and tested. *(My call.)*

### 2. Seat titles

- `PartConfig` gains `seat_titles`: one optional string per seat (missing or empty means untitled). Set by a topic command (working name `SetSeatTitle`: part id, seat index, title; an empty title clears it), checked against the part's seats, undoable (EDIT-18), saved in the craft file, carried with the part through detach and re-attach like other configuration.
- A new part's seats get a default title from their console: Flight Controls and Remote Console "Pilot", Engineering Console "Engineer", none untitled. *(My call: an unedited pod then launches with its pilot pre-filled.)* This applies wherever a part's configuration is created, not only in the editor: fixture crafts (`crafts.rs`), scripted-client and harness launches get the same defaults, so their pods launch with a pilot as today. *(My call.)*
- An untitled seat is shown and treated as "Passenger".
- Titles travel into flight with the part: a vessel's part keeps its seat titles (saved), and VESSEL_CREW shows them.
- The editor's part menu (right-click; `PartInfoPopup`, part options EDIT-37) gets a Seats list: per seat its console and a combo box (presets Pilot, Engineer, Scientist, Passenger; free text allowed). Choosing "Passenger" stores untitled.

### 3. The Crew tab

```
┌ LAUNCH ─────────────────────────────────────────────┐
│ [ Vehicle ] [ Payloads ] [ Crew ]                   │
├─────────────────────────────────────────────────────┤
│ Mk1-3 Command Pod                                   │
│   Pilot      ◉ flight      [ Jebediah Kerman  P ▾ ] │
│   Engineer   ⚙ engineering [ Bill Kerman      E ▾ ] │
│ Mun Lander II · Mk2 Lander Can                      │
│   Pilot      ◉ flight      [ Valentina Kerman P ▾ ] │
│   Commander  ◉ flight      [ — empty —          ▾ ] │
│   Passenger  ·             [ — empty —          ▾ ] │
│   ⚠ Bob Kerman is a scientist: in this seat he      │
│     cannot fly                                      │
└─────────────────────────────────────────────────────┘
```

- **Rows.** One per seat of the composed vessel (launcher and payloads), grouped by part, parts in the composed craft's part order, with the payload's name above its parts. Within the whole list, titled seats come before untitled (Passenger) ones. *(Order: my reading of "starting with titled seats"; grouped by part so the player sees where a seat is.)*
- **Picker.** Each seat's picker lists the available kerbals (alive, in no vessel, not picked for another seat of this launch) with their trait, and "empty". A kerbal picked elsewhere is moved, not duplicated.
- **Pre-fill.** When the dialog opens (and when a payload changes): each titled seat whose title is a preset trait name (Pilot, Engineer, Scientist) gets the first available kerbal of that trait in roster order; other titled seats then get any remaining kerbal; Passenger seats stay empty. The player's own picks are kept across changes of the draft where the seat still exists.
- **Warnings** (shown, never refusing): a kerbal whose trait does not match a preset title; a Flight Controls seat with someone who cannot fly; a vessel (or a payload, once separated) with command parts that would have no authority at launch: no pilot at flight controls and no core with a store or an unlimited core.
- **Refusals** (LAUNCH dimmed, reason beside it, and the server refuses): a kerbal who is flying or dead; a kerbal in two seats; a seat that does not exist. An empty crew is allowed.
- The draft (`SetLaunchDraft`/`LaunchMission`) carries the assignment as (part id in the composed craft, or in its source document plus slot, seat index, kerbal name). `LAUNCH_SETUP` carries each seat's row (part title, payload, seat index, title, console, kerbal, warnings) and the pre-fill. Control `Launch.crew` (`repeated string`, CREW-2's names) becomes the same per-seat assignment; an empty list still means the server's pre-fill (tests, fixtures).

### 4. Authority (command.md)

A vessel has authority (CMD-5) when any of:
- a kerbal who can fly (trait pilot) sits at Flight Controls;
- its primary store (CMD-6) holds commands;
- it has a command part with no seats and no store (a core commanded without limit, CMD-1).

A crewed command part gives no authority by itself: an empty Mk1 pod cannot be flown, but still stages (CMD-5's exceptions stand).

**Controllable** (`Vessel::controllable`, behind `world::choose_active`, the wreck rule and the vessel's kind) follows: a vessel is controllable when it could have authority: a kerbal who can fly at Flight Controls, or a command part with no seats (a core, with a store or without). An empty crewed pod is not controllable (agreed 2026-12-16), so after a break-up the server never hands the player a pod nobody can fly, and an uncrewed piece holding only an empty pod is debris; flights end to the tracking station somewhat more often. `choose_active`'s tests and the kinds in `tests/structure.rs` change with it. While a pilot at Flight Controls gives authority, the player's inputs spend no store (CMD-4 applies only when authority comes from a store). The pilot needs nothing else for now (no power or comms condition). *(My call; a pilot losing control with no power is a later question.)*

Every delta-v figure (each stage's delta-v and thrust-to-weight, STAGE-29: the editor's, the Launch dialog's, and a vessel's in flight on VESSEL_STAGING) burns the craft as flown: who is aboard, and whether it has or would have authority, does not change them; the crew counts for its mass only (planned before launch, actual in flight). Authority stays a rule of flight alone (CMD-5, ENG-12).

### 5. Remote Console (comms.md, command.md)

Agreed 2026-12-16: a Remote Console generates stored commands, for its own craft as well as others, but commands are executed only by a computer on the craft that receives them.

- **Budget.** A vessel with a kerbal who can fly at a Remote Console generates commands at the sum of those seats' `remote_command_bytes_per_s`.
- **Its own vessel first, off the network** (agreed 2026-12-16). If the vessel has a store (a core with a `[probe]` table, its primary store, CMD-6), the store takes from the budget directly, on board; this never touches the comms network and needs no link. It takes up to the core's receive ceiling while the store is below capacity, and once it is full only what keeps it full against its decay (ruling R9, 2026-12-16: a full store taking nothing would fall below full at once and take its ceiling again). Its receive job from the network is capped at the ceiling less what it takes on board. The console never gives authority by itself: a vessel whose only command hardware is a crewed pod and a Remote Console has no store to fill and no authority from it.
- **Only the rest is broadcast.** The broadcast's target rate is the budget less what its own store takes, from the vessel as an endpoint (it needs antennas to reach anyone, like any vessel), on the command topic; none at zero. `Core::sync_command_jobs` keeps one broadcast per such vessel beside home's. A vessel that broadcasts has its own need met (its store takes its whole ceiling, or is full), so it has no receive job: it never takes its own broadcast back over the network.
- **Receivers** match it by topic, as they match home's: a store refills from whatever the network delivers on that topic, from home and from remote consoles together, up to its ceiling (CMD-2 reworded: "from home or a remote console").
- VESSEL_COMMS shows the console's budget, what its own store takes, and the broadcast's offered and delivered rates.

### 6. Engineering Console

Declared and shown (part menu, Crew tab, rack), no effect. A porting issue records it as designed-to-be-designed; crew.md says it grants an engineer benefits that are open.

### 7. Flight: what there is to know (CREW-7)

VESSEL_CREW's `CrewPart` gains a seat list: per seat its title (or Passenger), console, and the kerbal (with trait) or empty. The rack's Crew section draws rows as "title — name (trait letter)" with a console mark; empty seats drawn dim. VESSEL_COMMAND (or VESSEL_COMMS, wherever authority is served today) says what gives the vessel authority: a pilot, the store, or none.

## Left to the builder

- Proto shapes and names (`SetSeatTitle`, the draft's assignment, `LAUNCH_SETUP` crew rows, VESSEL_CREW seats), protocol version bumps.
- How a composed craft's seats are addressed in the draft before part ids are minted (payload slot + its document's part id is one way).
- Save format for seat titles on vessel parts and in craft files.
- Updating the 14 definitions and the fixture parts (`server/nova-server/fixtures/GameData/Nova/Data/Parts`), and every `crew_capacity` reader (`seat_crew`, `Reconcile.crew`, topics).
- Harness coverage: a craft whose seat titles are set in the editor, launched through the Crew tab with chosen kerbals, the seated kerbals checked in KSP; an empty pod with no authority; a probe refilled from a crewed vessel's Remote Console with home out of reach; a crewed vessel with a core whose store refills from its own console with no link.
- Rule ids and wording in the specs.
- An earlier crew attempt (2026-12-15) is set aside on branch `crew-wip-2026-12-15`; the work starts fresh on `crew` from `main`. Pieces of it (proto comments, a `crewPod` fixture part) may be reused where they fit this design.

## Addendum: crew mass (agreed 2026-12-16)

Kerbals have mass (issue #173). One source: Nova's data.

- A kerbal's mass is a definition value in Nova's files: `data/Crew/kerbal.toml`, `mass_kg = 45` (stock's figure for a kerbal in a suit), read strictly by `defs.rs` like every other file. Equipment (EVA kit, jetpacks, parachutes) is its own design later and adds nothing now.
- The server counts it: each seated kerbal adds that mass to their part (`world::Part::mass`), so the vessel's mass, staging figures, delta-v and what KSP is sent include crew.
- Previews count the planned crew, for mass only: the editor's figures put a kerbal in every titled seat (what the pre-fill would seat), replacing the single stand-in pilot; the Launch dialog's figures count the crew picked; a vessel in flight counts the crew aboard. Authority never enters any of them (agreed 2026-12-16): the burn is of the craft as flown, so an untitled or empty Flight Controls seat changes the figures only by a kerbal's mass.
- KSP adds nothing of its own: the client sets stock's `PhysicsGlobals.KerbalCrewMass` to zero and its kerbal mirrors carry no inventory, so KSP's mass is the server's.
