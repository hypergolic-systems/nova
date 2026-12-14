# Nova behaviour specifications

These documents say what the game does: what the player sees, what the player can do, and what the game does in response, with the numbers. They exist so that a designed behaviour is not changed or dropped by someone who did not know it was designed.

They were first extracted on 2026-12-13 from the old mod (`mod/Nova.Core`, `mod/Nova`, `configs/overrides`, and the old UI on the `main` branch), from the new server and UI as they stood at `26c59cd`, and from the owner's decisions of 2026-12-09 to 2026-12-13.

## 1. Three layers

| Layer | Answers | Where |
|---|---|---|
| Vision | Why Nova exists, who it is for, the order mechanics are built in | `docs/game-design.md`. Not yet in the repository: it is an untracked draft in the owner's working copy. |
| Behaviour specs | What the player sees and can do, and what the game does, with numbers and units | `docs/design/` (these documents) |
| Architecture and visual system | How it is built; how it looks | `docs/architecture.md`, `docs/solver-spec.md`, `docs/topic-protocol.md`; `docs/ui-design.md` |

A spec does not describe visual styling (colour, type, layout, spacing) or implementation (which process, which message, which function). It may name a file or a test, but only as the source of a rule or the evidence that it is ported.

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

> **TANK-7 · Inherited · Ported.** One or two sentences in the player's terms, with numbers and units.
> Source: where the rule comes from. Port: what the new implementation does.

- **The id** is stable. It is never renumbered and never reused; a new rule takes the next free number in its file, wherever it is placed. A rule that is withdrawn keeps its line, marked *Withdrawn*, with the decision that withdrew it.
- **The status** says who stands behind the rule:

| Status | Meaning | Who sets it |
|---|---|---|
| **Designed** | The owner agreed it. | Only the owner. The source is the decision and its date. |
| **Inherited** | The old mod did it. It is presumed intended until the owner says otherwise. | Whoever extracts it. The source is the file and symbol in the old code that shows it. |
| **Provisional** | Someone building had to choose, and the owner has not yet spoken. | Whoever chose. The source is where the choice was made, and the rule points at its entry in `decisions.md`. |

- **The port state** says where the new implementation stands against the rule:

| Port state | Meaning |
|---|---|
| **Ported** | The server or the new UI does it. The rule cites the file or the test. |
| **Not ported** | It is missing. The rule says what is missing. |
| **Differs** | The new implementation does something else. The rule says exactly how. These are the dangerous ones. |

A rule with one part ported and another not takes the worse state and says which part is which. "Not ported (in progress on branch `x`)" means someone is building it now.

Numbers come from code or from the shipped data (`data/`, `mod/Nova.Core`, `configs/overrides`), never from test fixtures: `crates/nova-server/fixtures` uses exaggerated values on purpose (its hydrogen loses 43 % a day; the designed resource loses 3 %).

Where the old code, the old UI and a comment disagree with each other, the rule records each and is marked for the owner in `decisions.md`.

## 4. Rules for anyone changing the game

These apply to people and to agents alike.

1. **Read the spec for a system before touching it.** If the system has no spec, read the old implementation and say so in the change.
2. **A change to player-visible behaviour changes the spec in the same commit.** That includes numbers, units, wording a player reads, what a control does, and what is refused.
3. **An agent may add Provisional rules.** It never alters or drops a Designed or an Inherited rule without the owner. If a rule looks wrong, add an Open entry to `decisions.md` and leave the rule as it is.
4. **A designed feature the new side cannot support yet is a porting gap to build, not something to drop.** Mark the rule Not ported and say what is missing. Do not ask whether to keep it.
5. **Tests cite rule ids** where the behaviour is testable: in the test's name or in a comment on it. A rule's port state cites the test in return.
6. **Only the owner marks a rule Designed**, and only the owner closes a decision. Record the date and the decision in `decisions.md`, then update the rules it names.
7. **Extract, do not invent.** An Inherited rule cites old code that was read, not a comment about it. What cannot be found in the old code or in an owner's decision is not a rule: it is an Open decision, or a Provisional rule describing what the new code does.

## 5. Keeping the port state true

The port state is a claim about code and goes stale as code changes. Whoever ports a behaviour moves its rule to Ported and cites the test in the same commit. Whoever finds a port state wrong corrects it; that needs no decision.
