//! TEMPORARY SEAM: resource simulation for one vessel.
//!
//! This is the only module that knows about `nova_solver`. It is a stand-in
//! for the event-driven time-stepping layer (`nova_solver::sim`, solver-spec
//! §6) and is meant to be deleted when that lands. What the rest of the
//! server relies on is small:
//!
//! - [`solve`]: bring a vessel's stores up to `ut`, solve the static problem
//!   there, and write the result back as rates;
//! - [`advance`]: move a vessel from its current state to `ut`, stopping to
//!   re-solve at the exact UT each store empties or fills;
//! - both return the set of parts whose reported state changed.
//!
//! State lives on the vessel ([`Level`] ramps on tanks and batteries, a
//! thrust fraction on engines), not here.
//!
//! How a vessel becomes a solver problem (all of it provisional):
//!
//! - electric charge is one vessel-wide node; batteries are stores on it;
//! - a fluid is one node per *crossfeed group*: the part tree cut at every
//!   decoupler, so an engine draws only from tanks on its own side of every
//!   decoupler (a placeholder for "tanks are marked as feeding stages", D8);
//! - an engine is a load in class 1 whose demand is the throttle;
//! - avionics are a load in class 0; a generator is a producer;
//! - boil-off is a class 0 load on a private node of its tank, so that it
//!   drains that tank and no other.
//!
//! Not modelled: cooler power draw, Isp against pressure, anything thermal.

use std::collections::{BTreeMap, BTreeSet};

use nova_solver::{fast, Builder, NodeId, Process, ProcessId, ResourceId, Store, StoreId};

use crate::catalog::{self, ELECTRIC_CHARGE};
use crate::world::{Level, PartId, Vessel};

/// Rates smaller than this (litres or joules per second) are solver noise.
const RATE_EPS: f64 = 1e-9;
/// A store this close to a bound, as a fraction of capacity, is at it.
const LEVEL_EPS: f64 = 1e-12;
/// Upper bound on events handled in one `advance`, against a livelock.
const MAX_EVENTS: usize = 10_000;

/// Fraction of the uncooled boil-off rate left at a cooling stage.
fn boiloff_factor(stage: u32, max_stage: u32) -> f64 {
    if stage == 0 {
        1.0
    } else if stage >= max_stage {
        0.0
    } else {
        0.25
    }
}

/// Bring every store's `(value, ut)` up to `ut` at its current rate, snapping
/// to a bound it has reached.
fn settle(vessel: &mut Vessel, ut: f64) {
    let snap = |level: &mut Level, capacity: f64| {
        let mut value = level.at(ut, capacity);
        let eps = capacity * LEVEL_EPS;
        if level.rate < 0.0 && value <= eps {
            value = 0.0;
        } else if level.rate > 0.0 && value >= capacity - eps {
            value = capacity;
        }
        level.value = value;
        level.ut = ut;
    };
    for part in &mut vessel.parts {
        for tank in &mut part.tanks {
            snap(&mut tank.level, tank.capacity);
        }
        if let Some(b) = &mut part.battery {
            snap(&mut b.level, b.capacity);
        }
    }
}

/// The UT at which a store next empties or fills, if any.
pub fn next_event(vessel: &Vessel) -> Option<f64> {
    let hit = |level: &Level, capacity: f64| -> Option<f64> {
        if level.rate < 0.0 {
            Some(level.ut + level.value / -level.rate)
        } else if level.rate > 0.0 {
            Some(level.ut + (capacity - level.value) / level.rate)
        } else {
            None
        }
    };
    let mut next: Option<f64> = None;
    for part in &vessel.parts {
        let tanks = part.tanks.iter().map(|t| hit(&t.level, t.capacity));
        let battery = part.battery.iter().map(|b| hit(&b.level, b.capacity));
        for t in tanks.chain(battery).flatten() {
            next = Some(next.map_or(t, |n: f64| n.min(t)));
        }
    }
    next
}

/// Advance the vessel to `ut`, re-solving at each store event on the way.
/// Returns the parts whose rates or thrust changed.
pub fn advance(vessel: &mut Vessel, from_ut: f64, ut: f64) -> BTreeSet<PartId> {
    let mut changed = BTreeSet::new();
    let mut now = from_ut;
    for _ in 0..MAX_EVENTS {
        match next_event(vessel) {
            Some(t) if t <= ut => {
                now = t.max(now);
                changed.append(&mut solve(vessel, now));
            }
            _ => return changed,
        }
    }
    log::error!(
        target: "resources",
        "vessel {}: gave up after {MAX_EVENTS} events between UT {from_ut} and {ut}; freezing its rates",
        vessel.id
    );
    settle(vessel, ut);
    changed.append(&mut freeze(vessel));
    changed
}

