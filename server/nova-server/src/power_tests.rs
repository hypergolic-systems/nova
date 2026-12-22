//! Electrical power on the shipped definitions (specs/design/power.md),
//! stated as invariants: rate limits, splits across batteries, classes,
//! the fuel cell's controller and manifold, generators' priority, RTG
//! decay, the solar layout and panels that unfold. Each test names the
//! rules it holds the server to.

use std::path::PathBuf;
use std::sync::OnceLock;

use nova_sim::Ephemeris;

use crate::catalog::{Catalog, CraftDef, CraftPart, Placement, TankDef, TIER_MLI};
use crate::resources::Sims;
use crate::world::{Deploy, Gauge, Kinematics, Level, Orbit, PartId, Situation, Vessel, VesselId, World};

const KERBIN: u32 = 1;

fn bodies() -> Ephemeris {
    Ephemeris::new(nova_sim::fixtures::kerbol_bodies())
}

/// The definitions Nova ships, every part taken on trust (no KSP).
fn shipped() -> Catalog {
    static SHIPPED: OnceLock<Catalog> = OnceLock::new();
    SHIPPED
        .get_or_init(|| {
            let c = Catalog::from_dirs(None, &[PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")]);
            assert!(c.problems().is_empty(), "{:?}", c.problems());
            c
        })
        .clone()
}

/// Under KSP's physics 100 km up, on the sunward side of Kerbin (`lit`) or
/// the far side, at UT 0.
fn held(lit: bool) -> Kinematics {
    let sun = crate::trajectory::sun_direction(&bodies(), KERBIN, 0.0).unwrap();
    let s = if lit { 700_000.0 } else { -700_000.0 };
    Kinematics {
        body: KERBIN,
        position: [sun[0] * s, sun[1] * s, sun[2] * s],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Orbiting,
    }
}

fn part(name: &str, parent: Option<usize>) -> CraftPart {
    CraftPart { part: name.into(), parent, stage: None, feeds: vec![], placement: Placement::default(), tanks: None, antenna_relay: false, legs_extended: false, shape: Default::default(), seat_titles: Vec::new(), source: (0, 0) }
}

/// A tank of liquid hydrogen and oxygen for a fuel cell, `fill` of full.
fn reactant_tank(parent: usize, fill: f64) -> CraftPart {
    let tank = |r: &str, l: f64| TankDef { amount: l * fill, ..TankDef::full(r.to_string(), l, TIER_MLI) };
    CraftPart { tanks: Some(vec![tank("Liquid Hydrogen", 400.0), tank("Liquid Oxygen", 200.0)]), ..part("fuelTank", Some(parent)) }
}

fn launch(catalog: &Catalog, parts: Vec<CraftPart>, lit: bool) -> (World, VesselId) {
    let mut w = World::new("power");
    let craft = CraftDef { name: "t".into(), title: "t".into(), parts, root_height: 0.0 };
    let v = w.launch_craft(catalog, &craft, held(lit)).unwrap();
    (w, v)
}

fn sim(w: &mut World) -> Sims {
    let mut sims = Sims::strict();
    sims.sync(w, &bodies());
    sims
}

fn parts<'a>(w: &'a World, v: VesselId, name: &str) -> Vec<&'a crate::world::Part> {
    w.vessels[&v].parts.iter().filter(|p| p.name == name).collect()
}

fn one<'a>(w: &'a World, v: VesselId, name: &str) -> &'a crate::world::Part {
    parts(w, v, name)[0]
}

fn id(w: &World, v: VesselId, name: &str) -> PartId {
    one(w, v, name).id
}

fn edit(w: &mut World, v: VesselId, f: impl FnOnce(&mut Vessel)) {
    let vessel = w.vessels.get_mut(&v).unwrap();
    f(vessel);
    vessel.dirty = true;
}

/// Every battery: (level now, rate, capacity, rate limit).
fn batteries(w: &World, v: VesselId) -> Vec<(f64, f64, f64, f64)> {
    w.vessels[&v]
        .parts
        .iter()
        .filter_map(|p| {
            let b = p.battery.as_ref()?;
            Some((b.level.at(w.ut, b.capacity), b.level.rate, b.capacity, p.def().and_then(|d| d.battery_max_rate).unwrap_or(f64::INFINITY)))
        })
        .collect()
}

