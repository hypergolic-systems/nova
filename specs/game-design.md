# Nova game design: vision and roadmap

Status: draft from a brainstorming session on 2026-12-10, awaiting review.

This document records what Nova is as a *game*: who it is for, what the player does, and the order in which the mechanics get built. It is direction, not a specification. Each roadmap stage gets its own design before it is built.

Statements are marked where they are a proposal that has not been explicitly agreed. Everything else was stated or confirmed by the project owner.

## 1. What Nova is

Nova is a sandbox space programme game on top of KSP. Stock KSP's mechanics break down when a player tries to run several missions at once. Nova's purpose is to make that multi-mission game work, and to make it deep.

There is no win condition. There are grand goals that different players may choose to chase: collect all the science, fly a grand tour, colonise the system. These are achievements, not obligations.

## 2. Play styles

Nova supports three styles. None is required. Each is an investment whose payoff helps the others.

| Style | The player invests in | The payoff |
|---|---|---|
| Exploration programme | Many parallel missions across the system, and the infrastructure to run them | Fast technological progress |
| Colonisation | Sustaining a distant presence through its logistics until it supports itself | A forward base that makes other missions cheaper |
| Deep engineering | Design time on an individual craft: redundancy, efficiency, margins | Doing more with less support; a capable spaceplane cuts the cost of every crew and cargo run |

## 3. Principles

1. **No imposed scarcity.** A player who wants to time-warp through a single Jool mission can, and nothing punishes them. Nova does not force multi-mission logistics on anyone.
2. **Time becomes scarce by choice.** Players adopt multi-mission play because managing a sweeping programme is the fun. Once they do, time is the limited resource: warping forward for one mission advances everything else.
3. **Fly, learn, build better.** The core loop is the one real programmes run. Flying hardware teaches the programme things, and that feeds into the next build.
4. **Hardware is fallible.** Failure is a core concept. It is what makes redundancy, testing and margins worth the effort.
5. **The simulation is deterministic.** Failure is written into the hardware, not rolled at run time. Reloading never changes an outcome.
6. **Several ways to solve a problem.** Mechanics should be nuanced enough that players discover, over many hours, what works well together and what combines unexpectedly. Satisfactory is the reference for getting this right.
7. **Meet the player on their terms.** The game rewards and builds on what the player is already doing. It does not hand out detached side quests.
8. **Do not out-design our ability to build.** The scope is staged (§6). Ambitious systems are deferred until the core is working.

## 4. Anti-goals

- A game the player must optimise to survive. Scarcity is opt-in.
- Abstract progression currencies divorced from what they represent. Kerbal Construction Time's build points, spent on stats, are the cautionary example.
- Fire-and-forget contracts with no connection to the player's programme and no follow-up, as in stock career.
- Progress that can be earned by time-warping with nothing happening.
- The player micromanaging a development programme for each part. Proficiency is something the programme acquires, not a menu.
- Money. The programme is fully funded.

## 5. Design direction by system

These are the ideas agreed so far. They are deliberately not detailed. The stage at which each is designed properly is given in §6.

### 5.1 Hardware and proficiency

- Parts come from a catalogue and have fixed identities. Players do not specify their own engines.
- What belongs to the player is the programme's proficiency with each part, earned by flying it.
- A new piece of hardware has a life cycle:
  1. **Development.** Requires prior experience with the underlying technologies (for an engine: full-flow combustion, densified propellants and so on).
  2. **Test article.** The first units are not guaranteed reliable. The player chooses between a dedicated test flight and betting a real mission on unproven hardware.
  3. **Routine service.** After several flights, reliability is high. Accumulated experience occasionally yields a small performance gain, such as slightly higher specific impulse.
- Those small gains are rewards for flight experience. They are not an upgrade tree and the player does not select them.

### 5.2 Failure

- Each built unit carries its own failure behaviour, fixed when it is built and stored in the save. Example: this engine fails after 886 s of accumulated firing.
- Quickload and revert remain fully available. They replay the same failure.
- Critical parts follow a bathtub curve: early-life failures, a long reliable middle, wear-out.
- Proposed, not yet agreed:
  - After a reload the player knows about the failure and may act on it (shut down early, swap the part). This is accepted, not prevented. Acting on it costs performance or build time.
  - Use consumes life, so ground testing and reuse have a real price.
  - Flight heritage improves the units a line produces: flaws become rarer and later.

### 5.3 Construction and the space programme

