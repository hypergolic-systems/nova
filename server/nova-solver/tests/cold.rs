//! A heat bus that carries cold: the room there is for heat (spec §3.3
//! point 7; thermal.md THERM-1, THERM-5). What makes heat consumes cold;
//! radiators and evaporators are producers of it, curtailed after fuel cells
//! are; coolant is a store of it, full when the coolant is cold.
//!
//! With heat itself on the bus and radiators as loads, a fuel cell would run
//! only to give the radiators something to reject. These tests state that it
//! never does here (power.md POW-41), and who gets cold when it is short.

mod common;
use common::{close, solve_checked};
use nova_solver::{Builder, Process, ProcessId, Solution, Store, StoreId};

/// Watts at full activity.
const SOLAR_W: f64 = 1000.0;
const CELL_W: f64 = 2500.0;
const CELL_HEAT_W: f64 = 1667.0;
const COOLER_W: f64 = 50.0;
const COOLER_HEAT_W: f64 = 500.0;
const EVAPORATOR_W: f64 = 25_000.0;
const PUMP_W_PER_W: f64 = 0.01;
/// Joules the battery and the coolant can hold.
const STORE_J: f64 = 1000.0;

/// One craft: a load (avionics), a cooler, a panel, a cell, a radiator, an
/// evaporator and coolant. Every case starts from [`Craft::default`].
struct Craft {
    load_w: f64,
    cooler_on: bool,
    sun: bool,
    /// A full battery, or none.
    battery: bool,
    radiator_w: f64,
    pump: bool,
    evaporator_on: bool,
    /// Joules of cold in the coolant.
    coolant: f64,
}

impl Default for Craft {
    fn default() -> Self {
        Craft { load_w: 500.0, cooler_on: false, sun: true, battery: true, radiator_w: 5000.0, pump: true, evaporator_on: true, coolant: STORE_J }
    }
}

struct Solved {
    s: Solution,
    load: ProcessId,
    cooler: ProcessId,
    solar: ProcessId,
    cell: ProcessId,
    radiator: ProcessId,
    evaporator: ProcessId,
    coolant: StoreId,
}

impl Solved {
    fn of(&self, p: ProcessId) -> f64 {
        self.s.activity[p.0]
    }
}

fn on(yes: bool) -> f64 {
    if yes { 1.0 } else { 0.0 }
}

fn solve(craft: Craft) -> Solved {
    let mut b = Builder::new();
    let (h2, ec, cold) = (b.resource("H2"), b.resource("EC"), b.resource("cold"));
    let (tank, bus, cold_bus) = (b.node(h2), b.node(ec), b.node(cold));
    b.store(tank, Store::new(1000.0, 1000.0));
    if craft.battery {
        b.store(bus, Store::new(STORE_J, STORE_J).max_rate(500.0));
    }
    let coolant = b.store(cold_bus, Store::new(craft.coolant, STORE_J));
    let load = b.process(Process::load(0).named("load").input(bus, craft.load_w));
    let cooler =
        b.process(Process::load(1).named("cooler").demand(on(craft.cooler_on)).input(bus, COOLER_W).input(cold_bus, COOLER_HEAT_W));
    let solar = b.process(Process::producer(0).named("solar").demand(on(craft.sun)).output(bus, SOLAR_W));
    let cell = b.process(Process::producer(1).named("cell").input(tank, 0.01).input(cold_bus, CELL_HEAT_W).output(bus, CELL_W));
    let mut p = Process::producer(2).named("radiator").output(cold_bus, craft.radiator_w);
    if craft.pump {
        p = p.input(bus, craft.radiator_w * PUMP_W_PER_W);
    }
    let radiator = b.process(p);
    let evaporator =
        b.process(Process::producer(3).named("evaporator").demand(on(craft.evaporator_on)).output(cold_bus, EVAPORATOR_W));
    let s = solve_checked(&b.build());
    Solved { s, load, cooler, solar, cell, radiator, evaporator, coolant }
}

#[test]
fn sun_covers_the_load() {
    let r = solve(Craft::default());
    close(r.of(r.cell), 0.0);
    close(r.of(r.solar), 0.5);
    close(r.of(r.radiator), 0.0);
    close(r.of(r.evaporator), 0.0);
}

#[test]
fn warm_coolant_never_runs_the_cell() {
    // Radiator and evaporator both cool it; the panel turns the pump.
    let r = solve(Craft { coolant: STORE_J / 2.0, ..Craft::default() });
    close(r.of(r.cell), 0.0);
    close(r.of(r.solar), 0.55);
    close(r.of(r.radiator), 1.0);
    close(r.of(r.evaporator), 1.0);
}

#[test]
fn in_the_dark_the_cell_runs_for_its_loads_only() {
    let r = solve(Craft { sun: false, ..Craft::default() });
    close(r.of(r.load), 1.0);
    // The radiator takes the cell's own heat and no more; the little over a
    // fifth is the pump.
    close(r.of(r.radiator) * 5000.0, r.of(r.cell) * CELL_HEAT_W);
    assert!((0.2..0.203).contains(&r.of(r.cell)), "{}", r.of(r.cell));
    close(r.of(r.evaporator), 0.0);
}

#[test]
fn avionics_before_coolers() {
    // Cold for the load's power first; the cooler gets what is left, less
    // what making its own power takes.
    let r = solve(Craft {
        load_w: 100.0,
        cooler_on: true,
        sun: false,
        battery: false,
        radiator_w: 100.0,
        pump: false,
        evaporator_on: false,
        coolant: 0.0,
    });
    close(r.of(r.load), 1.0);
    close(r.of(r.radiator), 1.0);
    close(r.of(r.cooler), (100.0 - 66.68) / (500.0 + 50.0 * 0.6668));
}

#[test]
fn coolant_takes_the_excess() {
    let r = solve(Craft { load_w: 2000.0, sun: false, battery: false, radiator_w: 100.0, pump: false, evaporator_on: false, ..Craft::default() });
    close(r.of(r.load), 1.0);
    close(r.s.net_charge(r.coolant), -(0.8 * CELL_HEAT_W - 100.0));
}