fn total_charge(w: &World, v: VesselId) -> f64 {
    batteries(w, v).iter().map(|b| b.0).sum()
}

/// What the bus's devices do together, watts: producers positive.
fn devices_net(w: &World, v: VesselId) -> f64 {
    let mut net = 0.0;
    for p in &w.vessels[&v].parts {
        let Some(d) = p.def() else { continue };
        let x = &p.devices;
        net -= d.load_watts * x.load + d.test_load_watts * x.test_load + d.light_watts * x.light;
        net += d.generator_watts * x.generator + d.solar.as_ref().map_or(0.0, |s| s.watts) * x.solar;
        net += d.fuel_cell.as_ref().map_or(0.0, |c| c.watts) * x.fuel_cell;
        net -= p.tanks.iter().map(|t| t.cooler_power().0).sum::<f64>();
    }
    net
}

#[track_caller]
fn assert_bus_conserves(w: &World, v: VesselId) {
    let into: f64 = batteries(w, v).iter().map(|b| b.1).sum();
    let net = devices_net(w, v);
    assert!((into - net).abs() < 1e-6, "the batteries take {into} W, the devices give {net} W");
}

#[test]
fn pow4_no_battery_moves_charge_faster_than_its_rate_and_together_they_supply_no_more_than_the_sum() {
    // An OKTO (360 kJ at 100 W) and a Z-100 (900 kJ at 250 W), and the
    // OKTO's 1000 W test load on: the batteries can give 350 W together.
    let c = shipped();
    let (mut w, v) = launch(&c, vec![part("probeCoreOcto.v2", None), part("batteryPack", Some(0))], false);
    edit(&mut w, v, |v| v.parts[0].test_load = true);
    let mut sims = sim(&mut w);
    let b = batteries(&w, v);
    for (level, rate, _, limit) in &b {
        assert!(rate.abs() <= limit + 1e-9 && *level > 0.0, "{b:?}");
    }
    let out: f64 = -b.iter().map(|x| x.1).sum::<f64>();
    assert!((out - 350.0).abs() < 1e-9, "both at their limits: {out}");
    // The avionics are served first (POW-18); the test load takes the rest.
    let okto = one(&w, v, "probeCoreOcto.v2");
    assert_eq!(okto.devices.load, 1.0);
    assert!((okto.devices.test_load - 345.0 / 1000.0).abs() < 1e-9);
    assert_bus_conserves(&w, v);
    // Each at one hour's rate (capacity ÷ 3600): both are empty at 3600 s,
    // and then nothing is served.
    sims.advance(&mut w, &bodies(), 3_700.0);
    let b = batteries(&w, v);
    assert!(b.iter().all(|x| x.0 == 0.0 && x.1 == 0.0), "{b:?}");
    assert_eq!(one(&w, v, "probeCoreOcto.v2").devices.load, 0.0);
    assert_bus_conserves(&w, v);
}

#[test]
fn pow6_batteries_of_one_stage_discharge_in_proportion_to_charge_and_charge_in_proportion_to_room() {
    // Three batteries that staging never drops, at different levels, on a
    // spotlight and the OKTO's avionics (55 W, well inside their rates).
    let c = shipped();
    let craft = vec![part("probeCoreOcto.v2", None), part("batteryPack", Some(0)), part("batteryPack", Some(0)), part("spotLight1.v2", Some(0))];
    let (mut w, v) = launch(&c, craft.clone(), false);
    edit(&mut w, v, |v| {
        v.parts[1].battery.as_mut().unwrap().level = Level::constant(0.0, 600_000.0);
        v.parts[2].battery.as_mut().unwrap().level = Level::constant(0.0, 300_000.0);
    });
    sim(&mut w);
    let b = batteries(&w, v);
    let per_level: Vec<f64> = b.iter().map(|x| -x.1 / x.0).collect();
    assert!(per_level.iter().all(|f| (f - per_level[0]).abs() < 1e-12), "discharge in proportion to charge: {b:?}");
    assert!((-b.iter().map(|x| x.1).sum::<f64>() - 55.0).abs() < 1e-9);
    // Charging from an RTG (125 W against 55): in proportion to the room
    // left in each.
    let mut craft = craft;
    craft.push(part("rtg", Some(0)));
    let (mut w, v) = launch(&c, craft, false);
    edit(&mut w, v, |v| {
        v.parts[0].battery.as_mut().unwrap().level = Level::constant(0.0, 60_000.0);
        v.parts[1].battery.as_mut().unwrap().level = Level::constant(0.0, 600_000.0);
        v.parts[2].battery.as_mut().unwrap().level = Level::constant(0.0, 300_000.0);
    });
    sim(&mut w);
    let b = batteries(&w, v);
    let per_room: Vec<f64> = b.iter().map(|x| x.1 / (x.2 - x.0)).collect();
    assert!(per_room.iter().all(|f| (f - per_room[0]).abs() < 1e-12), "charge in proportion to room: {b:?}");
    assert!((b.iter().map(|x| x.1).sum::<f64>() - 70.0).abs() < 1e-9);
    assert_bus_conserves(&w, v);
}