- Building anything is a contract the player signs. It commits programme capacity over time. It may be a sunk cost that cannot be cancelled in whole or in part (not settled).
- A new programme has one assembly facility. A mature programme builds several vehicles at once.
- **Stock.** Players can order production runs to hold in inventory. Volume lowers the per-unit cost after a setup period. Integration that draws on stock skips those build times. Stock can become obsolete, which wastes the time spent on it.
- **Quality against speed.** A build can be careful or rushed. This shapes the bathtub curve of the parts produced.
- **Limited parts.** Events can grant prebuilt units of technology the programme cannot yet make.
- Proposed: obsolescence follows from §5.2 without a separate rule, because units stockpiled early keep the flaw rates of an immature line.

### 5.4 Offers

- Programme capacity grows through offers: a challenge with an expansion attached.
- Offers are derived from what the player has already built and done, and ask to make use of it. Example: "You have kept a Duna station occupied for a year. Will you host one of our scientists? We will make it worth your while."
- Offers have follow-up. They are part of an ongoing relationship, not one-off tasks.
- They must feel like rewards, not boxes to tick, and should arise naturally as the programme's capabilities expand.
- Capacity can also come from off-world industry, once a colony has a rich enough supply chain (deferred, §6).

### 5.5 Research

- The player chooses what the programme is researching.
- Research advances with programme activity, not with the calendar. Time warp alone produces nothing.
- A technology needs knowledge and practice. Practice is heritage with precursor hardware. Knowledge is science in a relevant field, depending on where the player went and what they measured.
- Science is sometimes literal field knowledge and sometimes a proxy for general experience: the fuel for an ecosystem of engineers and researchers. Not every technology is found under the regolith of Dres.
- The player has to keep flying and growing as a programme for research to move.
- Proposed: experience has a subject, so what the player flies affects which research it advances.

This gives Nova two clocks:

| | Advances with | Effect of time warp |
|---|---|---|
| Construction | Calendar time, limited by capacity | Speeds it up |
| Research | Programme activity | None |

A single-mission player still earns research from each mission. A multi-mission player earns it several times over in the same calendar span, which is the exploration style's reward.

### 5.6 Crew

What crew provide:
- Experience with life support and cabin systems, which only mature by being flown with people aboard.
- Repair: an engineer on board can solve some problems that would otherwise become failures.
- Science that instruments cannot gather.
- Their own growth. Kerbals gain experience and their capabilities increase.

What crew cost:
- Availability. Crew, especially experienced crew, are a limited resource. A kerbal on the way to Duna is on no other mission.
- Crewed vessels take longer to design (the player's own time) and to build (programme capacity).
- They can die. This is not a game over, but it is emotional, and it is one of the main reasons to invest in the engineering of crewed missions.

## 6. Roadmap

The order in which mechanics are built. Each stage should be playable before the next begins.

| # | Stage | What it delivers |
|---|---|---|
| 1 | Flight systems | The core experience of flying a spacecraft, with the mechanics of the individual core parts. |
| 2 | Space programme | The time clock and the mechanics of managing a programme: construction, capacity, stock. |
| 3 | Science | The first answer to "why are we going there?" |
| 4 | Life support | The first thing that distinguishes crewed from uncrewed flight. |
| 5 | Offers | How the programme grows and how the player's journey is rewarded. |
| 6 | Technological progression | The research map and the activity clock. |
| 7 | Enrichment | Crew experience, part quality, failure, repair. |
| 8 | Colonisation | Colonies, real resource extraction and off-world industry. |

Colonisation is deliberately last and deliberately undesigned. It is a large system of its own, and designing it now risks an ambition that outruns what can be built.

Relationship to `specs/architecture.md`: stage 1 corresponds to the server milestones ([`roadmap.md`](roadmap.md)) up to the component port. The roadmap's final milestone ("comms, science, crew, career") is what stages 2 to 7 break down.

### Implications for earlier stages

Later stages are not designed yet, but two of their ideas constrain data that earlier stages create. Proposed:

- **Built units have identity.** Stock (stage 2) and per-unit failure and heritage (stage 7) both need a part to be an individual object with a history that survives being moved from inventory to a vessel, and across docking and splitting.
- **The server records flight history.** Heritage, research activity and offers all read from what the programme has actually done. It is cheaper to record this from the start than to reconstruct it.

## 7. Open questions

1. Who is the voice making offers (the "we" with scientists to send)?
2. Are build contracts truly uncancellable?
3. What are the subjects of experience and science, and how many are there?
4. Does the early game need a short authored sequence of offers before generated ones take over?
5. What can a crew repair, and how does that interact with a failure that is already written into a unit?
6. Is foreknowledge after a reload acceptable as proposed in §5.2?
7. Before stage 6 exists, are all parts simply available?