/// Zero every rate. What is left when the solver cannot produce a result.
fn freeze(vessel: &mut Vessel) -> BTreeSet<PartId> {
    let mut changed = BTreeSet::new();
    for part in &mut vessel.parts {
        let mut touched = false;
        for tank in &mut part.tanks {
            touched |= tank.level.rate != 0.0 || tank.boiloff_rate != 0.0;
            tank.level.rate = 0.0;
            tank.boiloff_rate = 0.0;
        }
        if let Some(b) = &mut part.battery {
            touched |= b.level.rate != 0.0;
            b.level.rate = 0.0;
        }
        touched |= part.thrust_fraction != 0.0;
        part.thrust_fraction = 0.0;
        if touched {
            changed.insert(part.id);
        }
    }
    changed
}

/// Crossfeed group of each part: the part tree cut above every decoupler.
fn groups(vessel: &Vessel) -> BTreeMap<PartId, usize> {
    let mut group: BTreeMap<PartId, usize> = BTreeMap::new();
    let mut next = 1;
    // Parts are ordered parents-first.
    for part in &vessel.parts {
        let g = if part.is_decoupler() || part.parent == 0 {
            next += 1;
            next - 1
        } else {
            group.get(&part.parent).copied().unwrap_or(0)
        };
        group.insert(part.id, g);
    }
    group
}

/// Solver resources and per-group nodes for fluids, created on first use.
#[derive(Default)]
struct Fluids {
    resources: BTreeMap<String, ResourceId>,
    nodes: BTreeMap<(usize, String), NodeId>,
}

impl Fluids {
    fn resource(&mut self, b: &mut Builder, name: &str) -> ResourceId {
        *self.resources.entry(name.to_string()).or_insert_with(|| b.resource(name))
    }

    fn node(&mut self, b: &mut Builder, group: usize, name: &str) -> NodeId {
        let r = self.resource(b, name);
        *self.nodes.entry((group, name.to_string())).or_insert_with(|| b.node(r))
    }
}