#[test]
fn pow6_stage25_a_battery_staging_drops_first_is_drawn_first_and_its_gauge_is_its_own_pow8() {
    // A Z-100 below a decoupler and one above: the lower one drains first
    // (STAGE-25), so it reaches 30 % while the batteries together are
    // still above it: its gauge says caution, the bus's does not.
    let c = shipped();
    let decoupler = CraftPart { stage: Some(0), ..part("Decoupler.1", Some(0)) };
    let craft = vec![part("probeCoreOcto.v2", None), part("batteryPack", Some(0)), decoupler, part("batteryPack", Some(2))];
    let (mut w, v) = launch(&c, craft, false);
    let mut sims = sim(&mut w);
    let b = batteries(&w, v);
    // The dropped one carries the 5 W of avionics alone.
    assert!((b[2].1 + 5.0).abs() < 1e-9 && b[0].1 == 0.0 && b[1].1 == 0.0, "{b:?}");
    let booster = w.vessels[&v].parts.iter().rev().find(|p| p.battery.is_some()).unwrap().id;
    // 900 kJ at 5 W to 30 %: 126 000 s.
    sims.advance(&mut w, &bodies(), 126_010.0);
    let gauge = |w: &World, p: PartId| w.vessels[&v].part(p).unwrap().battery.as_ref().unwrap().gauge;
    assert_eq!(gauge(&w, booster), Gauge::Caution);
    assert_eq!(w.vessels[&v].bus_gauge, Gauge::Nominal);
    assert!(total_charge(&w, v) > 0.3 * (360_000.0 + 1_800_000.0));
}

#[test]
fn pow18_a_shortage_is_served_by_class_and_shared_by_satisfaction_within_one() {
    // An RTG's 125 W against the avionics (5 W, high), a spotlight (50 W)
    // and a test load (1000 W), both low; no charge left.
    let c = shipped();
    let craft = vec![part("probeCoreOcto.v2", None), part("spotLight1.v2", Some(0)), part("rtg", Some(0))];
    let (mut w, v) = launch(&c, craft, false);
    edit(&mut w, v, |v| {
        v.parts[0].test_load = true;
        v.parts[0].battery.as_mut().unwrap().level = Level::constant(0.0, 0.0);
    });
    sim(&mut w);
    let okto = one(&w, v, "probeCoreOcto.v2");
    let light = one(&w, v, "spotLight1.v2");
    assert_eq!(okto.devices.load, 1.0, "the high class is served whole");
    let share = 120.0 / 1050.0;
    assert!((okto.devices.test_load - share).abs() < 1e-9 && (light.devices.light - share).abs() < 1e-9, "the low class shares what is left");
    assert_eq!(one(&w, v, "rtg").devices.generator, 1.0);
    assert_bus_conserves(&w, v);
}

