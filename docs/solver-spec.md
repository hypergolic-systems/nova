# Nova resource solver specification

Status: **draft for review** (2026-12-09; revised the same day after the reference implementation in `crates/nova-solver`, see §11). This states what the solver must compute, independent of algorithm and language. The algorithm is chosen afterwards by prototyping against the invariants in §8.

Companion to [`architecture.md`](architecture.md).

## 1. Why a specification

The solver has been through several designs: a single LP, a three-phase LP, an iterative α/β LP, and then a split into a water-fill for fuel and an LP for power. Each was built without a written statement of the required result, so fixes were local. The current fuel solver gives wrong answers in three reproducible cases (issues #1, #2, #3), and the LP's fairness behaviour depends partly on an ε term.

The constraints of the problem are linear. The required *result* is not a linear objective: it is strict priorities, then fairness, then an even split across stores. This document defines that result exactly.

## 2. Scope and scale

- **Resources:** propellants, electric charge, heat, and life-support resources (O₂, CO₂, water, food, waste). Closed loops are in scope.
- **Scale target:** a station of about 1,000 parts and several hundred active processes; a save with on the order of 100 vessels.
- **Coupling across vessels:** comms. Transmission consumes resources on every vessel along a path, so allocation is a world-level problem.
- **Time:** the solver computes rates that hold until the next event. It runs on events, not per frame.

Performance targets are to be set from measurement. Proposed starting points: a typical vessel solve under 1 ms, a station under 10 ms, and no per-frame cost for a vessel with no pending event.

## 3. Model

### 3.1 Entities

**Resource.** A conserved quantity with a unit.

**Store.** Holds one resource: a tank, battery or internal buffer. Has a level `L`, capacity `C`, maximum discharge rate and maximum charge rate. Both rates may be unbounded.

**Process.** Anything that consumes or produces resources at a rate proportional to a single activity level `a`: an engine, fuel cell, solar array, cryocooler, life-support unit. A process has:
- a demand `d ≥ 0`: the activity it wants now (throttle, on/off, available sunlight);
- per-unit input rates and output rates, each for one resource;
- a priority class;
- `0 ≤ a ≤ d`. A process with `d = 0` has `a = 0` and takes no part in R2.

Inputs and outputs are in fixed proportion. An engine starved of one propellant runs at the activity its scarcest input allows and consumes all inputs at that activity.

A process may mix resources of any kind. The current rule that one device belongs to one solver, with accumulators bridging the two, is an implementation detail and is not part of this model.

**Reach.** A relation between processes and stores: process `p` may draw from or deliver to store `s`. Reach is explicit data, not something the solver derives by walking the part tree.
- For vessel-wide resources (power, life support), every process on a vessel reaches every store of that resource on the vessel.
- For propellants, reach comes from staging structure and from tanks marked as feeding particular stages (decision D8). A decoupler's allowed and one-way resources are inputs to building the relation.

**Drain rank.** An integer on each store: higher ranks are drawn first. It is derived from staging: a tank discarded earlier outranks a tank discarded later (§9 question 2).

### 3.4 Cabin atmosphere and discardable outputs

(Placed here for reading order; numbering to be tidied when §3 is rewritten on the graph model.)

**Cabin atmosphere is a store, distinct from tanks.** Each pressurised volume holds cabin O₂ and cabin CO₂ as their own resources, sized by the volume. "Cabin CO₂" and "tanked CO₂" are different resources even though they are the same substance: one is mixed into the air the crew breathe, the other is high-pressure gas in a vessel.

- Crew draw cabin O₂ and exhale cabin CO₂. They never interact with tanks directly.
- A regulator is a process that moves tanked O₂ into the cabin. A scrubber is a process that removes cabin CO₂, delivering tanked CO₂ or feeding a converter.
- Cabin CO₂ cannot be vented selectively: there is no way to dump it while keeping the O₂ and N₂. Its level is a hazard, not a capacity. Thresholds on it (and on low cabin O₂) are events with consequences for the crew.
- Crew metabolism is therefore never throttled by the solver. Its demand is fixed, its outputs always have somewhere to go (the cabin), and a shortage of its inputs is a failure event, not a reduced activity.

**Discardable outputs.** A process output is either *must be absorbed* (the process is throttled when nothing can take it: heat from a lab, for example) or *may be discarded* (the surplus is vented overboard: tanked CO₂ from a scrubber whose tank is full, waste water). The flag is per output and set by component type. Surplus solar power is the same case and needs no special rule.

### 3.2 Variables

For each process, activity `a_p`. For each reachable pair and resource, a flow `f[s,p] ≥ 0` out of the store and a flow `g[p,s] ≥ 0` into it.

### 3.3 Constraints

1. **Activity bounds.** `0 ≤ a_p ≤ d_p`.
2. **Process balance.** For each process and each resource it uses: flows drawn from stores plus flows received directly from producers equal `a_p ×` its input rate; likewise for outputs.
3. **Store rate limits.** Total discharge from a store does not exceed its maximum discharge rate; total charge does not exceed its maximum charge rate. The limit is per store.
4. **Store state.** An empty store cannot discharge. A full store cannot charge.
5. **Reach.** Flows exist only between pairs in the reach relation.
6. **Conservation.** Every unit leaving a store or producer arrives at exactly one consumer or store.
7. **Resources with no store.** A resource that no reachable store can absorb (for example heat with no sink) must balance exactly among processes.
8. **Link capacities.** A cross-vessel process (§5) is also bounded by the capacity of each link it uses.

These are all linear. Call the set of solutions the **feasible set**.

## 4. Required result

Among feasible solutions, the solver returns the one selected by the following rules, applied in order. Each rule only chooses among solutions that are optimal for the rules before it.

### R1. Priority

Process classes are ordered. No process may gain activity at the expense of a process in a higher class.

### R2. Fairness within a class

Within one class, satisfaction `a_p / d_p` is **lexicographically max-min fair**: the least-satisfied process is as satisfied as possible; given that, the next least-satisfied is as satisfied as possible; and so on.

Consequence: the result is work-conserving. If a process cannot use supply (because another of its inputs is scarce), that supply goes to the processes that can.

### R3. Producers

Supply from producers is used before stores are discharged.

Among producers that must be curtailed, those with a consumable input (a fuel cell) are curtailed before those without (solar, RTG). Whether this is a fixed rule or a per-process rank is open (§9).

### R4. Minimal circulation

No resource is discharged from one store while being charged into another store of the same resource, unless R1 to R3 require it. This removes "sloshing".

### R5. Split across stores

Given every process's activity, the division across reachable stores is:
1. Stores of higher drain rank are used first, as far as rate limits and reach allow.
2. Among stores of equal rank, discharge is proportional to current level, so that equal tanks stay equal and unequal tanks converge in ratio.
3. Where rate limits or differing reach prevent an exactly proportional split, the split is the feasible one closest to proportional.

"Closest" is defined as follows: among stores of equal rank, the fractional rates `discharge / level`, sorted from largest down, are lexicographically smallest. No store drains a larger fraction of itself per second than reach and limits force. This is the same kind of rule as R2, has a unique solution, and reduces to the proportional split when nothing binds. (Equivalently it minimises the sum of `discharge² / level`. An earlier draft said `(discharge / level)²`, which is wrong: it gives discharge proportional to level squared.)

An empty store is excluded from discharge, and a full store from charge.

Charging uses the same rule with free capacity in place of level. Whether drain rank applies to charging in the same or the reverse order is open (§9).

Consequence for §6: equal-rank stores with the same reach empty at the same instant, so simultaneous events are the normal case, not an edge case.

### Uniqueness

R1 to R5 together determine a unique set of activities and a unique rate for every store (confirmed on 60,000 randomised problems, each re-solved shuffled and rescaled). The individual store-to-process flows are not unique and are not part of the result. This is the property the current solvers lack and the reason results have depended on solver internals.

## 5. Coupling across vessels

A transmission is a process whose inputs include resources on several vessels (transmit power at each hop) and whose activity is its data rate as a fraction of demand. Link capacities are additional linear constraints.

With that definition comms needs no special treatment: transmissions are processes in a priority class, and R2 makes their fairness span vessels. The feasible set has a block structure (one block per vessel, coupled by link constraints), which an implementation is free to exploit.

Vessels with no active cross-vessel process are independent and are solved independently.

## 6. Time and events

### 6.1 Piecewise-constant rates

Between events every rate is constant and store levels are linear in time. An event is any instant at which the solution may change:
- a store becomes empty or full;
- a process's demand changes (player input, hysteresis threshold, schedule);
- an external condition changes (eclipse entry or exit, link gained or lost);
- structure changes (staging, docking, part loss).

### 6.2 Exact events

When an event fires, the state it concerns is set exactly: a store that the forecast says is empty is set to zero. Tolerances are not used to decide whether a store is alive.

### 6.3 Local trajectories

State that belongs to one component and evolves by a known law under constant inputs is not stepped by events. It is evaluated in closed form when read. The primitives are:
- linear ramp with clamp (throttle slew, deploy position);
- first-order approach to a target (thermal lag);
- exponential decay (radioactive decay).

Such state causes a re-solve only when a value it feeds into the flow problem moves by more than a stated tolerance, or at a mode change. This replaces the per-component temperature tiers, slew quanta and decay staircases.

### 6.4 Eclipses

Sunlight is occluded by the body being orbited and by its daughter bodies (decision D9). Transitions are events. A vessel orbiting the Sun is not assumed to be always lit if a body can occlude it.

### 6.5 Long spans

Per-event simulation of a year in low orbit is tens of thousands of events per vessel. When a vessel's state at the end of one orbital period equals its state at the start, or differs by a constant amount per period, whole periods are skipped in one step and the remainder is simulated normally. The result must equal per-event simulation within a stated tolerance; that equality is a test.

### 6.6 Failure

A solve that fails is a reported condition on the vessel, visible in telemetry. The vessel does not continue silently on stale rates.

## 7. What the solver does not do

- Rigid-body dynamics, thrust application, and attitude control allocation. (Attitude allocation consumes the solver's results but is a separate problem.)
- Orbit propagation.
- Deciding demand. Hysteresis, schedules and player input set `d_p`; the solver takes it as given.

## 8. Invariants (the test suite)

Each is checked on hand-written cases and on randomised problems.

1. **Feasibility.** Every constraint in §3.3 holds.
2. **Conservation.** For every resource, total discharge plus production equals total charge plus consumption.
3. **Reach.** Every flow is between a pair in the reach relation. In particular a store's discharge never exceeds the total draw of the processes that reach it.
4. **Per-store limits.** No store exceeds its own rate limit.
5. **Priority.** No process can gain activity while every process of its own or a higher class keeps at least what it has. (The earlier wording, "zeroing lower-class demand changes nothing above", is false when a lower-class process supplies a higher-class one.)
6. **Fairness.** No process's satisfaction can be raised without lowering that of a process whose satisfaction is equal or lower.
7. **Work conservation.** No process below demand can run harder while every other process keeps at least what it has. (A process can be held back by its outputs or by a link, not only by its inputs.)
8. **No circulation.** Removing any simultaneous discharge-and-charge pair would violate R1 to R3.
9. **Symmetry.** Identical stores with identical reach receive identical rates.
10. **Determinism.** The same problem gives the same result regardless of the order entities were added.
11. **Scale invariance.** Rescaling a resource's unit does not change activities. (This is the property whose absence produced the LP conditioning rules.)
12. **Continuity over time.** Simulating to time T in one call equals simulating in many small calls.
13. **Cycle skipping.** Equal to per-event simulation within tolerance.

Regression cases to include from the current solvers:
- parent and child tanks with a one-way edge and a consumer on each (issue #1);
- two consumers sharing a rate-limited propellant where one is starved of a second input (issue #2);
- two stores on one node with different rate limits (issue #3).

## 9. Open questions

1. **Fairness measure.** R2 is fair in satisfaction (`a/d`). The alternative is fairness in absolute rate. Satisfaction is proposed because it treats a small and a large consumer alike.
2. **Drain rank source.** *Decided:* derived from staging. A tank that staging discards earlier drains before a tank discarded later, wherever the feed configuration lets the consumer reach both. Rank is the stage at which the tank leaves the vessel; tanks never discarded rank last.
3. **Producer preference.** Fixed rule (free before fuelled) or a per-process rank the player can set?
4. **Priority classes.** How many, and are they fixed per component type or adjustable by the player?
5. **Split rule.** Is proportional-to-level the right requirement for propellant tanks, or should it be equal fraction of capacity? They differ when tanks start at different fill fractions.
6. **Trajectory tolerance.** What drift in a coupled value justifies a re-solve (§6.3)?
7. **Rate limits.** Per tank is specified. Is a limit per connection (pipe between stages) also wanted?

8. **Loads and producers.** The reference implementation needed every process to be declared either a *load* (priority class; R1, R2) or a *producer* (curtail rank; R3). A fuel cell is a producer: it gets the propellant that loads leave. *Decided:* yes, a fuel cell is a producer and yields propellant to loads. Whether the role is fixed per component type is still open.
9. **R3 restated.** Proposed: "after all loads, producers run as hard as their outputs can be absorbed, in ascending curtail rank, max-min fair in satisfaction within a rank." The sentence "supply from producers is used before stores" then follows from this plus R4 and need not be a rule.
10. **Venting.** *Decided in outline (2026-12-09); see §3.4.* Cabin atmosphere and tanked gas are different things. Tanked gas can be vented; cabin CO₂ cannot be vented selectively and its build-up is a hazard. Still open: which tank outputs are discardable by default, and whether venting is automatic or a player-controlled valve.
11. **Charging and drain rank.** *Decided:* the store that is drained first is refilled last.
12. **Reach as a graph.** *Decided:* adopt the graph model. The implementation models reach as nodes, ports and one-way edges, not a process–store relation: the relation cannot express a resource with no store, and is quadratic for vessel-wide resources. Edge capacities (question 7) are then one bound each. §3 should be rewritten on that model once agreed.
13. **Dynamic range.** Scale invariance holds per resource, but a process a millionth the size of the largest on the same bus is resolved only coarsely. State a supported range.
14. **Missing invariants.** §8 has none for producer curtail order, drain rank, or split optimality. The implementation checks all three.

## 10. Algorithm candidates

Not part of the specification; listed so the prototype has a starting point.

- **Progressive filling** for R1 and R2: raise all unfrozen satisfactions together until a constraint binds, freeze the processes it limits, repeat. Each step needs a feasibility check, which is a small LP or, for propellants, a flow problem.
- **A quadratic programme** for R5, or its closed-form water-filling when reach is uniform.
- **HiGHS** through the existing `nova-highs` wrapper as the baseline and as a reference oracle for tests.
- **Clarabel** (pure Rust, interior point, handles quadratic objectives) as a candidate for R5 and possibly for the whole problem.
- **Structure to exploit:** few resources against many processes for vessel-wide resources; bipartite flow for propellants; independent blocks per vessel.

The prototype is judged on the invariants in §8, on solve time at the §2 scale, and on how much of it is general-purpose library versus problem-specific code.

## 11. Reference implementation (2026-12-09)

`crates/nova-solver` holds the model, one independent checker per invariant 1–11, and a correctness-first reference solver (the "oracle") built from a sequence of LPs on HiGHS. It is the yardstick for faster candidates, not the production solver.

Measured on the development machine, release build:

| Case | Cold solve | Re-solve after one demand change |
|---|---|---|
| Rocket, 50 parts | 3.7 ms | 3.0 ms |
| Rocket, 300 parts | 14.6 ms | 9.9 ms |
| Station, 1,000 parts | 25 ms | 16–18 ms |
| Comms, 100 vessels | 77 ms | 48 ms |

This misses the §2 targets (1 ms and 10 ms) by about 3x. Findings that shape the next step:
- The split (R5) needs no QP. Two QP solvers (Clarabel, HiGHS QP) gave wrong or non-converging answers on tiny instances; the lexicographic form is solved with LPs.
- Imposing each stage's optimum with a tolerance made later LPs spuriously infeasible. Optima must be carried exactly.
- Cost follows the number of distinct fairness levels, and each LP call has a fixed cost, so the gains are in structure: aggregating interchangeable processes and stores (exact; about 1,600 columns to under 100 on the station), closed-form water-filling for single-node resources, and max-flow for propellant.

### Fast solver (same day)

`nova_solver::fast` returns the oracle's activities and store rates and meets the targets. It splits the problem into independent blocks, skips the LP when everything can run at demand, solves activities on a much smaller merged LP (station: 1,578×396 down to 25×30), and computes store rates with water-filling and max-flow, no LP.

| Case | Oracle cold | Fast cold (LP path forced) | Fast re-solve after a demand change |
|---|---|---|---|
| Rocket, 50 parts | 4.1 ms | 0.6 ms | 0.03 ms |
| Rocket, 300 parts | 16.6 ms | 2.0 ms | 0.8 ms |
| Station, 1,000 parts | 26 ms | 0.9 ms | 0.4 ms |
| Station, 4,000 parts | 152 ms | 1.4 ms | 0.5 ms |
| Comms, 100 vessels | 84 ms | 25 ms | 21 ms in the coupled block |

Agreement with the oracle: largest difference 1.2e-11 over 72,000 random problems and 96,000 re-solves, against a tolerance of 1e-6. No solve fell back to the oracle.

Open after this stage:
- **Comms** is the weak case: many fairness levels in one large coupled block, each an LP. Needs a method specialised to that shape.
- **R5 on a graph** is under-specified: how ranks interact when routing couples them. Both solvers use one joint lexicographic order over all ranks in a connected part.
- **§6.1** should list a store *leaving* empty or full as an event. Activities depend only on each node's aggregate limits; any other level change affects only the split, which is far cheaper.
- **R5.2** says unequal tanks "converge in ratio". Proportional discharge keeps the ratio constant; the tanks empty together.
- HiGHS without presolve occasionally returns "unknown" on a tiny LP; the solver retries with presolve and has not needed the oracle fallback.

### Time layer (2026-12-10)

`nova_solver::sim` advances a problem through time on the fast solver. Stores hold an anchor time, level and rates; levels are closed form, so simulating to T in one call or many is bitwise equal (invariant 12). Coincident events (within 1 ns plus rounding) are one instant. Watches on store levels drive hysteresis controllers and hazard alarms. The three trajectory primitives feed demand. Discardable outputs are modelled as a vent: an empty store that cannot discharge and is charged last; no solver change was needed.

| One year in low orbit (5,800 orbits) | Event by event | With cycle skipping |
|---|---|---|
| Station, 100 parts | 22 s | 0.12 s |
| Station, 1,000 parts, fuel cells off | 93 s | 0.47 s |
| Station, 1,000 parts, as generated | 84 s | 7.9 s |

Per event the cost is the solve: about 1.6 ms on a station of any size, because sunset, sunrise and a battery bank filling or emptying each dirty the one large block (15–17 LPs). The 0.4 ms re-solve figure above is for a single demand change.

Spec changes this stage calls for (not yet applied to the sections above):
- **§6.1:** a store *leaving* empty or full is not an event; it matters only to the solver's cache. (Corrects the note in the fast-solver section.)
- **§6.2:** "no tolerances" needs two stated exceptions: a time resolution for coincident events, and a floor below which a store rate is zero (LP rounding otherwise lifts an empty store off zero).
- **§3.4:** a cabin CO₂ store with a finite capacity throttles the crew when it fills, contradicting "a hazard, not a capacity". Either size cabin stores far above any survivable level or make crew outputs discardable. *Open.*
- **§6.3:** say which value is held between trajectory events (currently the value at the event, so the staircase lags by at most tolerance × duration) and how a first-order approach ends.
- **§6.5:** "equal or differing by a constant" is not sufficient for skipping. It also needs the same event sequence and declared periodicity. Not handled: stores that both charge and discharge each period from unequal fill fractions (the per-period change is not constant). That case falls back to event-by-event and is why the as-generated station takes 7.9 s. Extrapolating it needs a looser stated tolerance. *Open.*
- **§6.6:** add the event-limit (Zeno) error.
- **§8 invariant 12** can be stated as exact equality.
