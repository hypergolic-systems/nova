# Nova resource solver specification

Status: **draft for review** (2026-12-09). This states what the solver must compute, independent of algorithm and language. The algorithm is chosen afterwards by prototyping against the invariants in §8.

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
- `0 ≤ a ≤ d`.

Inputs and outputs are in fixed proportion. An engine starved of one propellant runs at the activity its scarcest input allows and consumes all inputs at that activity.

A process may mix resources of any kind. The current rule that one device belongs to one solver, with accumulators bridging the two, is an implementation detail and is not part of this model.

**Reach.** A relation between processes and stores: process `p` may draw from or deliver to store `s`. Reach is explicit data, not something the solver derives by walking the part tree.
- For vessel-wide resources (power, life support), every process on a vessel reaches every store of that resource on the vessel.
- For propellants, reach comes from staging structure and from tanks marked as feeding particular stages (decision D8). A decoupler's allowed and one-way resources are inputs to building the relation.

**Drain rank.** An integer on each store: higher ranks are drawn first. Its source is to be defined (see §9); it must come from data the player can see.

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

Given the total each process draws, the division across reachable stores is:
1. Stores of higher drain rank are used first, as far as rate limits and reach allow.
2. Among stores of equal rank, discharge is proportional to current level, so that equal tanks stay equal and unequal tanks converge in ratio.
3. Where rate limits or differing reach prevent an exactly proportional split, the split is the feasible one closest to proportional.

"Closest" is defined as minimising the sum over stores of `(discharge / level)²`. This has a unique solution and reduces to the proportional split when nothing binds.

Charging uses the same rule with free capacity in place of level.

### Uniqueness

R1 to R5 together determine a unique set of activities and a unique rate for every store. This is the property the current solvers lack and the reason results have depended on solver internals.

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
5. **Priority.** Lowering every lower-class demand to zero does not change any higher-class activity.
6. **Fairness.** No process's satisfaction can be raised without lowering that of a process whose satisfaction is equal or lower.
7. **Work conservation.** If any process is below demand, at least one of its inputs has no spare feasible supply.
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
2. **Drain rank source.** Staging order, a configuration value, a player control, or derived from the tank-to-stage marks?
3. **Producer preference.** Fixed rule (free before fuelled) or a per-process rank the player can set?
4. **Priority classes.** How many, and are they fixed per component type or adjustable by the player?
5. **Split rule.** Is proportional-to-level the right requirement for propellant tanks, or should it be equal fraction of capacity? They differ when tanks start at different fill fractions.
6. **Trajectory tolerance.** What drift in a coupled value justifies a re-solve (§6.3)?
7. **Rate limits.** Per tank is specified. Is a limit per connection (pipe between stages) also wanted?

## 10. Algorithm candidates

Not part of the specification; listed so the prototype has a starting point.

- **Progressive filling** for R1 and R2: raise all unfrozen satisfactions together until a constraint binds, freeze the processes it limits, repeat. Each step needs a feasibility check, which is a small LP or, for propellants, a flow problem.
- **A quadratic programme** for R5, or its closed-form water-filling when reach is uniform.
- **HiGHS** through the existing `nova-highs` wrapper as the baseline and as a reference oracle for tests.
- **Clarabel** (pure Rust, interior point, handles quadratic objectives) as a candidate for R5 and possibly for the whole problem.
- **Structure to exploit:** few resources against many processes for vessel-wide resources; bipartite flow for propellants; independent blocks per vessel.

The prototype is judged on the invariants in §8, on solve time at the §2 scale, and on how much of it is general-purpose library versus problem-specific code.