#[test]
fn pow21_pow23_a_test_load_is_off_at_launch_and_after_a_load_and_a_light_draws_from_launch() {
    let c = shipped();
    let (mut w, v) = launch(&c, vec![part("probeCoreOcto.v2", None), part("spotLight1.v2", Some(0))], false);
    sim(&mut w);
    let okto = one(&w, v, "probeCoreOcto.v2");
    assert!(!okto.test_load && okto.devices.test_load == 0.0);
    assert_eq!(one(&w, v, "spotLight1.v2").devices.light, 1.0, "50 W from launch, no switch");
    assert!((batteries(&w, v)[0].1 + 55.0).abs() < 1e-9);
    edit(&mut w, v, |v| v.parts[0].test_load = true);
    let loaded = crate::save::decode_with(&c, &crate::save::encode(&w)).unwrap();
    assert!(!loaded.vessels[&v].parts[0].test_load, "never saved");
}

/// A Kerbin orbit 100 km up.
fn low_orbit() -> Orbit {
    Orbit { body: KERBIN, elements: nova_sim::OrbitalElements::circular(700_000.0) }
}

#[test]
fn pow13_an_rtg_decays_in_steps_of_a_thousandth_and_a_year_skipped_equals_event_by_event() {
    // On rails, an RTG, a fixed panel and a Z-100 carrying the OKTO's test
    // load through the nights: the battery cycles every orbit and the RTG
    // steps every 46.2 days. Cycle skipping against event by event.
    let c = shipped();
    let craft = vec![part("probeCoreOcto.v2", None), part("rtg", Some(0)), part("solarPanels5", Some(0)), part("batteryPack", Some(0))];
    let run = |skipping: bool| {
        let (mut w, v) = launch(&c, craft.clone(), true);
        edit(&mut w, v, |v| {
            v.parts[0].test_load = true;
            v.orbit = Some(low_orbit());
        });
        let mut sims = sim(&mut w);
        sims.set_cycle_skipping(skipping);
        let year = crate::catalog::KERBIN_YEAR_SECONDS;
        // In ten-day frames, as warp would.
        let mut t = 0.0;
        while t < year {
            t = (t + 864_000.0).min(year);
            sims.advance(&mut w, &bodies(), t);
        }
        // Catch up whatever the event budget left behind.
        for _ in 0..100 {
            sims.advance(&mut w, &bodies(), year);
        }
        (w, v, sims.stats())
    };
    let (a, v, sa) = run(false);
    let (b, _, sb) = run(true);
    eprintln!("a year of RTG decay in low orbit: {} events event by event; skipping {} events, {} periods skipped", sa.0, sb.0, sb.1);
    assert!(sb.1 > 1_000, "whole orbits were skipped between the steps of decay: {sb:?}");
    // The same state, within the solver's tolerance (invariant 13).
    for (x, y) in a.vessels[&v].parts.iter().zip(&b.vessels[&v].parts) {
        if let (Some(p), Some(q)) = (&x.battery, &y.battery) {
            assert!((p.level.at(a.ut, p.capacity) - q.level.at(b.ut, q.capacity)).abs() <= 1e-6 * p.capacity);
        }
        assert!((x.devices.generator - y.devices.generator).abs() < 1e-9);
    }
    // 125 W when new, 0.999 of it a step: after a Kerbin year, 2 steps
    // (106.5 days).
    let half_life = 32_032.0 * 86_400.0;
    let steps = (crate::catalog::KERBIN_YEAR_SECONDS / crate::catalog::rtg_step_seconds(half_life)).floor();
    assert_eq!(steps, 2.0);
    let rtg = one(&a, v, "rtg");
    assert!((rtg.devices.generator - 0.999f64.powi(2)).abs() < 1e-12, "{}", rtg.devices.generator);
    assert_eq!(rtg.rtg_since, Some(0.0), "its age counts from launch");
    // Saved and loaded, it keeps its age.
    let loaded = crate::save::decode_with(&c, &crate::save::encode(&a)).unwrap();
    assert_eq!(loaded.vessels[&v].part(rtg.id).unwrap().rtg_since, Some(0.0));
    // The step boundary: 46.2 days.
    let step = crate::catalog::rtg_step_seconds(half_life);
    assert!((step / 86_400.0 - 46.2).abs() < 0.1);
    assert_eq!(crate::catalog::rtg_decay(half_life, 0.0, step).0, 0.999);
    assert_eq!(crate::catalog::rtg_decay(half_life, 0.0, step - 1e-3).0, 1.0);
}