/// Settle the vessel at `ut`, solve there and write the rates back. Returns
/// the parts whose rates or thrust changed. Clears `vessel.dirty`.
pub fn solve(vessel: &mut Vessel, ut: f64) -> BTreeSet<PartId> {
    settle(vessel, ut);
    vessel.dirty = false;

    let group = groups(vessel);
    let mut b = Builder::new();
    let ec = b.resource(ELECTRIC_CHARGE);
    let bus = b.node(ec);
    let mut fluids = Fluids::default();

    // (part index, tank index) per tank store, in store order; likewise the
    // rest. Filled as the problem is built, read back after the solve.
    let mut tank_stores: Vec<(usize, usize, StoreId)> = Vec::new();
    let mut battery_stores: Vec<(usize, StoreId)> = Vec::new();
    let mut boiloffs: Vec<(usize, usize, ProcessId, f64)> = Vec::new();
    let mut engines: Vec<(usize, ProcessId, f64)> = Vec::new();

    for (pi, part) in vessel.parts.iter().enumerate() {
        let g = group.get(&part.id).copied().unwrap_or(0);
        for (ti, tank) in part.tanks.iter().enumerate() {
            let shared = fluids.node(&mut b, g, &tank.resource);
            let per_second = catalog::resource(&tank.resource).map_or(0.0, |r| r.boiloff_per_second);
            let boiloff =
                per_second * tank.capacity * boiloff_factor(tank.cooling_stage, tank.cooling_max_stage());
            let store = Store::new(tank.level.value, tank.capacity).named(&format!("tank {}/{ti}", part.id));
            if boiloff > 0.0 {
                let r = fluids.resource(&mut b, &tank.resource);
                let own = b.node(r);
                b.edge(own, shared);
                let s = b.store(own, store);
                let p = b.process(Process::load(0).named("boiloff").input(own, boiloff));
                tank_stores.push((pi, ti, s));
                boiloffs.push((pi, ti, p, boiloff));
            } else {
                tank_stores.push((pi, ti, b.store(shared, store)));
            }
        }
        if let Some(battery) = &part.battery {
            let s = b.store(bus, Store::new(battery.level.value, battery.capacity).named("battery"));
            battery_stores.push((pi, s));
        }
        let Some(def) = part.def() else { continue };
        if def.load_watts > 0.0 {
            b.process(Process::load(0).named("avionics").input(bus, def.load_watts));
        }
        if def.generator_watts > 0.0 {
            b.process(Process::producer(0).named("generator").output(bus, def.generator_watts));
        }
        if let Some(engine) = &def.engine {
            let demand = if part.ignited { vessel.throttle.clamp(0.0, 1.0) } else { 0.0 };
            let mut p = Process::load(1).named("engine").demand(demand);
            for (name, flow) in engine.max_volume_flows() {
                p = p.input(fluids.node(&mut b, g, name), flow);
            }
            engines.push((pi, b.process(p), demand));
        }
    }

    let solution = b.try_build().map_err(|e| e.to_string()).and_then(|p| fast::solve(&p).map_err(|e| e.to_string()));
    let solution = match solution {
        Ok(s) => s,
        Err(e) => {
            // solver-spec §6.6: no result means nothing flows, loudly.
            log::error!(target: "resources", "vessel {} at UT {ut}: {e}; freezing its rates", vessel.id);
            return freeze(vessel);
        }
    };

    let clean = |rate: f64| if rate.abs() < RATE_EPS { 0.0 } else { rate };
    let mut changed = BTreeSet::new();
    let mut boiloff_of: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (pi, ti, p, rate) in boiloffs {
        boiloff_of.insert((pi, ti), clean(solution.activity[p.index()] * rate));
    }
    for (pi, ti, s) in tank_stores {
        let rate = clean(solution.net_charge(s));
        let boiloff = boiloff_of.get(&(pi, ti)).copied().unwrap_or(0.0);
        let part = &mut vessel.parts[pi];
        let tank = &mut part.tanks[ti];
        if tank.level.rate != rate || tank.boiloff_rate != boiloff {
            tank.level.rate = rate;
            tank.boiloff_rate = boiloff;
            changed.insert(part.id);
        }
    }
    for (pi, s) in battery_stores {
        let rate = clean(solution.net_charge(s));
        let part = &mut vessel.parts[pi];
        if let Some(battery) = &mut part.battery {
            if battery.level.rate != rate {
                battery.level.rate = rate;
                changed.insert(part.id);
            }
        }
    }
    for (pi, p, demand) in engines {
        let activity = solution.activity[p.index()];
        // Activity within solver tolerance of the demand is the demand.
        let fraction = if activity < 1e-9 {
            0.0
        } else if (activity - demand).abs() < 1e-9 {
            demand
        } else {
            activity.min(1.0)
        };
        let part = &mut vessel.parts[pi];
        if part.thrust_fraction != fraction {
            part.thrust_fraction = fraction;
            changed.insert(part.id);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Kinematics, Situation, World};

    fn kin() -> Kinematics {
        Kinematics {
            body: 1,
            position: [700_000.0, 0.0, 0.0],
            velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            angular_velocity: [0.0; 3],
            situation: Situation::Prelaunch,
        }
    }

    fn vessel(craft: &str) -> Vessel {
        let mut w = World::new("t");
        let id = w.launch(craft, kin()).unwrap();
        w.vessels.remove(&id).unwrap()
    }

    fn total(v: &Vessel, resource: &str, ut: f64) -> f64 {
        v.parts
            .iter()
            .flat_map(|p| &p.tanks)
            .filter(|t| t.resource == resource)
            .map(|t| t.level.at(ut, t.capacity))
            .sum()
    }

    fn ignite(v: &mut Vessel, part_name: &str) {
        v.parts.iter_mut().find(|p| p.name == part_name).unwrap().ignited = true;
        v.throttle = 1.0;
    }

    #[test]
    fn at_rest_only_boil_off_moves_and_the_generator_covers_the_avionics() {
        let mut v = vessel("two-stage");
        solve(&mut v, 0.0);
        for p in &v.parts {
            assert_eq!(p.thrust_fraction, 0.0);
            if let Some(b) = &p.battery {
                assert_eq!(b.level.rate, 0.0, "a full battery with surplus generation holds");
            }
            for t in &p.tanks {
                if t.resource == "Liquid Hydrogen" {
                    assert!((t.level.rate + 2000.0 * 5.0e-6).abs() < 1e-12);
                    assert_eq!(t.boiloff_rate, -t.level.rate);
                } else {
                    assert_eq!(t.level.rate, 0.0, "{}", t.resource);
                }
            }
        }
    }

    #[test]
    fn a_burning_engine_drains_only_its_own_side_of_the_decoupler_at_its_mass_flow() {
        let mut v = vessel("two-stage");
        ignite(&mut v, "boosterEngine");
        solve(&mut v, 0.0);
        let engine = v.parts.iter().find(|p| p.name == "boosterEngine").unwrap();
        assert_eq!(engine.thrust_fraction, 1.0);
        let def = engine.def().unwrap().engine.as_ref().unwrap();

        // Propellant mass leaves the booster tank at exactly thrust / (Isp g0).
        let tank = v.parts.iter().find(|p| p.name == "boosterTank").unwrap();
        assert!((tank.mass(0.0).rate + def.max_mass_flow()).abs() < 1e-9);
        // The upper stage shares "Liquid Oxygen" by name but not by reach.
        let upper = v.parts.iter().find(|p| p.name == "cryoTank").unwrap();
        assert_eq!(upper.tanks[1].level.rate, 0.0);
    }

    #[test]
    fn burn_out_is_an_exact_event_and_consumption_matches_the_integrated_flow() {
        let mut v = vessel("two-stage");
        ignite(&mut v, "boosterEngine");
        solve(&mut v, 100.0);
        let def = v.parts.iter().find(|p| p.name == "boosterEngine").unwrap().def().unwrap();
        let flows = def.engine.as_ref().unwrap().max_volume_flows();
        let rp1_flow = flows.iter().find(|(n, _)| *n == "RP-1").unwrap().1;
        let burn_out = 100.0 + 1350.0 / rp1_flow;
        assert!((next_event(&v).unwrap() - burn_out).abs() < 1e-9);

        // Step in awkward increments; at every step the level is what a
        // constant flow from ignition would have left.
        let mut ut: f64 = 100.0;
        let mut flamed_out_at = None;
        while ut < burn_out + 5.0 {
            let next = ut + 0.37;
            let changed = advance(&mut v, ut, next);
            ut = next;
            let expect = (1350.0 - rp1_flow * (ut - 100.0)).max(0.0);
            assert!((total(&v, "RP-1", ut) - expect).abs() < 1e-6, "ut {ut}");
            if !changed.is_empty() && flamed_out_at.is_none() {
                flamed_out_at = Some(ut);
            }
        }
        assert!(flamed_out_at.is_some_and(|t| t >= burn_out && t < burn_out + 0.37));
        let tank = v.parts.iter().find(|p| p.name == "boosterTank").unwrap();
        for t in &tank.tanks {
            assert_eq!(t.level.value, 0.0, "{} is exactly empty", t.resource);
            assert_eq!(t.level.rate, 0.0);
            assert!((t.level.ut - burn_out).abs() < 1e-9, "anchored at the event, not at a step");
        }
        assert_eq!(v.parts.iter().find(|p| p.name == "boosterEngine").unwrap().thrust_fraction, 0.0);
        assert_eq!(next_event(&v).map(|t| t > ut), Some(true), "only boil-off is left");
    }

    #[test]
    fn a_battery_drains_to_exactly_empty_and_charges_to_exactly_full() {
        // No generator: 18 kJ at 30 W lasts 600 s.
        let mut v = vessel("probe");
        solve(&mut v, 0.0);
        assert!((v.parts[0].battery.as_ref().unwrap().level.rate + 30.0).abs() < 1e-9);
        advance(&mut v, 0.0, 1000.0);
        let b = v.parts[0].battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate), (0.0, 0.0));
        assert!((b.level.ut - 600.0).abs() < 1e-6);

        // With a generator and a half-empty battery: +10 W until full.
        let mut v = vessel("two-stage");
        v.parts[0].battery.as_mut().unwrap().level.value = 9_000.0;
        solve(&mut v, 0.0);
        assert!((v.parts[0].battery.as_ref().unwrap().level.rate - 10.0).abs() < 1e-9);
        advance(&mut v, 0.0, 2000.0);
        let b = v.parts[0].battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate), (18_000.0, 0.0));
        assert!((b.level.ut - 900.0).abs() < 1e-6);
    }

    #[test]
    fn cooling_reduces_boil_off_and_the_level_is_continuous_across_the_change() {
        let mut v = vessel("two-stage");
        solve(&mut v, 0.0);
        advance(&mut v, 0.0, 50.0);
        let before = total(&v, "Liquid Hydrogen", 50.0);
        let lh2 = &mut v.parts.iter_mut().find(|p| p.name == "cryoTank").unwrap().tanks[0];
        assert_eq!(lh2.cooling_max_stage(), 1);
        lh2.cooling_stage = 1;
        let changed = solve(&mut v, 50.0);
        assert_eq!(changed.len(), 1);
        assert_eq!(total(&v, "Liquid Hydrogen", 50.0), before);
        let lh2 = &v.parts.iter().find(|p| p.name == "cryoTank").unwrap().tanks[0];
        assert_eq!((lh2.level.rate, lh2.boiloff_rate), (0.0, 0.0));
    }

    #[test]
    fn throttle_scales_consumption_linearly() {
        let mut v = vessel("two-stage");
        ignite(&mut v, "boosterEngine");
        solve(&mut v, 0.0);
        let full = v.parts.iter().find(|p| p.name == "boosterTank").unwrap().mass(0.0).rate;
        v.throttle = 0.25;
        solve(&mut v, 0.0);
        let quarter = v.parts.iter().find(|p| p.name == "boosterTank").unwrap().mass(0.0).rate;
        assert!((quarter - 0.25 * full).abs() < 1e-9);
        assert_eq!(v.parts.iter().find(|p| p.name == "boosterEngine").unwrap().thrust_fraction, 0.25);
    }
}
