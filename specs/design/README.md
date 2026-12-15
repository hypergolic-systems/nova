# Nova behaviour specifications

These documents say what the game does: what the player sees, what the player can do, and what the game does in response, with the numbers. They exist so that a designed behaviour is not changed or dropped by someone who did not know it was designed.

They were first extracted on 2026-12-13 from the old mod (`legacy/Nova.Core`, `legacy/Nova`, `legacy/configs/overrides`, and the old UI at commit `e18fcaa`), from choices made while building the new server and UI (as they stood at `26c59cd`; recorded as Provisional rules), and from the owner's decisions of 2026-12-09 to 2026-12-13.

They state intent only: what the game does, as designed, in the present tense. They do not say how far the code has got. Where the implementation stands against a rule is tracked in GitHub issues labelled `porting`, each titled with the id of the rule it concerns.

## 1. Three layers

| Layer | Answers | Where |
|---|---|---|
| Vision | Why Nova exists, who it is for, the order mechanics are built in | `specs/game-design.md` |
| Behaviour specs | What the player sees and can do, and what the game does, with numbers and units | `specs/design/` (these documents) |
| Architecture and visual system | How it is built; how it looks | `specs/architecture.md`, `specs/solver-spec.md`, `specs/topic-protocol.md`; `specs/ui-design.md` |

A spec does not describe visual styling (colour, type, layout, spacing), implementation (which process, which message, which function), or the state of the code or its tests. It may name a file only as the source of a rule's intent.

## 2. The specs

| System | Spec | Rule prefix |
|---|---|---|
| Tanks, loadouts, resources, insulation, boil-off | [`tanks.md`](tanks.md) | `TANK-` |
| Stages, firing order, decouplers, feed and drain order, the staging stack | [`staging.md`](staging.md) | `STAGE-` |
| Engines, propellants, thrust, throttle, ignition, gimbal, flameout | [`engines.md`](engines.md) | `ENG-` |
| Electrical power: batteries, generation, consumers and who is served first, the power view | [`power.md`](power.md) | `POW-` |
| The editor's craft: building, name, undo and redo, craft files, launch, revert | [`editor.md`](editor.md) | `EDIT-` |
| Decisions, open and decided | [`decisions.md`](decisions.md) | `DEC-` |

Systems with no spec yet are listed at the end of `decisions.md`, with the open decisions that wait for them.

## 3. What a rule is

Every statement is a numbered rule. A rule is written as:

> **TANK-7 · Inherited.** One or two sentences in the player's terms, with numbers and units.
> Source: where the rule's intent comes from.

- **The id** is stable. It is never renumbered and never reused; a new rule takes the next free number in its file, wherever it is placed. A rule that no longer holds is deleted; its id is not used again. Specs never record what a rule used to say: git holds the history.
- **The status** says who stands behind the rule:

| Status | Meaning | Who sets it |
|---|---|---|
| **Designed** | The owner agreed it. | Only the owner. The source is the decision and its date. |
| **Inherited** | The old mod did it. It is presumed intended until the owner says otherwise. | Whoever extracts it. The source is the file and symbol in the old code that shows it. |
| **Provisional** | Someone building had to choose, and the owner has not yet spoken. | Whoever chose. The rule points at its entry in `decisions.md`. |

- **The source** records where the rule's intent comes from: the owner's decision and its date, the old design's code or data (`legacy/Nova.Core`, `legacy/Nova`, `legacy/configs`, the old UI), or the `decisions.md` entry. It never cites the new implementation or a test, and a rule carries no statement of whether it is implemented.

Numbers come from the old code or from the shipped data (`data/`, `legacy/Nova.Core`, `legacy/configs/overrides`), never from test fixtures: `server/nova-server/fixtures` uses exaggerated values on purpose (its hydrogen loses 43 % a day; the designed resource loses 3 %).

Where the old code, the old UI and a comment disagree with each other, the rule records each and is marked for the owner in `decisions.md`.

## 4. Rules for anyone changing the game

These apply to people and to agents alike.

1. **Read the spec for a system before touching it.** If the system has no spec, read the old implementation and say so in the change.
2. **A change to player-visible behaviour changes the spec in the same commit.** That includes numbers, units, wording a player reads, what a control does, and what is refused.
3. **An agent may add Provisional rules.** It never alters or drops a Designed or an Inherited rule without the owner. If a rule looks wrong, add an Open entry to `decisions.md` and leave the rule as it is.
4. **A designed rule the code does not meet yet is a gap to build, not something to drop.** Open or update a `porting` issue citing the rule id and saying what is missing. Never weaken the rule to match the code, and do not ask whether to keep it.
5. **Tests cite rule ids** where the behaviour is testable: in the test's name or in a comment on it. The spec does not cite the test in return.
6. **Only the owner marks a rule Designed**, and only the owner closes a decision. Record the date and the decision in `decisions.md`, then update the rules it names.
7. **Extract, do not invent.** An Inherited rule cites old code that was read, not a comment about it. What cannot be found in the old code or in an owner's decision is not a rule: it is an Open decision, or a Provisional rule stating the choice that was made.