/// Total level and fuel-cell state at each change of the cell's switch,
/// stepping event by event.
fn cell_switches(w: &mut World, v: VesselId, sims: &mut Sims, until: f64) -> Vec<(f64, bool, f64, Vec<f64>)> {
    let cell = id(w, v, "FuelCell");
    let mut out = Vec::new();
    let mut was = w.vessels[&v].part(cell).unwrap().fuel_cell_running;
    while let Some(t) = sims.next_event(v).filter(|t| *t <= until) {
        sims.advance(w, &bodies(), t);
        let on = w.vessels[&v].part(cell).unwrap().fuel_cell_running;
        if on != was {
            let each: Vec<f64> = batteries(w, v).iter().map(|b| b.0 / b.2).collect();
            out.push((t, on, total_charge(w, v), each));
            was = on;
        }
        if out.len() >= 4 {
            break;
        }
    }
    out
}

#[test]
fn pow15_a_fuel_cell_starts_below_a_fifth_of_the_total_charge_and_stops_above_four_fifths() {
    // Batteries of 360 kJ (the OKTO), 900 kJ, and 900 kJ below a decoupler
    // that drains first: never at one fraction, so the controller can only
    // be on the total. A spotlight and the avionics drain them.
    let c = shipped();
    let decoupler = CraftPart { stage: Some(0), ..part("Decoupler.1", Some(0)) };
    let craft = vec![
        part("probeCoreOcto.v2", None),
        part("batteryPack", Some(0)),
        part("FuelCell", Some(0)),
        reactant_tank(0, 1.0),
        decoupler,
        part("batteryPack", Some(4)),
        part("spotLight1.v2", Some(0)),
    ];
    let (mut w, v) = launch(&c, craft, false);
    let mut sims = sim(&mut w);
    let capacity = 360_000.0 + 1_800_000.0;
    let switches = cell_switches(&mut w, v, &mut sims, 1e7);
    assert!(switches.len() >= 2, "{switches:?}");
    let (_, on, total, each) = &switches[0];
    assert!(*on && (total - 0.2 * capacity).abs() < 1e-3, "on at a fifth of the total: {switches:?}");
    assert!(each.iter().all(|f| (f - 0.2).abs() > 1e-3), "and at no battery's own fifth: {each:?}");
    let (_, on, total, _) = &switches[1];
    assert!(!*on && (total - 0.8 * capacity).abs() < 1e-3, "off at four fifths: {switches:?}");
    // While it ran nothing was drawn from a battery (POW-41).
    assert_bus_conserves(&w, v);

    // With no battery it runs all the time, turned down to what is used.
    let craft = vec![part("FuelCell", None), reactant_tank(0, 1.0), part("spotLight1.v2", Some(0))];
    let (mut w, v) = launch(&c, craft, false);
    sim(&mut w);
    let cell = one(&w, v, "FuelCell");
    assert!(cell.fuel_cell_running);
    assert!((cell.devices.fuel_cell - 50.0 / 2500.0).abs() < 1e-12);
    assert_eq!(one(&w, v, "spotLight1.v2").devices.light, 1.0);
}

