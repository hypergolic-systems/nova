# Nova resource solver specification

Status: **draft for review**. This states what the solver must compute, independent of algorithm and language.

Companion to [`architecture.md`](architecture.md).

## 1. Why a specification

The solver has been through several designs: a single LP, a three-phase LP, an iterative α/β LP, and then a split into a water-fill for fuel and an LP for power. Each was built without a written statement of the required result, so fixes were local. The old fuel solver gave wrong answers in three reproducible cases (issues #1, #2, #3), and the old LP's fairness behaviour depended partly on an ε term.

The constraints of the problem are linear. The required *result* is not a linear objective: it is strict priorities, then fairness, then an even split across stores. This document defines that result exactly.

## 2. Scope and scale

- **Resources:** propellants, electric charge, heat, and life-support resources (O₂, CO₂, water, food, waste). Closed loops are in scope.
- **Scale target:** a station of about 1,000 parts and several hundred active processes; a save with on the order of 100 vessels.
- **Coupling across vessels:** logistics links (`architecture.md` D25). Vessels joined by a resource-carrying link form one resource group and are solved together. Comms does not couple vessels into one resource problem (`design/comms.md` COMM-8).
- **Time:** the solver computes rates that hold until the next event. It runs on events, not per frame.

Performance targets are to be set from measurement. Proposed starting points: a typical vessel solve under 1 ms, a station under 10 ms, and no per-frame cost for a vessel with no pending event.

## 3. Model

Reach is a small directed graph of nodes, ports and one-way edges, not a relation between processes and stores (§9 question 12). The relation cannot say which producers may feed which consumers directly, cannot express a resource with no store, and needs a number of variables quadratic in vessel size for vessel-wide resources.

### 3.1 Entities

**Resource.** A conserved quantity with a unit.

**Node.** A junction for one resource. A node stores nothing: what flows in flows out.

**Edge.** Lets a resource move from one node to another node of the same resource, one way, optionally with a maximum rate.

**Store.** Holds one resource and sits on one node: a tank, battery or internal buffer. Has a level `L`, capacity `C`, maximum discharge rate, maximum charge rate and a drain rank. Both rates may be unbounded.

**Process.** Anything that consumes or produces resources at a rate proportional to a single activity level `a`: an engine, fuel cell, solar array, cryocooler, life-support unit, antenna load, logistics transfer. A process has:
- a demand `d ≥ 0`: the activity it wants now (throttle, on/off, available sunlight);
- *ports*: inputs and outputs, each a rate per unit of activity at one node;
- a *role*: a **load**, wanted for its own sake, with a priority class (R1, R2); or a **producer**, wanted only as far as its output has somewhere to go, with a curtail rank (R3). A fuel cell is a producer: it gets the propellant that loads leave;
- `0 ≤ a ≤ d`. A process with `d = 0` has `a = 0` and takes no part in R2.

Inputs and outputs are in fixed proportion. An engine starved of one propellant runs at the activity its scarcest input allows and consumes all inputs at that activity. A process may mix resources of any kind, and its ports may sit on nodes of several vessels (§5).

**Activity limit.** A linear bound on activities, `Σ coefficient × a ≤ max`: a shared capacity over several processes (for example, a shared transfer limit across a logistics link, §5).

**Reach.** Process `p` reaches store `s` exactly when there is a directed path between a port of `p` and the node of `s`, in the direction the resource has to move. Reach is explicit data, built by the caller; the solver does not walk the part tree.
- A vessel-wide resource (power, life support) is one node.
- A propellant has one node per stage, with edges for tanks marked as feeding other stages (§3.5).
- An arbitrary process-to-store relation is expressible by giving every store and port its own node and adding one edge per pair.

**Drain rank.** An integer on each store: higher ranks are discharged first and charged last. It is derived from staging (§3.5).

### 3.2 Variables

For each process, its activity `a_p`. For each edge, a flow `f_e ≥ 0`. For each store, a discharge rate and a charge rate, both `≥ 0`.

### 3.3 Constraints

1. **Activity bounds.** `0 ≤ a_p ≤ d_p`.
2. **Ports.** A process takes `a_p ×` its input rate from the node of each input port and delivers `a_p ×` its output rate to the node of each output port.
3. **Store rate limits.** A store's discharge does not exceed its maximum discharge rate, and its charge does not exceed its maximum charge rate. The limit is per store.
4. **Store state.** An empty store cannot discharge. A full store cannot charge. Decided exactly on the level (§6.2).
5. **Edges.** Flow on an edge is one-way and does not exceed the edge's capacity.
6. **Conservation.** At every node, what arrives (process outputs, store discharge, edges in) equals what leaves (process inputs, store charge, edges out).
7. **Resources with no store.** A consequence of 6 that is worth stating: where no reachable store can absorb a resource (heat with no sink, power with every battery full), it balances exactly among processes, and a producer is throttled to what is taken.

   A heat bus is stated the other way round, in *cold*, the room there is for heat (`design/thermal.md` THERM-1). What makes heat consumes cold, and a radiator is a producer of it, curtailed ahead of fuel cells and they ahead of panels (R3), so that it runs only as far as its cold is taken. Coolant is a store of cold on it (THERM-7), and an evaporator a producer of cold curtailed ahead of radiators, fed from the tanks of coolant (THERM-8). With heat itself on the bus a radiator would have to be a load, and loads are served before producers are held back (§4): a fuel cell whose heat went on the bus would then run only to give the radiator something to reject, against `design/power.md` POW-41.
8. **Activity limits.** Every activity limit holds.

These are all linear. Call the set of solutions the **feasible set**.

### 3.4 Cabin atmosphere and discardable outputs

**Cabin atmosphere is a store, distinct from tanks.** Each pressurised volume holds cabin O₂ and cabin CO₂ as their own resources, sized by the volume. "Cabin CO₂" and "tanked CO₂" are different resources even though they are the same substance: one is mixed into the air the crew breathe, the other is high-pressure gas in a vessel.

- Crew draw cabin O₂ and exhale cabin CO₂. They never interact with tanks directly.
- A regulator is a process that moves tanked O₂ into the cabin. A scrubber is a process that removes cabin CO₂, delivering tanked CO₂ or feeding a converter.
- Cabin CO₂ cannot be vented selectively: there is no way to dump it while keeping the O₂ and N₂. Its level is a hazard, not a capacity. Thresholds on it (and on low cabin O₂) are events with consequences for the crew (§6.1).
- Crew metabolism is therefore never throttled by the solver. Its demand is fixed, its outputs always have somewhere to go (the cabin), and a shortage of its inputs is a failure event, not a reduced activity.

> **Open (owner's decision): cabin CO₂ capacity.** The last two points conflict with the model as it stands. A store has a finite capacity, and by constraints 4 and 6 a full cabin CO₂ store throttles the crew process whose output it takes. Under the model as written, that is what happens: the hazard thresholds are watches on the store and fire on the way up, but if the level reaches the store's capacity the crew's activity is reduced. Either cabin stores are sized far above any survivable level, so that the capacity is never reached while anyone is alive to be throttled, or the crew's outputs are made discardable (below), so that a full cabin vents instead. Not decided.

**Discardable outputs.** A process output is either *must be absorbed* (the process is throttled when nothing can take it: heat from a lab, for example) or *may be discarded* (the surplus is vented overboard: tanked CO₂ from a scrubber whose tank is full, waste water). The flag is per output and set by component type. Surplus solar power is the "must be absorbed" case and needs no special rule: the array is a producer and is curtailed.

A discardable output is modelled with a **vent**: a store that is always empty, cannot discharge, takes any amount, and has the highest drain rank, so that it is charged only with what no other store or consumer can take. What it takes is gone. To make one output of several on a node discardable, the output gets a private node with its own vent and a one-way edge to the shared node. The solver needs no special case.

### 3.5 Propellant reach and drain rank from staging

There are no fuel lines (decision D8). Reach for propellants is built from the staging sequence:

- A **stage** is the set of parts that one staging event discards: everything below a decoupler leaves when that decoupler fires, unless something further down has already taken it. Stages are numbered in firing order, stage 1 first (STAGE-26); a feed mark names a stage, not a number, and stays with it when the stages are reordered (STAGE-21). The parts that are never discarded are one more stage.
- **A tank feeds the consumers of its own stage.** Each propellant has one node per stage; the stage's tanks are stores on it and the stage's engines (and fuel cells, thrusters) draw from it. Two boosters dropped by the same event are one stage and share propellant.
- **A tank can be marked as feeding other stages.** A marked tank sits on a node of its own with a one-way edge to its own stage's node and to the node of each stage it is marked for. The edges are one-way: the receiving stage's tanks do not flow back, and a mark gives no tank-to-tank transfer (R4). Asparagus staging is booster tanks marked as feeding the core's stage; a drop tank is a tank whose stage has no engine, marked for the stage that has one.
- **Drain rank is the staging order.** A store that staging discards earlier outranks one discarded later; stores never discarded rank last. With R5 this gives the wanted behaviour with no further rule: wherever a consumer reaches both, the tank that leaves first drains first, and the one that stays is not touched while the other can supply. The same rank applies to every store, so a battery on a booster is also used first and recharged last.

A decoupler that fires is not a case here: the server separates the vessel in the step in which the stage fires (`architecture.md` §5.5), so each half is a vessel of its own by the time anything is solved.

Not specified: a decoupler's own list of resources it lets across, and a maximum rate per connection (an edge capacity is the place for it; §9 question 7).

## 4. Required result

Among feasible solutions, the solver returns the one selected by the following rules, applied in order. Each rule only chooses among solutions that are optimal for the rules before it.

### R1. Priority

Process classes are ordered. No process may gain activity at the expense of a process in a higher class.

### R2. Fairness within a class

Within one class, satisfaction `a_p / d_p` is **lexicographically max-min fair**: the least-satisfied process is as satisfied as possible; given that, the next least-satisfied is as satisfied as possible; and so on.

Consequence: the result is work-conserving. If a process cannot use supply (because another of its inputs is scarce), that supply goes to the processes that can.

### R3. Producers

Supply from producers is used before stores are discharged.

After all loads, producers run as hard as their outputs can be absorbed, in ascending curtail rank, max-min fair in satisfaction within a rank. Those with a consumable input (a fuel cell) have a higher curtail rank than those without (solar, RTG), so they are curtailed first. Whether the rank is fixed per component type or set by the player is open (§9).

### R4. Minimal circulation

No resource is discharged from one store while being charged into another store of the same resource, unless R1 to R3 require it. This removes "sloshing".

### R5. Split across stores

Given every process's activity, the division across reachable stores is:
1. Stores of higher drain rank are used first, as far as rate limits and reach allow.
2. Among stores of equal rank, discharge is proportional to current level, so that equal tanks stay equal, and unequal tanks keep their ratio and run dry together.
3. Where rate limits or differing reach prevent an exactly proportional split, the split is the feasible one closest to proportional.

"Closest" is defined as follows: among stores of equal rank, the fractional rates `discharge / level`, sorted from largest down, are lexicographically smallest. No store drains a larger fraction of itself per second than reach and limits force. This is the same kind of rule as R2, has a unique solution, and reduces to the proportional split when nothing binds. (Equivalently it minimises the sum of `discharge² / level`. An earlier draft said `(discharge / level)²`, which is wrong: it gives discharge proportional to level squared.)

An empty store is excluded from discharge, and a full store from charge.

Charging uses the same rule with free capacity in place of level, and with drain rank reversed: the store that is drained first is refilled last.

Where routing couples stores of different ranks (a graph in which the higher-ranked store cannot supply everything), the split is one joint lexicographic order over all ranks in a connected part of the graph.

Consequence for §6: equal-rank stores with the same reach empty at the same instant, so simultaneous events are the normal case, not an edge case.

### Uniqueness

R1 to R5 together determine a unique set of activities and a unique rate for every store. The individual store-to-process flows are not unique and are not part of the result. This is the property the old solvers lacked and the reason their results depended on solver internals.

## 5. Coupling across vessels

Vessels joined by a resource-carrying logistics link (`architecture.md` D25) share one solver problem: a cross-vessel transfer is a process whose ports sit on nodes of several vessels, and any shared throughput cap is an activity limit. With that definition cross-vessel transfers need no special treatment: they sit in a priority class, and R2 makes their fairness span the linked vessels. The feasible set has a block structure (one block per vessel, coupled by transfer processes and limits), which an implementation is free to exploit.

Vessels with no active cross-vessel process are independent and are solved independently. Communications does not couple vessels here: relay and originating antennas draw fixed power locally on their own vessel's bus (`design/comms.md` COMM-5 to COMM-8), and link bandwidth is allocated independently by water-filling (COMM-15).

## 6. Time and events

### 6.1 Piecewise-constant rates

Between events every rate is constant and store levels are linear in time. A store is therefore held as a *segment*: an anchor time, the level at the anchor, and its rates. Its level at any time is evaluated from the segment when read; nothing is stepped. An event is any instant at which the solution may change:
- a store becomes empty or full;
- a watched level on a store is crossed (a hysteresis threshold, a hazard level);
- a process's demand changes (player input, schedule, a trajectory of §6.3);
- an external condition changes (eclipse entry or exit, link gained or lost);
- structure changes (staging, docking, part loss).

A store *leaving* empty or full is not an event. A store on a boundary with a net rate inward leaves it without changing the solution: activities depend on levels only through which stores are empty or full, and a solution that charges an empty store is still the solution once that store may also discharge. (The solver is told that the store has left the boundary the next time its part of the problem is solved for another reason.)

Each event reports exactly which stores' segments and which processes' activities or demands changed. That list is what a client is sent.

### 6.2 Exact events

When an event fires, the state it concerns is set exactly: a store that the forecast says is empty is set to zero, and a store that reaches a watched level is set to that level. Tolerances are not used to decide whether a store is alive. There are two stated exceptions, and neither is a tolerance on a level:

- **Time resolution.** Events closer together than 1 ns (plus the rounding of an absolute time of that size) are one instant: a store forecast to empty within that window of the instant being processed is emptied in it. Equal-rank stores with the same reach empty together (R5), so coincident events are the normal case. The amount this misplaces is at most a rate times the window.
- **Rate floor.** A store rate below 1e-9 of its resource's flow scale is zero. The solver's activities are good to about that, and the imbalance left at a node would otherwise lift an empty store off zero by rounding alone.

Event times are computed from each segment's anchor, and periodic times as `first + k × period`, never as a running sum, so the error in an event time does not grow with the number of events.

### 6.3 Local trajectories

State that belongs to one component and evolves by a known law under constant inputs is not stepped by events. It is evaluated in closed form when read. The primitives are:
- linear ramp with clamp (throttle slew, deploy position);
- first-order approach to a target (thermal lag);
- exponential decay (radioactive decay).

Such state causes a re-solve only when a value it feeds into the flow problem has moved by more than a stated tolerance (absolute, or relative to the value), or at a mode change. This replaces the per-component temperature tiers, slew quanta and decay staircases.

Between those re-solves the flow problem holds the value handed over at the last one, so what it sees is a staircase that lags the true value by at most the tolerance. A reader who wants the true value evaluates the trajectory. A ramp ends at its clamp: the value handed over is the clamp exactly, and the trajectory asks for nothing further. An approach or decay ends when it is within a thousandth of the tolerance of its target: the value handed over is the target exactly.

What tolerance justifies a re-solve for each kind of component is open (§9).

### 6.4 Eclipses

Sunlight is occluded by the bodies of the planetary system a vessel is in: its planet and that planet's moons (decision D9, `design/power.md` POW-65). A vessel orbiting the Sun is never occluded. Transitions are events. The strength of sunlight, which falls with the square of the distance from the Sun, is handed over in steps (`design/power.md` POW-10, POW-64).

### 6.5 Long spans

Per-event simulation of a year in low orbit is tens of thousands of events per vessel. Where the pattern of events repeats, whole periods are skipped in one step and the remainder is simulated normally. The result must equal per-event simulation within a stated tolerance (invariant 13).

"The state at the end of a period equals the state at the start, or differs by a constant" is necessary but not sufficient. Skipping requires all of:

- **Declared periodicity.** Periodicity is not guessed from the event stream. It is taken from the periodic inputs the caller registered (sunlight schedules), and applies only when they all share one period, and only up to the next thing that is not periodic (the end of the span, a one-off scheduled action, a trajectory event).
- **The same events.** Two consecutive periods, simulated in full, have the same events: the same causes in the same order at the same phase, setting the same rates and activities.
- **The same discrete state** at their ends: every demand, condition, limit and held trajectory value, and which stores sit on a boundary. Thresholds and hysteresis controllers are part of the pattern.
- **The same change in every store's level** over the period, in both.
- **Splits that do not depend on the levels that drift.** Store rates depend on levels through R5, so a drifting store can change the split from period to period. This holds when, in each connected part of a resource, the stores do not drift; or only one store moves; or stores only discharge (or only charge) and always in proportion; or stores both charge and discharge, always in proportion, from equal fill fractions.

A store that is set exactly during the period (emptied, filled, stopped at a watched level) is reset every period and carries no error forward. Every other store moves by its measured change per period, and the number of periods skipped is limited so that no drifting store reaches empty, full or a watched level; the periods after that are simulated, and skipping resumes on the pattern that follows.

A skip is reported as one event. It re-anchors every store that is moving, including those that return to the same level every period, so a client must be given the segment of each of them, not only of those whose level differs across the skip.

> **Open (owner's decision): approximate skipping.** Stores that both charge and discharge each period from *unequal* fill fractions (two batteries of different sizes that started at different levels) do not change by a constant amount per period: the fill fractions converge. Under the rules above the periods do not match, nothing is skipped, and the span is simulated event by event, exactly, at an order of magnitude more cost than a span that can be skipped. Extrapolating the convergence would make such spans cheap at the price of a looser stated tolerance than invariant 13 has now. Not decided.

### 6.6 Failure

A solve that fails is a reported condition on the vessel, visible in telemetry. The vessel does not continue silently on stale rates: its clock and levels stay at the instant that failed, nothing flows, and every later request returns the same error until its problem is replaced.

Two further conditions are errors of the time layer, not of a solve:
- **Event limit.** More than a set number of events in one advance (a Zeno sequence shows up as an enormous but finite count, since events are at least the time resolution apart). The state is valid at the time reached and the run can be continued.
- **No fixed point.** An instant that does not settle within a bound on its rounds (apply what is due, re-solve, look again). Not expected to be possible; reported, not forced past.

## 7. What the solver does not do

- Rigid-body dynamics, thrust application, and attitude control allocation. (Attitude allocation consumes the solver's results but is a separate problem.)
- Orbit propagation.
- Deciding demand. Hysteresis, schedules and player input set `d_p`; the solver takes it as given.

## 8. Invariants (the test suite)

Each is checked on hand-written cases and on randomised problems.

1. **Feasibility.** Every constraint in §3.3 holds.
2. **Conservation.** For every resource, total discharge plus production equals total charge plus consumption.
3. **Reach.** Every flow is along an edge, in its direction and within its capacity. In particular a store's discharge never exceeds the total draw of the processes that reach it.
4. **Per-store limits.** No store exceeds its own rate limit.
5. **Priority.** No process can gain activity while every process of its own or a higher class keeps at least what it has. (The earlier wording, "zeroing lower-class demand changes nothing above", is false when a lower-class process supplies a higher-class one.)
6. **Fairness.** No process's satisfaction can be raised without lowering that of a process whose satisfaction is equal or lower.
7. **Work conservation.** No process below demand can run harder while every other process keeps at least what it has. (A process can be held back by its outputs or by a link, not only by its inputs.)
8. **No circulation.** Removing any simultaneous discharge-and-charge pair would violate R1 to R3.
9. **Symmetry.** Identical stores with identical reach receive identical rates.
10. **Determinism.** The same problem gives the same result regardless of the order entities were added.
11. **Scale invariance.** Rescaling a resource's unit does not change activities. (This is the property whose absence produced the LP conditioning rules.)
12. **Continuity over time.** Simulating to time T in one call and in many small calls leaves exactly the same state, bit for bit. (Advancing the clock over a span with no event changes no stored number.)
13. **Cycle skipping.** Equal to per-event simulation within tolerance: every store within 1e-6 of its capacity, on the same rates and activities.

Invariants 1 to 11 are properties of one solve, 12 and 13 of the time layer. Three properties of R5 are to be checked as well and have no number here: drain-rank order, the proportional split, and split optimality (§9 question 14).

Regression cases to include from the old solvers:
- parent and child tanks with a one-way edge and a consumer on each (issue #1);
- two consumers sharing a rate-limited propellant where one is starved of a second input (issue #2);
- two stores on one node with different rate limits (issue #3).

## 9. Open questions

1. **Fairness measure.** R2 is fair in satisfaction (`a/d`). The alternative is fairness in absolute rate. Satisfaction is proposed because it treats a small and a large consumer alike.
2. **Drain rank source.** *Decided:* derived from staging (§3.5).
3. **Producer preference.** Fixed rule (free before fuelled) or a per-process rank the player can set?
4. **Priority classes.** How many, and are they fixed per component type or adjustable by the player?
5. **Split rule.** Is proportional-to-level the right requirement for propellant tanks, or should it be equal fraction of capacity? They differ when tanks start at different fill fractions.
6. **Trajectory tolerance.** What drift in a coupled value justifies a re-solve (§6.3)?
7. **Rate limits.** Per tank is specified. Is a limit per connection (pipe between stages) also wanted? The model has it as an edge capacity.

8. **Loads and producers.** Every process is declared either a *load* (priority class; R1, R2) or a *producer* (curtail rank; R3). A fuel cell is a producer: it gets the propellant that loads leave. *Decided:* yes, a fuel cell is a producer and yields propellant to loads. Whether the role is fixed per component type is still open.
9. **R3 restated.** *Applied in §4.* "After all loads, producers run as hard as their outputs can be absorbed, in ascending curtail rank, max-min fair in satisfaction within a rank." The sentence "supply from producers is used before stores" follows from this plus R4 and could be dropped as a rule.
10. **Venting.** *Decided in outline; see §3.4.* Cabin atmosphere and tanked gas are different things. Cabin CO₂ cannot be vented selectively and its build-up is a hazard. *Decided:* a tank does not vent; venting is a feature of particular hardware (a life-support system, for example) and no tank output is discardable by default (`design/tanks.md` TANK-21). Still open: the cabin CO₂ capacity conflict stated in §3.4.
11. **Charging and drain rank.** *Decided:* the store that is drained first is refilled last.
12. **Reach as a graph.** *Decided:* nodes, ports and one-way edges, not a process–store relation. §3 is written on that model.
13. **Dynamic range.** Scale invariance holds per resource, but a process a millionth the size of the largest on the same bus is resolved only coarsely. State a supported range.
14. **Missing invariants.** §8 has none for producer curtail order, drain rank, or split optimality.
15. **Feed marks.** *Answered:* a mark belongs to the part and names a stage; when stages are reordered it follows the stage it names, whatever number that stage then has (`design/staging.md` STAGE-21). Marks are set in the editor and do not change in flight (STAGE-42).
16. **Controllers on a total.** *Answered (needed by `design/power.md` POW-15):* a watch may be on the total level of several stores of one resource. It fires when the sum crosses its level, at an instant exact to the time resolution; unlike a watch on one store it sets no store (which member would carry the difference is not defined), and it fires again only after the total has turned back. Cycle skipping bounds a skip so that the total, moved by the sum of its members' drifts, stays clear of the level. A fuel cell's controller is on this (`design/power.md` POW-15).
17. **Approximate cycle skipping.** See §6.5.
18. **Skipping across short advances.** Cycle detection lives inside one advance call. A caller that advances in steps shorter than a few periods (the server following KSP at high warp, one frame at a time) never skips. It needs either detection that persists across calls or permission to simulate ahead of the reported time.

## 10. Algorithm candidates

Not part of the specification; listed so the prototype has a starting point.

- **Progressive filling** for R1 and R2: raise all unfrozen satisfactions together until a constraint binds, freeze the processes it limits, repeat. Each step needs a feasibility check, which is a small LP or, for propellants, a flow problem.
- **A quadratic programme** for R5, or its closed-form water-filling when reach is uniform.
- **HiGHS** through the `nova-highs` wrapper as the baseline and as a reference oracle for tests.
- **Clarabel** (pure Rust, interior point, handles quadratic objectives) as a candidate for R5 and possibly for the whole problem.
- **Structure to exploit:** few resources against many processes for vessel-wide resources; bipartite flow for propellants; independent blocks per vessel.

The prototype is judged on the invariants in §8, on solve time at the §2 scale, and on how much of it is general-purpose library versus problem-specific code.

Findings that shape the choice:

- A correctness-first reference solver (the "oracle"), built from a sequence of LPs and checked by one independent checker per invariant, is the yardstick for faster solvers; it is not the production solver.
- The split (R5) needs no QP: the lexicographic form is solved with LPs. QP solvers (Clarabel, HiGHS QP) gave wrong or non-converging answers on tiny instances.
- Each stage's optimum must be carried exactly into the next. Imposing it with a tolerance makes later LPs spuriously infeasible.
- Cost follows the number of distinct fairness levels, and each LP call has a fixed cost, so the gains are in structure: split the problem into independent blocks; skip the LP when everything can run at demand; aggregate interchangeable processes and stores (exact); solve activities on the merged LP; compute store rates with closed-form water-filling and max-flow, with no LP.
- Many fairness levels in one large coupled block (the shape cross-vessel activity-limited transfers produce) is the hard shape for progressive filling on an LP, because each level takes LP calls. Comms no longer produces this shape (`design/comms.md` COMM-8); if multi-vessel logistics links do, they need a method specialised to that shape.
- Discardable outputs need no solver change: a vent is an empty store that cannot discharge and is charged last (§3.4).

## 11. Structure changes and saves

A structure change replaces the problem. Setpoints, conditions, watches, schedules and trajectories are carried across by a remap from the old problem to the new. A store is put back on a segment it was on before (after a rebuild, or from a save) when that segment is the line the store is on now, so a simulation built from a save and given its saved segments produces the same events at the same instants as the one that was saved (`architecture.md` §8).
