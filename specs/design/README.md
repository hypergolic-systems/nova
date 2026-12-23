# Nova game mechanics

These specs say what the game does: what the player sees and can do, and what the game does in response, with the numbers. They are aspirational: they exist so that design decisions get written down and future sessions can work from them. They are not contracts.

| System | Spec | Rule prefix |
|---|---|---|
| Tanks, loadouts, insulation, boil-off | [`tanks.md`](tanks.md) | `TANK-` |
| Stages, firing order, decouplers, feed and drain order | [`staging.md`](staging.md) | `STAGE-` |
| Engines, propellants, thrust, ignition, gimbal, flameout | [`engines.md`](engines.md) | `ENG-` |
| Electrical power | [`power.md`](power.md) | `POW-` |
| Communications | [`comms.md`](comms.md) | `COMM-` |
| Command: authority, a probe core's store of commands, remote consoles | [`command.md`](command.md) | `CMD-` |
| Control: SAS, RCS, the control point, sharing attitude work among gimbals, wheels and RCS | [`control.md`](control.md) | `CTL-` |
| Crew: the roster, seats and their consoles, who sits where | [`crew.md`](crew.md) | `CREW-` |
| Science: instruments, files, storage, the archive | [`science.md`](science.md) | `SCI-` |
| Heat: the heat bus, radiators, coolant, evaporators, RTG heat | [`thermal.md`](thermal.md) | `THERM-` |
| Aerodynamics: drag, lift, stability, parachutes, aerodynamic loads | [`aero.md`](aero.md) | `AERO-` |
| The editor's craft | [`editor.md`](editor.md) | `EDIT-` |
| Payloads: launchers, payload crafts, composition at launch | [`payloads.md`](payloads.md) | `PAY-` |
| Landing legs: moving, suspension, breaking | [`landing-legs.md`](landing-legs.md) | `LEG-` |
| Vessels: break-up, which vessel is flown | [`vessels.md`](vessels.md) | `VES-` |

The vision is [`game-design.md`](../game-design.md). Systems with no spec yet are listed in [`roadmap.md`](../roadmap.md) under "Specs to write".

- **One file per system, mechanics only.** How anything is shown is in [`ui-design.md`](../ui-design.md), which uses a rule's own id for its presentation.
- **Intent only.** Present tense, what the game does; never what is built or what came before.
- **Rules** are short numbered statements: `**TANK-7.** text`. An id is stable and never reused; a rule that no longer holds is deleted.
- **`Open:`** under a rule marks a question about it that is not decided yet.
- **Where the code stands** against the specs is tracked in GitHub issues labelled `porting`, each titled with the rule id. Changing a rule files or updates an issue for every part of the code that no longer matches it, and closes the issues it makes moot. Tests cite rule ids where the behaviour is testable.
- **No real parts or resources.** A spec describes the system in the abstract: what a kind of component does and what its figures mean. Which parts exist and every figure of one (a thrust, a capacity, a rate) are data, in the definitions under `data/` (`specs/part-data.md`); a spec never lists them. Examples use hypothetical parts with round numbers.
- **Numbers come from the design**, never from test fixtures (`server/nova-server/fixtures` exaggerates on purpose).