#[test]
fn pow16_a_fuel_cell_runs_on_its_manifold_after_its_tanks_are_dry_and_refills_from_a_tenth_to_full() {
    let c = shipped();
    // Dry tanks and a spotlight, no battery: the cell runs (POW-15) from
    // its manifold, 1.466 L at 0.000727 L/s at full output (33.6 minutes;
    // here at 50 W of its 2500).
    let burn: f64 = 0.000496 + 0.000231;
    let craft = vec![part("FuelCell", None), reactant_tank(0, 0.0), part("spotLight1.v2", Some(0))];
    let (mut w, v) = launch(&c, craft.clone(), false);
    let mut sims = sim(&mut w);
    let cell = one(&w, v, "FuelCell");
    assert!(cell.fuel_cell_running);
    assert!((1.466 / burn / 60.0 - 33.6).abs() < 0.05);
    let activity = cell.devices.fuel_cell;
    assert!(activity > 0.0);
    let m = cell.manifold.as_ref().unwrap();
    assert_eq!((m.capacity, m.level.value), (1.466, 1.466), "launched full");
    assert!((m.level.rate + activity * burn).abs() < 1e-12);
    let dry = 1.466 / (activity * burn);
    // Refilling starts at a tenth, from tanks that are empty: nothing comes.
    sims.advance(&mut w, &bodies(), dry - 1.0);
    let cell = one(&w, v, "FuelCell");
    assert!(cell.devices.fuel_cell > 0.0 && cell.manifold.as_ref().unwrap().refilling);
    sims.advance(&mut w, &bodies(), dry + 1.0);
    let cell = one(&w, v, "FuelCell");
    assert_eq!(cell.devices.fuel_cell, 0.0, "the manifold is dry");
    assert!((cell.manifold.as_ref().unwrap().level.ut - dry).abs() < 1e-6);

    // With full tanks: from a tenth to full at 0.1466 L/s less what burns,
    // the reactants taken from the tanks in the cell's proportions.
    let craft = vec![part("FuelCell", None), reactant_tank(0, 1.0), part("spotLight1.v2", Some(0))];
    let (mut w, v) = launch(&c, craft, false);
    let mut sims = sim(&mut w);
    let activity = one(&w, v, "FuelCell").devices.fuel_cell;
    let starts = 0.9 * 1.466 / (activity * burn);
    sims.advance(&mut w, &bodies(), starts + 1.0);
    let cell = one(&w, v, "FuelCell");
    let m = cell.manifold.as_ref().unwrap();
    assert!(m.refilling && (m.level.ut - starts).abs() < 1e-6 && (m.level.value - 0.1466).abs() < 1e-9);
    assert!((m.level.rate - (0.1466 - activity * burn)).abs() < 1e-12);
    let tank = &one(&w, v, "fuelTank").tanks;
    // (Less what the cryogens boil off.)
    let (h2, o2) = (tank[0].level.rate + tank[0].boiloff_rate, tank[1].level.rate + tank[1].boiloff_rate);
    assert!((h2 / o2 - 0.000496 / 0.000231).abs() < 1e-9, "in the cell's proportions");
    assert!((-(h2 + o2) - 0.1466).abs() < 1e-12);
    let full = starts + (1.466 - 0.1466) / (0.1466 - activity * burn);
    sims.advance(&mut w, &bodies(), full + 1.0);
    let m = one(&w, v, "FuelCell").manifold.clone().unwrap();
    assert!(!m.refilling && (m.level.ut - full).abs() < 1e-6, "{m:?}");
    assert_bus_conserves(&w, v);
    // Saved and loaded, the manifold is where it was.
    let loaded = crate::save::decode_with(&c, &crate::save::encode(&w)).unwrap();
    assert_eq!(loaded.vessels[&v].part(id(&w, v, "FuelCell")).unwrap().manifold.as_ref(), Some(&m));
}

#[test]
fn pow41_a_running_fuel_cell_is_turned_down_before_solar_and_no_battery_is_drawn_while_it_runs() {
    // The cell switched on (the batteries below a fifth), a fixed panel,
    // and the OKTO's test load. The cell gives what the loads and the
    // batteries' charge rates (100 W and 250 W) can take, less what the
    // panel gives: the sun coming back turns the cell down by the panel's
    // output, and the panel is never curtailed while the cell runs.
    let c = shipped();
    let craft = vec![
        part("probeCoreOcto.v2", None),
        part("batteryPack", Some(0)),
        part("FuelCell", Some(0)),
        reactant_tank(0, 1.0),
        part("solarPanels5", Some(0)),
    ];
    for (lit, solar) in [(false, 0.0), (true, 90.0)] {
        let (mut w, v) = launch(&c, craft.clone(), lit);
        edit(&mut w, v, |v| {
            v.parts[0].test_load = true;
            for p in &mut v.parts {
                if let Some(b) = p.battery.as_mut() {
                    b.level = Level::constant(0.0, 0.1 * b.capacity);
                }
            }
        });
        sim(&mut w);
        let cell = one(&w, v, "FuelCell");
        assert!(cell.fuel_cell_running);
        let given = 2500.0 * cell.devices.fuel_cell;
        assert!((given - (1005.0 + 350.0 - solar)).abs() < 1e-6, "lit {lit}: {given} W");
        assert_eq!(one(&w, v, "solarPanels5").devices.solar, if lit { 1.0 } else { 0.0 });
        assert!(batteries(&w, v).iter().all(|b| b.1 >= 0.0), "nothing drawn from a battery");
        assert_bus_conserves(&w, v);
    }
}

/// A part's rest rotation `degrees` about the stack (+Y).
fn about_y(degrees: f64) -> Placement {
    let h = (degrees.to_radians() / 2.0) as f32;
    Placement { org_rot: Some(nova_proto::save::Quat { x: 0.0, y: h.sin(), z: 0.0, w: h.cos() }), ..Placement::default() }
}

#[test]
fn pow11_a_layout_gives_what_the_best_attitude_for_it_gives_and_one_panel_its_rating() {
    let mut c = shipped();
    // KSP's word on the OX-STAT: its face is the part's +X.
    assert!(c.set_solar_geometry("solarPanels5", [1.0, 0.0, 0.0], 0.0));
    let panel = |deg: f64| CraftPart { placement: about_y(deg), ..part("solarPanels5", Some(0)) };
    let mut craft = vec![part("probeCoreOcto.v2", None), panel(0.0)];
    let (w, v) = launch(&c, craft.clone(), true);
    // One panel alone: its rating, to the spacing of the 200 directions
    // sampled (the old optimiser's own resolution).
    assert!(crate::world::solar_fraction(&w.vessels[&v]) > 0.99, "one panel alone: its rating");
    craft.extend([panel(90.0), panel(180.0), panel(270.0)]);
    let (mut w, v) = launch(&c, craft, true);
    let f = crate::world::solar_fraction(&w.vessels[&v]);
    // Four round a stack: two at 45° at best, 2 cos 45° of 4 panels.
    let best = 2.0 * std::f64::consts::FRAC_1_SQRT_2 / 4.0;
    assert!(f <= best + 1e-12 && f > best - 0.01, "{f} against {best}");
    edit(&mut w, v, |v| v.parts[0].test_load = true);
    sim(&mut w);
    let given: f64 = parts(&w, v, "solarPanels5").iter().map(|p| 90.0 * p.devices.solar).sum();
    assert!(given > 120.0 && given < 128.0, "about 127 W, not 360: {given}");
    // A tracking panel turns to the sun: alone it gives its rating.
    let mut c = shipped();
    c.set_solar_geometry("solarPanels1", [0.0, 1.0, 0.0], 0.0);
    let (w, v) = launch(&c, vec![part("probeCoreOcto.v2", None), part("solarPanels1", Some(0))], true);
    let mut vessel = w.vessels[&v].clone();
    vessel.parts[1].deploy = Some(Deploy::extended(0.0));
    assert!(crate::world::solar_fraction(&vessel) > 0.9999);
    // POW-40: until KSP has said where the panels face, each its rating.
    let (w, v) = launch(&shipped(), vec![part("probeCoreOcto.v2", None), part("solarPanels5", Some(0)), part("solarPanels5", Some(0))], true);
    assert_eq!(crate::world::solar_fraction(&w.vessels[&v]), 1.0);
}

#[test]
fn pow12_a_panel_starts_folded_makes_power_only_once_extended_and_until_it_has_folded() {
    let mut c = shipped();
    c.set_solar_geometry("solarPanels1", [0.0, 1.0, 0.0], 10.0);
    let craft = vec![part("probeCoreOcto.v2", None), part("solarPanels1", Some(0))];
    let (mut w, v) = launch(&c, craft, true);
    edit(&mut w, v, |v| v.parts[0].test_load = true);
    let mut sims = sim(&mut w);
    let solar = |w: &World| one(w, v, "solarPanels1").devices.solar;
    let deploy = |w: &World| one(w, v, "solarPanels1").deploy.unwrap();
    assert_eq!((deploy(&w).position.value, solar(&w)), (0.0, 0.0), "folded at launch");
    sims.advance(&mut w, &bodies(), 100.0);
    edit(&mut w, v, |v| v.parts[1].deploy.as_mut().unwrap().start(true, 10.0, 100.0));
    sims.sync(&mut w, &bodies());
    sims.advance(&mut w, &bodies(), 109.0);
    assert_eq!(solar(&w), 0.0, "nothing while it unfolds");
    let changes = sims.advance(&mut w, &bodies(), 111.0);
    assert!(solar(&w) > 0.999 && deploy(&w) == Deploy::extended(110.0), "{:?}", deploy(&w));
    let panel = id(&w, v, "solarPanels1");
    assert!(changes[&v].output.contains(&panel), "the client is told");
    edit(&mut w, v, |v| v.parts[1].deploy.as_mut().unwrap().start(false, 10.0, 111.0));
    sims.sync(&mut w, &bodies());
    sims.advance(&mut w, &bodies(), 120.0);
    assert!(solar(&w) > 0.999, "it goes on making power while it folds");
    sims.advance(&mut w, &bodies(), 122.0);
    assert_eq!((solar(&w), deploy(&w)), (0.0, Deploy::folded(121.0)));
    assert_bus_conserves(&w, v);
}

#[test]
fn pow15_a_battery_that_lasts_the_night_never_starts_the_cell_and_one_that_does_not_cycles_it_at_a_fifth_and_four_fifths() {
    // POW-15's purpose: the cell is not used through an ordinary night.
    // On rails in low orbit, an OKTO, a Z-100, an OX-STAT, a fuel cell and
    // its tank. With the avionics alone (5 W) the batteries carry every
    // night: over many orbits, cycle skipping on, the cell never starts
    // and its manifold, which it burns first, is untouched.
    let c = shipped();
    let craft = vec![
        part("probeCoreOcto.v2", None),
        part("batteryPack", Some(0)),
        part("FuelCell", Some(0)),
        reactant_tank(0, 1.0),
        part("solarPanels5", Some(0)),
    ];
    let orbits = |w: &mut World, v: VesselId, sims: &mut Sims, n: f64| -> Vec<(f64, bool, f64)> {
        let period = crate::orbit::period(3.5316e12, &low_orbit().elements);
        let cell = id(w, v, "FuelCell");
        let mut switches = Vec::new();
        let mut was = false;
        let end = n * period;
        while let Some(t) = sims.next_event(v).filter(|t| *t <= end) {
            sims.advance(w, &bodies(), t);
            let on = w.vessels[&v].part(cell).unwrap().fuel_cell_running;
            if on != was {
                switches.push((t, on, total_charge(w, v)));
                was = on;
            }
        }
        sims.advance(w, &bodies(), end);
        switches
    };
    let (mut w, v) = launch(&c, craft.clone(), true);
    edit(&mut w, v, |v| v.orbit = Some(low_orbit()));
    let mut sims = sim(&mut w);
    // A few orbits event by event, then 500 in one advance, as warp would.
    let switches = orbits(&mut w, v, &mut sims, 5.0);
    assert!(switches.is_empty(), "{switches:?}");
    let period = crate::orbit::period(3.5316e12, &low_orbit().elements);
    sims.advance(&mut w, &bodies(), 505.0 * period);
    let cell = one(&w, v, "FuelCell");
    assert_eq!((cell.fuel_cell_running, cell.devices.fuel_cell), (false, 0.0));
    // The cell burns from its manifold first: untouched, nothing burned.
    assert_eq!(cell.manifold.as_ref().unwrap().level.value, 1.466, "no reactant burned");
    assert!(sims.stats().1 > 100, "whole orbits were skipped: {:?}", sims.stats());
    let lowest = 0.2 * (360_000.0 + 900_000.0);
    assert!(total_charge(&w, v) > lowest);

    // With the test load on (1005 W against the panel's 90 W and the
    // batteries' 350 W) they cannot last: the cell starts at a fifth of
    // their total and stops at four fifths, again and again.
    let (mut w, v) = launch(&c, craft, true);
    edit(&mut w, v, |v| {
        v.orbit = Some(low_orbit());
        v.parts[0].test_load = true;
    });
    let mut sims = sim(&mut w);
    let switches = orbits(&mut w, v, &mut sims, 20.0);
    assert!(switches.len() >= 4, "{switches:?}");
    let capacity = 360_000.0 + 900_000.0;
    for (_, on, total) in &switches {
        let at = if *on { 0.2 } else { 0.8 } * capacity;
        assert!((total - at).abs() < 1e-3, "{switches:?}");
    }
}
