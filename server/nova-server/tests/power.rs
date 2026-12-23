//! What the event-driven time layer shows at server level, with the core
//! driven directly: a battery and its fuel cell on the VESSEL_POWER topic, a
//! threshold alarm, a year of warp in one frame, and a quickload in the
//! middle of all of it.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::resources::{daylight, Daylight};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::{PowerDeviceKind, TopicKind};

const KSP: u64 = 1;
const UI: u64 = 2;
const POWER: u32 = 1;
const TANKS: u32 = 2;
const CLOCK: u32 = 3;
const VESSELS: u32 = 4;

/// The core with a KSP client and a UI connected, and what the UI holds.
struct Rig {
    core: Core,
    now: f64,
    ut: f64,
    next_command: u32,
    /// The UI's state of the power and tank topics, merged by the protocol's
    /// rules, and every ServerMessage it received.
    power: BTreeMap<u32, tp::PartPower>,
    tanks: BTreeMap<u32, tp::PartTanks>,
    clock: Option<tp::Clock>,
    messages: Vec<tp::ServerMessage>,
    results: Vec<tp::CommandResult>,
    /// What PartUpdates brought by the last `frame`, merged.
    last_frame: Option<cp::PartUpdates>,
    /// PartUpdates since the last `frame`.
    updates: Vec<cp::PartUpdates>,
}

/// What the cryocooler of the fixture's 2000 L hydrogen tank draws
/// (broad-area cooling, about 4 W: `resources.rs`, `cooler_watts`), and
/// what a satellite or a two-stage craft with that tank therefore draws
/// with its 30 W of avionics.
fn cooler() -> f64 {
    2000.0 * 5.0e-6 * 0.07 * 1000.0 * 0.09 / (0.20 * 20.3 / (280.0 - 20.3))
}

fn bus_load() -> f64 {
    30.0 + cooler()
}

/// What that tank boils off with its cooler running, litres per second.
const BOILOFF: f64 = 2000.0 * 5.0e-6 * 0.01;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-power-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Rig {
    /// The server's clock moves only on its ticks (architecture §6): tick
    /// it to `ut`, or the first tick past it. Everything they sent.
    fn tick_to(&mut self, ut: f64) -> Output {
        let mut all = Output::default();
        // A long way at real time is crossed at rails warp, as KSP warping
        // there would have.
        let gap = ut - self.core.ut();
        let warped = gap > 60.0 && self.core.warp_rate() <= 4.0;
        if warped {
            let rate = (gap / 0.02).min(nova_server::core::MAX_WARP);
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            let out = self.feed(Input::Tick);
            all.control.extend(out.control);
            all.close_control.extend(out.close_control);
            all.topics.extend(out.topics);
            all.close_topics.extend(out.close_topics);
            all.realtime.extend(out.realtime);
            if self.core.tick() == tick {
                break;
            }
        }
        if warped {
            let rate = 1.0;
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        all
    }

    fn new(name: &str) -> Rig {
        Rig::with(name, None)
    }

    /// With a catalogue of its own in place of the built-in fixture.
    fn with(name: &str, catalog: Option<nova_server::catalog::Catalog>) -> Rig {
        let config = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        };
        let core = match catalog {
            Some(c) => Core::with_catalog(config, c),
            None => Core::new(config),
        };
        let mut rig = Rig {
            core,
            now: 0.0,
            ut: 0.0,
            next_command: 1,
            power: BTreeMap::new(),
            tanks: BTreeMap::new(),
            clock: None,
            messages: Vec::new(),
            results: Vec::new(),
            last_frame: None,
            updates: Vec::new(),
        };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (conn, message) in &out.topics {
            assert_eq!(*conn, UI);
            self.apply(message);
        }
        for (_, message) in &out.control {
            if let Some(cp::server_to_client::Kind::PartUpdates(f)) = &message.kind {
                self.updates.push(f.clone());
            }
        }
        out
    }

    fn apply(&mut self, message: &tp::ServerMessage) {
        for event in &message.events {
            match &event.kind {
                Some(Ev::Data(d)) => match &d.payload {
                    Some(Payload::Power(p)) => {
                        if !d.delta {
                            self.power.clear();
                        }
                        for r in &p.removed {
                            self.power.remove(r);
                        }
                        for part in &p.parts {
                            self.power.insert(part.part, part.clone());
                        }
                    }
                    Some(Payload::Tanks(t)) => {
                        if !d.delta {
                            self.tanks.clear();
                        }
                        for part in &t.parts {
                            self.tanks.insert(part.part, part.clone());
                        }
                    }
                    Some(Payload::Clock(c)) => self.clock = Some(*c),
                    _ => {}
                },
                Some(Ev::Result(r)) => self.results.push(r.clone()),
                _ => {}
            }
        }
        self.messages.push(message.clone());
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn topic(&mut self, kind: tp::client_message::Kind) -> Output {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
    }

    /// A control command; returns the vessel its result names.
    fn command(&mut self, op: cp::command::Op) -> u32 {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => {
                    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
                    Some(r.vessel)
                }
                _ => None,
            })
            .unwrap_or(0)
    }

    fn ui_command(&mut self, op: tp::command::Op) {
        let result = self.ui_try(op);
        assert_eq!(result.status, tp::CommandStatus::Ok as i32, "{}", result.message);
    }

    fn ui_try(&mut self, op: tp::command::Op) -> tp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let result = self.results.last().expect("a result").clone();
        assert_eq!(result.id, id);
        result
    }

    fn subscribe(&mut self, sub: u32, kind: TopicKind, id: u32) {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
            sub,
            topic: Some(tp::TopicRef { kind: kind as i32, id }),
        }));
    }

    /// The clock to `ut`; what KSP was sent of the parts since the last
    /// is `last_frame`.
    fn frame(&mut self, ut: f64) -> Output {
        self.ut = ut;
        let mut out = self.tick_to(ut);
        // An input with nothing in it: what the core does after any.
        let more = self.feed(Input::Realtime(Default::default()));
        out.control.extend(more.control);
        out.topics.extend(more.topics);
        self.last_frame = Some(common::merge_updates(&std::mem::take(&mut self.updates)));
        out
    }

    /// Frames every `dt` up to `until`; returns the number sent.
    fn run(&mut self, until: f64, dt: f64) -> usize {
        let mut n = 0;
        while self.ut + dt <= until {
            self.frame(self.ut + dt);
            n += 1;
        }
        n
    }

    /// Place `power-sat` on rails in a 100 km orbit, run to UT 10, turn
    /// its cryocooler on, and subscribe the UI to it. Out of flight: it
    /// stays on rails.
    fn satellite(name: &str) -> (Rig, u32, Daylight) {
        let mut rig = Rig::new(name);
        let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
        let place = cp::DevPlace { craft: "power-sat".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true };
        let v = rig.command(cp::command::Op::DevPlace(place));
        rig.frame(10.0);
        let cryo = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "cryoTank").unwrap().id;
        rig.subscribe(POWER, TopicKind::VesselPower, v);
        rig.subscribe(TANKS, TopicKind::VesselTanks, v);
        rig.subscribe(CLOCK, TopicKind::Clock, 0);
        rig.ui_command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 0, stage: 1 }));
        let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let orbit = rig.core.world().vessels[&v].orbit.expect("on rails");
        let d = daylight(&bodies, &orbit, 10.0).expect("a low orbit has a night");
        (rig, v, d)
    }

    fn battery(&self) -> &tp::BatteryCharge {
        self.power.values().find_map(|p| p.battery.as_ref()).expect("a battery")
    }

    fn device(&self, kind: PowerDeviceKind) -> &tp::PowerDevice {
        self.power.values().flat_map(|p| &p.devices).find(|d| d.kind == kind as i32).expect("the device")
    }

    /// The battery's charge at `ut`, as a view computes it.
    fn charge(&self, ut: f64) -> f64 {
        sample(self.battery().charge.as_ref().unwrap(), ut)
    }

    fn hydrogen(&self, ut: f64) -> f64 {
        self.tanks
            .values()
            .flat_map(|p| &p.tanks)
            .filter(|s| s.resource == "Liquid Hydrogen")
            .map(|s| sample(s.amount.as_ref().unwrap(), ut))
            .sum()
    }

    /// The UI's picture is self-consistent: the battery's rate is the sum of
    /// what the devices produce and consume (conservation on the bus).
    #[track_caller]
    fn assert_bus_balances(&self) {
        let devices: f64 = self.power.values().flat_map(|p| &p.devices).map(|d| d.power).sum();
        let rate = self.battery().charge.as_ref().unwrap().rate;
        assert!((devices - rate).abs() < 1e-6, "devices sum to {devices} W, the battery moves at {rate} W: {:?}", self.power);
    }

    fn power_messages(&self, from: usize) -> usize {
        self.messages[from..]
            .iter()
            .filter(|m| m.events.iter().any(|e| matches!(&e.kind, Some(Ev::Data(d)) if d.sub == POWER)))
            .count()
    }
}

/// `v(t) = clamp(value + rate * max(0, t - ut), min, max)`.
fn sample(r: &tp::Ramp, ut: f64) -> f64 {
    let v = r.value + r.rate * (ut - r.ut).max(0.0);
    v.clamp(r.min.unwrap_or(f64::NEG_INFINITY), r.max.unwrap_or(f64::INFINITY))
}

#[test]
fn a_battery_and_its_fuel_cell_on_the_power_topic() {
    let (mut rig, _v, d) = Rig::satellite("cell");
    // The snapshot names every electrical part with what it is.
    let b = rig.battery().clone();
    assert_eq!((b.capacity, b.low, b.low_below, b.ok_above), (18_000.0, false, 1_800.0, 2_700.0));
    assert_eq!(b.charge.unwrap().max, Some(18_000.0));
    let cell = *rig.device(PowerDeviceKind::FuelCell);
    assert_eq!((cell.rated_power, cell.start_below, cell.stop_above), (50.0, 0.2, 0.8));
    assert_eq!(rig.device(PowerDeviceKind::SolarPanel).rated_power, 60.0);
    assert_eq!(rig.device(PowerDeviceKind::Load).rated_power, 30.0);
    rig.assert_bus_balances();

    // Two orbits in 5 s frames, starting from a sunset with a full battery.
    let sunset = d.sunset + d.period;
    rig.run(sunset - 5.0, 5.0);
    assert_eq!(rig.charge(rig.ut), 18_000.0);
    let (hydrogen_before, measured_at) = (rig.hydrogen(rig.ut), rig.ut);
    let from = rig.messages.len();
    let (mut frames, mut lowest, mut starts, mut stops) = (0, f64::INFINITY, Vec::new(), Vec::new());
    let mut was_on = false;
    while rig.ut < sunset + 2.0 * d.period - 10.0 {
        rig.frame(rig.ut + 5.0);
        frames += 1;
        rig.assert_bus_balances();
        lowest = lowest.min(rig.charge(rig.ut));
        let cell = *rig.device(PowerDeviceKind::FuelCell);
        let ramp = rig.battery().charge.unwrap();
        if cell.on && !was_on {
            starts.push(ramp);
            assert_eq!(cell.power, 50.0);
            assert!(!rig.device(PowerDeviceKind::SolarPanel).on, "it starts at night");
        }
        if !cell.on && was_on {
            stops.push(ramp);
            assert_eq!(cell.power, 0.0);
        }
        was_on = cell.on;
    }
    // The controller: on at 20%, off at 80% of the batteries together, once
    // a night (POW-15). The total is not set at the crossing: it is there
    // to the time resolution.
    // The frames carry the instant of the event, which is between two of
    // KSP's frames, not the frame at which the server noticed.
    assert_eq!((starts.len(), stops.len()), (2, 2));
    let night_to_start = 0.8 * 18_000.0 / bus_load();
    for (k, ramp) in starts.iter().enumerate() {
        assert!((ramp.value - 3_600.0).abs() < 1e-6, "{ramp:?}");
        assert!((ramp.rate - (50.0 - bus_load())).abs() < 1e-9, "the cell against the avionics and the cooler: {ramp:?}");
        assert!((ramp.ut - (sunset + k as f64 * d.period + night_to_start)).abs() < 1e-6, "{ramp:?}");
    }
    for ramp in &stops {
        assert!((ramp.value - 14_400.0).abs() < 1e-6, "{ramp:?}");
        assert!((ramp.rate - (60.0 - bus_load())).abs() < 1e-9, "the panel alone, charging: {ramp:?}");
    }
    assert!(lowest >= 3_600.0 - 1e-6 && lowest < 3_600.0 + bus_load() * 5.0, "down to the threshold and no further: {lowest}");
    assert!(!rig.battery().low);

    // Event-driven: seven events an orbit (sunset, the gauge's caution at
    // 30 % (POW-8), cell on, back above 30 %, sunrise, cell off, full), each
    // one message, against hundreds of frames.
    assert!(frames > 700, "{frames}");
    assert_eq!(rig.power_messages(from), 14);
    // The cell burned hydrogen for exactly as long as it ran.
    let ran: f64 = starts.iter().zip(&stops).map(|(a, b)| b.ut - a.ut).sum();
    let burned = hydrogen_before - rig.hydrogen(rig.ut);
    let boiled = BOILOFF * (rig.ut - measured_at);
    assert!(ran > 100.0 && (burned - boiled - 1.25e-5 * ran).abs() < 1e-9, "{burned} L, {boiled} of them boil-off, over {ran} s");
}

#[test]
fn a_battery_alarm_is_raised_at_its_threshold_and_cleared_above_it() {
    // A probe core alone: 18 kJ at 30 W. The alarm level is 10%.
    let mut rig = Rig::new("alarm");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    rig.subscribe(POWER, TopicKind::VesselPower, v);
    rig.subscribe(VESSELS, TopicKind::Vessels, 0);
    assert!(!rig.battery().low);
    let from = rig.messages.len();

    rig.run(419.5, 0.7);
    assert_eq!(rig.power_messages(from), 0, "nothing to say while the battery runs down");
    // POW-8: the gauge's caution at 30 %, on the battery and on the bus.
    rig.run(539.5, 0.7);
    assert_eq!(rig.power_messages(from), 1);
    assert_eq!(rig.battery().gauge, tp::ChargeGauge::Caution as i32);
    assert!((rig.charge(rig.ut) - (18_000.0 - 30.0 * rig.ut)).abs() < 1e-6);

    rig.run(545.0, 0.7);
    let b = rig.battery().clone();
    let ramp = b.charge.unwrap();
    assert!(b.low, "the alarm is raised");
    assert_eq!((ramp.ut, ramp.value, ramp.rate), (540.0, b.low_below, -30.0), "at the threshold, at the instant it was crossed");
    assert_eq!(b.gauge, tp::ChargeGauge::Alert as i32, "and the gauge's alert at 10 %");
    assert_eq!(rig.power_messages(from), 2);

    rig.run(700.0, 0.7);
    let ramp = rig.battery().charge.unwrap();
    assert_eq!((ramp.value, ramp.rate), (0.0, 0.0));
    assert!((ramp.ut - 600.0).abs() < 1e-9);
    let load = *rig.device(PowerDeviceKind::Load);
    assert!(load.on && load.power == 0.0, "wanted, and starved: {load:?}");
    assert!(rig.battery().low);
    assert_eq!(rig.power_messages(from), 3, "the caution, the alarm, then empty");
    rig.assert_bus_balances();

    // Clearing, from a save made by hand: a craft with a generator (10 W
    // to spare) whose battery is at 5% with the alarm up. It clears at 15%.
    let mut world = nova_server::world::World::new("alarm");
    let kinematics = nova_server::world::launch_site(
        &nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies()),
        nova_server::catalog::Catalog::builtin().site("").unwrap(),
        0.0,
        0.0,
    )
    .unwrap();
    let w = world.launch("two-stage", kinematics).unwrap();
    world.scene = nova_server::world::Scene::Flight;
    world.active_vessel = w;
    let battery = world.vessels.get_mut(&w).unwrap().parts[0].battery.as_mut().unwrap();
    battery.level = nova_server::world::Level::constant(0.0, 900.0);
    battery.low = true;
    let path = data_dir("alarm").join("saves").join("low.nvs");
    nova_server::save::write_atomic(&path, &nova_server::save::encode(&world)).unwrap();
    rig.command(cp::command::Op::LoadGame(cp::LoadGame { name: "low".into() }));
    rig.subscribe(POWER, TopicKind::VesselPower, w);
    rig.ut = 0.0;
    let b = rig.battery().clone();
    assert!(b.low && (b.charge.unwrap().rate - (40.0 - bus_load())).abs() < 1e-9, "{b:?}");
    rig.assert_bus_balances();
    let clears = (2_700.0 - 900.0) / (40.0 - bus_load());
    rig.run(clears - 1.0, 1.0);
    assert!(rig.battery().low);
    rig.run(clears + 2.0, 1.0);
    let b = rig.battery().clone();
    let ramp = b.charge.unwrap();
    assert!(!b.low, "cleared");
    assert_eq!(ramp.value, b.ok_above);
    assert!((ramp.ut - clears).abs() < 1e-6);
}

#[test]
fn a_year_of_warp_in_one_frame_is_skipped_in_whole_orbits_and_the_ui_gets_one_coherent_message() {
    let (mut rig, v, d) = Rig::satellite("year");
    rig.run(d.sunset + d.period, 50.0);
    let start = rig.ut;
    let hydrogen_before = rig.hydrogen(start);

    // One Kerbin year on rails, in a single frame.
    let year = 9_203_545.0;
    let orbits = year / d.period;
    // One tick of rails warp at the rate that makes it a year.
    rig.command(cp::command::Op::SetWarp(cp::SetWarp { rate: year / 0.02 }));
    let from = rig.messages.len();
    let wall = std::time::Instant::now();
    let out = rig.tick_to(start + year);
    let elapsed = wall.elapsed();
    eprintln!("a year on rails ({orbits:.0} orbits) in one tick: {elapsed:?}");
    assert!(orbits > 4_000.0);
    assert!(elapsed < std::time::Duration::from_secs(2), "{elapsed:?}");
    let ut = rig.core.ut();
    assert!((ut - (start + year)).abs() < 1e-6, "{ut}");
    // The UI got one message for the whole year: where the clock is, and
    // the final segment of everything that moved.
    assert_eq!(out.topics.len(), 1);
    assert_eq!(rig.messages.len() - from, 1);
    // The UI's clock runs at the warp, from where it was asked for.
    let shown = rig.clock.unwrap();
    assert!(!shown.paused && shown.rate == year / 0.02, "{shown:?}");

    // KSP is told the world is there, and the cryo tank's new mass.
    rig.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 1.0 }));
    rig.frame(ut);
    let frame = rig.last_frame.clone().unwrap();
    assert_eq!(frame.simulated_through_ut, ut);
    assert_eq!(frame.vessels.len(), 1);
    rig.assert_bus_balances();
    let ramp = rig.battery().charge.unwrap();
    assert!(ramp.ut <= ut && ramp.ut > ut - d.period, "anchored in the last orbit: {ramp:?}");
    assert!(ramp.value >= 3_600.0 - 1e-6 && ramp.value <= 18_000.0, "{ramp:?}");
    let now = rig.charge(ut);
    assert!((3_600.0 - 1e-6..=18_000.0).contains(&now), "the battery is where its controller keeps it: {now}");
    // What the UI shows agrees with the day or night it is.
    // (The shadow has gone once round the orbit in the year: the schedule
    // is the one for this UT, not the one the year began with.)
    let orbit = rig.core.world().vessels[&v].orbit.unwrap();
    let lit = daylight(rig.core.bodies(), &orbit, ut).unwrap().lit(ut);
    assert_eq!(rig.device(PowerDeviceKind::SolarPanel).on, lit);
    assert_eq!(rig.core.world().vessels[&v].sunlit, lit);

    // Every orbit burned the same hydrogen: the cell runs from 20% of the
    // battery, through sunrise, to 80%. The year's consumption is that,
    // times the orbits (give or take the one in progress at each end).
    let night = d.sunrise - d.sunset;
    let dark_run = night - 0.8 * 18_000.0 / bus_load();
    let run = dark_run + (0.6 * 18_000.0 - (50.0 - bus_load()) * dark_run) / (110.0 - bus_load());
    // (Less what boiled off in the year, at the hundredth its cooler leaves.)
    let burned = hydrogen_before - rig.hydrogen(ut) - BOILOFF * year;
    assert!((burned / (1.25e-5 * run) - orbits).abs() <= 1.0, "{burned} L over {orbits} orbits at {run} s of cell an orbit");
    assert!(burned < 2000.0 - 1.0, "the tank outlasts the year");

    // The world carries on from there in ordinary frames, in phase: the
    // next nights start the cell at exactly 20%, 480 s after a sunset that
    // is a whole number of orbits after the first one.
    let from = rig.messages.len();
    let end = rig.ut + 3.0 * d.period;
    let (mut was_on, mut starts) = (rig.device(PowerDeviceKind::FuelCell).on, 0);
    while rig.ut < end {
        rig.frame(rig.ut + 20.0);
        rig.assert_bus_balances();
        let on = rig.device(PowerDeviceKind::FuelCell).on;
        if on && !was_on {
            let ramp = rig.battery().charge.unwrap();
            assert!((ramp.value - 3_600.0).abs() < 1e-6, "{ramp:?}");
            assert!((ramp.rate - (50.0 - bus_load())).abs() < 1e-9);
            let phase = (ramp.ut - (d.sunset + 0.8 * 18_000.0 / bus_load())).rem_euclid(d.period);
            assert!(phase.min(d.period - phase) < 1e-4, "{phase}");
            starts += 1;
        }
        was_on = on;
    }
    assert!(starts >= 2, "{starts}");
    assert!(rig.power_messages(from) >= 12, "three more orbits of events");
}

#[test]
fn a_quickload_mid_cycle_puts_the_ui_and_the_simulation_back_exactly() {
    let (mut rig, v, d) = Rig::satellite("quickload");
    // Save in the middle of a night, with the cell running.
    let save_at = d.sunset + d.period + 0.8 * 18_000.0 / bus_load() + 40.0;
    rig.run(save_at, 10.0);
    assert!(rig.device(PowerDeviceKind::FuelCell).on);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let save_ut = rig.ut;
    let saved_power = rig.power.clone();
    let saved_tanks = rig.tanks.clone();
    let saved_world = rig.core.world().clone();

    // Fly on for three orbits, recording what the UI is shown at each frame.
    let record = |rig: &mut Rig| -> Vec<(f64, f64, bool, bool)> {
        let mut seen = Vec::new();
        let end = rig.ut + 3.0 * d.period;
        while rig.ut < end {
            rig.frame(rig.ut + 30.0);
            seen.push((rig.charge(rig.ut), rig.hydrogen(rig.ut), rig.device(PowerDeviceKind::FuelCell).on, rig.battery().low));
        }
        seen
    };
    let first = record(&mut rig);
    let first_world = rig.core.world().clone();
    assert!(first.iter().any(|s| s.2) && first.iter().any(|s| !s.2), "the cell cycled");

    // Quickload: one message puts the UI back on the saved segments, to
    // the bit, including the controller's state.
    let epoch = rig.core.epoch();
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(rig.core.epoch(), epoch + 1);
    assert_eq!(rig.power, saved_power);
    assert_eq!(rig.tanks, saved_tanks);
    assert!(rig.device(PowerDeviceKind::FuelCell).on);
    let mut expect = saved_world.clone();
    expect.vessels.get_mut(&v).unwrap().revision = 1;
    expect.vessels = frame_state_aside(&expect.vessels);
    let mut world = rig.core.world().clone();
    world.vessels = frame_state_aside(&world.vessels);
    assert_eq!(world, expect);

    // And from there it replays identically: same values at the same UTs,
    // and the same world at the end.
    rig.ut = save_ut;
    let second = record(&mut rig);
    assert_eq!(first, second);
    let mut expect = first_world;
    expect.vessels.get_mut(&v).unwrap().revision = 1;
    expect.vessels = frame_state_aside(&expect.vessels);
    let mut world = rig.core.world().clone();
    world.vessels = frame_state_aside(&world.vessels);
    assert_eq!(world, expect);
}

/// The definitions Nova ships, every part taken on trust (no KSP).
fn shipped() -> nova_server::catalog::Catalog {
    nova_server::catalog::Catalog::from_dirs(None, &[PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")])
}

#[test]
fn panels_unfold_and_fold_on_the_uis_command_and_a_test_load_switches_pow12_pow21_pow27() {
    // An OKTO with a retractable SP-W 3x2 and an OX-4L that does not
    // retract, in sunlight, from a save made by hand on the shipped parts.
    let catalog = shipped();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let sun = nova_server::trajectory::sun_direction(&bodies, 1, 0.0).unwrap();
    let mut world = nova_server::world::World::new("panels");
    let part = |name: &str, parent: Option<usize>| nova_server::catalog::CraftPart {
        part: name.into(),
        parent,
        stage: None,
        feeds: vec![],
        placement: Default::default(),
        tanks: None,
        antenna_relay: false, legs_extended: false,
        shape: Default::default(),
        seat_titles: Vec::new(), source: (0, 0),
    };
    let craft = nova_server::catalog::CraftDef {
        name: "panels".into(),
        title: "panels".into(),
        parts: vec![part("probeCoreOcto.v2", None), part("solarPanels1", Some(0)), part("solarPanels4", Some(0))],
        root_height: 0.0,
    };
    let kinematics = nova_server::world::Kinematics {
        body: 1,
        position: [sun[0] * 700_000.0, sun[1] * 700_000.0, sun[2] * 700_000.0],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: nova_server::world::Situation::Orbiting,
    };
    let v = world.launch_craft(&catalog, &craft, kinematics).unwrap();
    world.scene = nova_server::world::Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with("panels", Some(catalog));
    let path = std::env::temp_dir().join(format!("nova-power-test-{}-panels", std::process::id())).join("saves").join("panels.nvs");
    nova_server::save::write_atomic(&path, &nova_server::save::encode(&world)).unwrap();
    // KSP's word on the panels (ReportPartGeometry): each turns about its
    // part's +Y; the SP-W takes 4 s to unfold, the OX-4L 6 s.
    let geometry = |name: &str, seconds: f64| cp::PartGeometry {
        name: name.into(),
        sun_axis: Some(cp::Vec3d { x: 0.0, y: 1.0, z: 0.0 }),
        deploy_seconds: seconds,
        ..Default::default()
    };
    rig.command(cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry {
        parts: vec![geometry("solarPanels1", 4.0), geometry("solarPanels4", 6.0)],
        meshes: vec![],
    }));
    rig.command(cp::command::Op::LoadGame(cp::LoadGame { name: "panels".into() }));
    rig.subscribe(POWER, TopicKind::VesselPower, v);
    rig.ut = 0.0;
    let ids: Vec<u32> = rig.core.world().vessels[&v].parts.iter().map(|p| p.id).collect();
    let (okto, spw, ox4) = (ids[0], ids[1], ids[2]);
    let panel = |rig: &Rig, id: u32| *rig.power[&id].devices.iter().find(|d| d.kind == PowerDeviceKind::SolarPanel as i32).unwrap();
    let state = |rig: &Rig, id: u32| panel(rig, id).deploy.unwrap().state;
    // A fresh flight starts with every panel folded: nothing to give.
    assert_eq!(state(&rig, spw), tp::DeployState::Folded as i32);
    assert_eq!((panel(&rig, spw).available_power, panel(&rig, spw).power), (0.0, 0.0));
    assert!(panel(&rig, spw).deploy.unwrap().retractable && !panel(&rig, ox4).deploy.unwrap().retractable);
    let battery = rig.battery().charge.unwrap();
    assert!((battery.rate + 5.0).abs() < 1e-9, "the avionics alone: {battery:?}");

    // Extend both (the solar group's Extend all).
    rig.frame(1.0);
    rig.ui_command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![spw, ox4], extended: true }));
    let d = panel(&rig, spw).deploy.unwrap();
    assert_eq!(d.state, tp::DeployState::Extending as i32);
    let ramp = d.position.unwrap();
    assert_eq!((ramp.ut, ramp.value, ramp.rate), (1.0, 0.0, 0.25));
    // KSP is told where to pose the animation.
    let out = rig.frame(2.0);
    let _ = out;
    let frame = rig.last_frame.clone().unwrap();
    let posed = frame.vessels.iter().flat_map(|vo| &vo.parts).find(|p| p.part == spw).and_then(|p| p.deploy.clone());
    assert_eq!(posed.map(|r| (r.ut, r.value, r.rate)), Some((1.0, 0.0, 0.25)));
    assert_eq!(panel(&rig, spw).power, 0.0, "nothing while it unfolds");
    // The SP-W is out at t=5; the battery is full, so both panels are
    // turned down to what the avionics take, and each could give its
    // rating (alone along its axis, a tracking panel faces the sun).
    rig.run(8.0, 1.0);
    assert_eq!(state(&rig, spw), tp::DeployState::Extended as i32);
    assert_eq!(state(&rig, ox4), tp::DeployState::Extended as i32);
    let (a, b) = (panel(&rig, spw), panel(&rig, ox4));
    assert!(a.available_power > 149.0 && b.available_power > 229.0, "{a:?} {b:?}");
    assert!((a.power + b.power - 5.0).abs() < 1e-6, "{a:?} {b:?}");
    rig.assert_bus_balances();

    // The OX-4L cannot be retracted; asking changes nothing.
    let refused = rig.ui_try(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![spw, ox4], extended: false }));
    assert_eq!(refused.status, tp::CommandStatus::Refused as i32, "{}", refused.message);
    assert_eq!(state(&rig, spw), tp::DeployState::Extended as i32);
    // The SP-W can; it goes on making power until it is folded (t=12).
    rig.ui_command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![spw], extended: false }));
    assert_eq!(state(&rig, spw), tp::DeployState::Retracting as i32);
    assert!(panel(&rig, spw).available_power > 149.0);
    rig.run(13.0, 1.0);
    assert_eq!(state(&rig, spw), tp::DeployState::Folded as i32);
    assert_eq!(panel(&rig, spw).available_power, 0.0);

    // The test load: 1000 W against the OX-4L's 230 and the battery.
    let load = |rig: &Rig| *rig.power[&okto].devices.iter().find(|d| d.kind == PowerDeviceKind::TestLoad as i32).unwrap();
    assert!(!load(&rig).on && load(&rig).power == 0.0);
    rig.ui_command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: okto, on: true }));
    rig.frame(14.0);
    // The battery gives at most its 100 W (POW-4): 330 W in all, for the
    // avionics' 5 W first and the test load the rest (POW-18).
    let ramp = rig.battery().charge.unwrap();
    assert!((ramp.rate + 100.0).abs() < 1e-6, "{ramp:?}");
    // (The panel gives its rating to the sampling of the sun's directions.)
    assert!(load(&rig).on && (load(&rig).power + 325.0).abs() < 0.01, "{:?}", load(&rig));
    rig.assert_bus_balances();
    rig.ui_command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: okto, on: false }));
    assert!(!load(&rig).on);
}

/// The fixture catalogue with a command pod whose avionics draw 30 W from
/// its own 18 kJ battery (one Flight Controls seat), and a part with the
/// same avionics and no command at all.
fn control_catalog() -> nova_server::catalog::Catalog {
    use nova_server::catalog::{Console, CraftDef, CraftPart, PartDef, SeatDef};
    let mut c = nova_server::catalog::Catalog::builtin().clone();
    let part = |name: &str, command: bool, seats: Vec<SeatDef>| PartDef {
        name: name.into(),
        title: name.into(),
        dry_mass: 100.0,
        command,
        seats,
        load_watts: 30.0,
        battery: Some(18_000.0),
        ..Default::default()
    };
    c.insert_part_for_test(std::sync::Arc::new(part("avPod", true, vec![SeatDef { console: Some(Console::Flight), ..Default::default() }])));
    c.insert_part_for_test(std::sync::Arc::new(part("avPlain", false, vec![])));
    for (craft, p) in [("av-pod", "avPod"), ("av-plain", "avPlain")] {
        c.insert_craft_for_test(CraftDef {
            name: craft.into(),
            title: craft.into(),
            root_height: 0.0,
            parts: vec![CraftPart {
                part: p.into(),
                parent: None,
                stage: None,
                feeds: vec![],
                placement: Default::default(),
                tanks: None,
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(),
                source: (0, 0),
            }],
        });
    }
    c
}

impl Rig {
    /// The vessel's battery charge, from the world.
    fn charge_of(&self, vessel: u32) -> f64 {
        let ut = self.ut;
        self.core.world().vessels[&vessel].parts.iter().filter_map(|p| Some(p.battery.as_ref()?.level.at(ut, p.def()?.battery?))).sum()
    }

    /// Whether the vessel is in control (CTL-1), from the world itself.
    fn in_control(&self, vessel: u32) -> bool {
        let world = self.core.world();
        world.vessels[&vessel].in_control(&world.roster)
    }
}

#[test]
fn ctl_1_pow_20_a_vessel_is_in_control_while_a_command_part_has_its_avionics_powered() {
    // A probe core alone: 18 kJ at 30 W, flat at UT 600.
    let mut rig = Rig::new("in-control-core");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    rig.frame(0.7);
    assert!(rig.in_control(v), "powered at launch");
    rig.run(590.0, 0.7);
    assert!(rig.in_control(v), "still powered with charge left");
    rig.run(610.0, 0.7);
    assert_eq!(rig.charge_of(v), 0.0);
    assert!(!rig.in_control(v), "the battery is flat: out of control (POW-20)");
}

#[test]
fn ctl_1_a_crewed_pod_needs_a_pilot_at_its_flight_controls_and_a_vessel_with_no_command_part_is_never_in_control() {
    use nova_server::world::Trait;
    let mut rig = Rig::with("in-control-pod", Some(control_catalog()));
    let roster = rig.core.world().roster.clone();
    let pilot = roster.iter().find(|k| k.r#trait == Trait::Pilot).expect("a pilot").name.clone();
    let other = roster.iter().find(|k| k.r#trait != Trait::Pilot).expect("someone who is not one").name.clone();
    let launch = |rig: &mut Rig, craft: &str, kerbal: Option<&str>| {
        let crew = kerbal.map(|k| cp::LaunchSeatPick { slot: 0, part: 1, seat: 0, kerbal: k.into() }).into_iter().collect();
        rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: String::new(), crew }))
    };

    let v = launch(&mut rig, "av-pod", Some(&pilot));
    rig.frame(0.7);
    assert!(rig.in_control(v), "a pilot at Flight Controls, powered");

    let mut rig = Rig::with("in-control-pod-2", Some(control_catalog()));
    let v = launch(&mut rig, "av-pod", Some(&other));
    rig.frame(0.7);
    let part = &rig.core.world().vessels[&v].parts[0];
    assert!(part.devices.load >= 1.0 - 1e-9, "its avionics are fully powered");
    assert!(!rig.in_control(v), "powered, but nobody who can fly sits at its Flight Controls (CMD-10)");

    let mut rig = Rig::with("in-control-plain", Some(control_catalog()));
    let v = launch(&mut rig, "av-plain", None);
    rig.frame(0.7);
    assert!(rig.core.world().vessels[&v].parts[0].devices.load >= 1.0 - 1e-9);
    assert!(!rig.in_control(v), "powered avionics on a part that cannot command: never in control");
}

/// The vessels with what attitude control works out frame by frame set
/// aside ([`nova_server::world::Vessel::without_frame_state`]).
fn frame_state_aside(vessels: &std::collections::BTreeMap<u32, nova_server::world::Vessel>) -> std::collections::BTreeMap<u32, nova_server::world::Vessel> {
    vessels.iter().map(|(id, v)| (*id, v.without_frame_state())).collect()
}

#[test]
fn pow_10_a_flown_vessels_panel_follows_its_distance_from_the_sun() {
    // Round the Sun at twice Kerbin's distance, held by the server's
    // physics: no rails say how the distance changes.
    let kerbin = 13_599_840_256.0;
    let mut rig = Rig::new("sun-distance");
    let orbit = cp::Orbit { body: 0, semi_major_axis: 2.0 * kerbin, ..Default::default() };
    let place = cp::DevPlace { craft: "power-sat".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true };
    let v = rig.command(cp::command::Op::DevPlace(place));
    rig.subscribe(POWER, TopicKind::VesselPower, v);
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    rig.frame(0.1);
    assert!(!rig.core.world().vessels[&v].on_rails(), "in the server's physics");
    let available = |rig: &Rig| rig.device(PowerDeviceKind::SolarPanel).available_power;
    assert!((available(&rig) / 15.0 - 1.0).abs() < 0.01, "a quarter of 60 W: {}", available(&rig));

    let k = rig.core.world().vessels[&v].kinematics;
    let v3 = |a: [f64; 3], s: f64| Some(cp::Vec3d { x: a[0] * s, y: a[1] * s, z: a[2] * s });
    rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel: v,
        position: v3(k.position, 0.5),
        velocity: v3(k.velocity, 1.0),
        translation_only: true,
        ..Default::default()
    }));
    // Looked at once a second of the server's clock, which here goes a
    // millisecond an input.
    let until = rig.ut + 1_100.0 * 0.02;
    rig.frame(until);
    assert_eq!(available(&rig), 60.0, "its rating at Kerbin's distance");
    assert!(rig.device(PowerDeviceKind::SolarPanel).on);
    rig.assert_bus_balances();
}

/// THERM-2, THERM-4: the air about a vessel is known before anything on it
/// is solved, whatever brought it there, and is a function of where it is
/// alone: the same after a quickload as in the run that went on.
#[test]
fn therm_2_the_air_about_a_vessel_is_known_before_its_first_solve() {
    let mut rig = Rig::new("ambient");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() }));
    let ambient = |rig: &Rig, v: u32| rig.core.world().vessels[&v].ambient_atm;
    assert_eq!(ambient(&rig, v), 1.0, "on the pad, before a tick has passed");

    // Up in thinner air, and out of it.
    let k = rig.core.world().vessels[&v].kinematics;
    let r = k.position.iter().map(|x| x * x).sum::<f64>().sqrt();
    let v3 = |a: [f64; 3], s: f64| Some(cp::Vec3d { x: a[0] * s, y: a[1] * s, z: a[2] * s });
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    rig.frame(0.1);
    let lift = |rig: &mut Rig, height: f64| {
        rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
            vessel: v,
            position: v3(k.position, (600_000.0 + height) / r),
            velocity: v3([0.0; 3], 0.0),
            translation_only: true,
            ..Default::default()
        }));
        rig.frame(rig.ut + 0.1);
        ambient(rig, v)
    };
    let thin = lift(&mut rig, 5_000.0);
    assert!(thin > 0.3 && thin < 0.6, "{thin} atm at 5 km");
    assert!((thin * 20.0 - (thin * 20.0).round()).abs() < 1e-9, "in twentieths: {thin}");

    // Saved and loaded there.
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let devices = |rig: &Rig| rig.core.world().vessels[&v].parts.iter().map(|p| p.devices).collect::<Vec<_>>();
    let (saved, at_save) = (devices(&rig), ambient(&rig, v));
    assert_eq!(lift(&mut rig, 80_000.0), 0.0, "above the air");
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(ambient(&rig, v), at_save);
    assert_eq!(devices(&rig), saved);
}

/// THERM-6: a radiator's rating as it is told is what it could reject where
/// the vessel is, by day and by night, also while it rejects the same few
/// watts throughout.
#[test]
fn therm_6_a_radiators_rating_is_told_as_the_sun_comes_and_goes() {
    // KSP's word on the panel and on the cryo tank's radiator: both face +X.
    let mut c = nova_server::catalog::Catalog::builtin().clone();
    let v3 = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let loaded: Vec<cp::LoadedPart> = c
        .parts()
        .map(|p| cp::LoadedPart {
            name: p.name.clone(),
            attach_nodes: p.attach_nodes.iter().map(common::node_to_proto).collect(),
            surface_node: Some(cp::AttachNode { id: "srfAttach".into(), kind: cp::NodeKind::Surface as i32, position: v3(0.0, 0.0, 0.0), orientation: v3(1.0, 0.0, 0.0), size: 1 }),
            bounds: (p.name == "cryoTank").then(|| cp::Bounds { min: v3(0.0, -1.0, -1.0), max: v3(0.5, 1.0, 1.0) }),
            ..Default::default()
        })
        .collect();
    c.accept_report(&loaded, &[], &Default::default()).unwrap();
    assert!(c.set_solar_geometry("solarPanel", [1.0, 0.0, 0.0], 0.0));

    let mut rig = Rig::with("radiator-rating", Some(c));
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let place = cp::DevPlace { craft: "power-sat".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true };
    let v = rig.command(cp::command::Op::DevPlace(place));
    rig.frame(10.0);
    rig.subscribe(9, TopicKind::VesselThermal, v);
    let vessel = &rig.core.world().vessels[&v];
    let cryo = vessel.parts.iter().find(|p| p.name == "cryoTank").unwrap().id;
    let other = vessel.parts.iter().find(|p| p.name == "radiator").unwrap().id;
    let share = nova_server::thermal::layout(vessel, 1.0).radiator(cryo);
    assert!(share < 0.7, "the sun is on it: {share}");

    let mut seen = (false, false);
    for k in 1..=40 {
        rig.frame(10.0 + 50.0 * k as f64);
        let told = rig
            .messages
            .iter()
            .flat_map(|m| &m.events)
            .filter_map(|e| match &e.kind {
                Some(Ev::Data(d)) => match &d.payload {
                    Some(Payload::Thermal(t)) => Some(t.clone()),
                    _ => None,
                },
                _ => None,
            })
            .next_back()
            .expect("the thermal topic");
        let lit = rig.core.world().vessels[&v].sunlit;
        let rating = if lit { 50.0 * share } else { 50.0 };
        let of = |part: u32| told.radiators.iter().find(|r| r.part == part).unwrap().capacity;
        assert!((of(cryo) - rating).abs() < 1e-9, "lit {lit}: {told:?}");
        // The radiator nobody has said the facing of loses nothing to the
        // sun, and the vessel's figure is the two together.
        assert_eq!(of(other), 500.0, "lit {lit}: {told:?}");
        assert!((told.capacity - (of(cryo) + of(other))).abs() < 1e-9, "lit {lit}: {told:?}");
        assert!(told.rejecting <= told.capacity);
        seen = (seen.0 | lit, seen.1 | !lit);
    }
    assert_eq!(seen, (true, true));
}

/// The last VESSEL_THERMAL frame sent.
fn heat_told(rig: &Rig) -> tp::VesselThermal {
    rig.messages
        .iter()
        .flat_map(|m| &m.events)
        .filter_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(Payload::Thermal(t)) => Some(t.clone()),
                _ => None,
            },
            _ => None,
        })
        .next_back()
        .expect("the thermal topic")
}

/// THERM-3: a folding radiator takes the length of its animation, as KSP
/// measured it, to extend and to retract; it rejects nothing until it is out
/// and goes on until it has folded, and KSP is told where to pose it.
#[test]
fn therm_3_a_folding_radiator_takes_as_long_as_its_animation() {
    const SECONDS: f64 = 5.0;
    let mut c = nova_server::catalog::Catalog::builtin().clone();
    let mut folding = nova_server::catalog::PartDef::clone(c.part("radiator").unwrap());
    let r = folding.radiator.as_mut().unwrap();
    r.faces = nova_server::thermal::Faces::EdgeOn;
    r.deploy = Some(nova_server::catalog::DeployDef { animation: "Deploy".into(), retractable: true, seconds: None });
    c.insert_part_for_test(std::sync::Arc::new(folding));
    let mut rig = Rig::with("radiator-unfolds", Some(c));
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "power-sat".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
    // KSP's word comes while the vessel flies: it is for its parts too.
    rig.command(cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry {
        parts: vec![cp::PartGeometry { name: "radiator".into(), deploy_seconds: SECONDS, ..Default::default() }],
        meshes: vec![],
    }));
    rig.frame(10.0);
    rig.subscribe(9, TopicKind::VesselThermal, v);
    let part = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "radiator").unwrap().id;
    let served = |rig: &Rig| *heat_told(rig).radiators.iter().find(|r| r.part == part).unwrap();
    assert_eq!(served(&rig).deploy.unwrap().state(), tp::DeployState::Folded);
    // What the vessel could reject beyond its other radiator's.
    let own = |rig: &Rig| {
        let told = heat_told(rig);
        told.capacity - told.radiators.iter().filter(|r| r.part != part).map(|r| r.capacity).sum::<f64>()
    };
    assert!(!served(&rig).out && own(&rig).abs() < 1e-9, "folded, it rejects nothing");

    for (extended, moving, done) in [(true, tp::DeployState::Extending, tp::DeployState::Extended), (false, tp::DeployState::Retracting, tp::DeployState::Folded)] {
        let from = rig.ut;
        rig.ui_command(tp::command::Op::SetRadiatorDeployed(tp::SetRadiatorDeployed { parts: vec![part], extended }));
        let r = served(&rig);
        let deploy = r.deploy.unwrap();
        let ramp = deploy.position.unwrap();
        assert_eq!((deploy.state(), ramp.ut), (moving, from));
        assert!((ramp.rate.abs() * SECONDS - 1.0).abs() < 1e-12, "{ramp:?}");
        assert_eq!(r.out, !extended, "it rejects until it has folded, and not before it is out");
        rig.frame(from + 1.0);
        let posed = rig.last_frame.clone().unwrap().vessels.iter().flat_map(|vo| &vo.parts).find(|p| p.part == part).and_then(|p| p.deploy);
        assert_eq!(posed.map(|r| (r.ut, r.rate)), Some((from, ramp.rate)), "KSP poses it from the same ramp");
        rig.frame(from + SECONDS - 0.1);
        assert_eq!(served(&rig).deploy.unwrap().state(), moving);
        rig.frame(from + SECONDS + 0.1);
        let r = served(&rig);
        assert_eq!((r.deploy.unwrap().state(), r.out), (done, extended));
        assert!((own(&rig) - if extended { r.capacity } else { 0.0 }).abs() < 1e-9 && r.capacity > 0.0, "{:?}", heat_told(&rig));
    }
}

/// THERM-6: the last frame sent is true now, however long ago it was sent.
/// Its coolant is the server's own at the server's UT, and its totals
/// balance: heat made is rejected, evaporated or taken in by the coolant.
#[track_caller]
fn assert_heat_told(rig: &Rig, v: u32) -> tp::VesselThermal {
    let told = heat_told(rig);
    let ut = rig.core.ut();
    let own = rig.core.world().vessels[&v].coolant;
    let mut taken_in = 0.0;
    match (&told.coolant, own) {
        (Some(c), Some(own)) => {
            let cold = c.cold.as_ref().unwrap();
            assert_eq!((c.litres, c.capacity), (own.litres, own.capacity_j), "at {ut}");
            assert!((sample(cold, ut) - own.cold.at(ut, own.capacity_j)).abs() < 1e-6 * own.capacity_j, "at {ut}: {told:?}, not {own:?}");
            taken_in = -cold.rate;
        }
        (None, None) => {}
        other => panic!("at {ut}: {other:?}"),
    }
    let evaporated: f64 = told.evaporators.iter().map(|e| e.cooling).sum();
    assert!((told.made - (told.rejecting + evaporated + taken_in)).abs() < 1e-6 * told.made.max(evaporated).max(1.0), "at {ut}: {told:?}");
    let sources: f64 = told.fuel_cells.iter().map(|c| c.heat).chain(told.rtgs.iter().map(|r| r.outlet)).chain(told.coolers.iter().map(|c| c.heat)).sum();
    assert!((told.made - sources).abs() < 1e-9, "at {ut}: {told:?}");
    told
}

/// `craft` alone in a low orbit, its heat watched.
fn hot_craft(name: &str, catalog: Option<nova_server::catalog::Catalog>, craft: &str) -> (Rig, u32) {
    let mut rig = Rig::with(name, catalog);
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let place = cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true };
    let v = rig.command(cp::command::Op::DevPlace(place));
    rig.frame(1.0);
    rig.subscribe(9, TopicKind::VesselThermal, v);
    (rig, v)
}

#[test]
fn therm_6_the_coolant_as_it_was_told_is_the_servers_own_while_it_warms_and_as_ammonia_boils() {
    let (mut rig, v) = hot_craft("coolant-told", None, "hot-sat");
    let first = assert_heat_told(&rig, v);
    let evaporator = first.evaporators[0];
    assert!(!evaporator.on && evaporator.cooling == 0.0 && evaporator.litres_per_s == 0.0 && evaporator.rated > 0.0, "{evaporator:?}");
    // The RTGs' heat warms it at one rate: nothing more to tell.
    let frames = rig.messages.len();
    for k in 1..=10 {
        rig.frame(1.0 + 5000.0 * k as f64);
        assert_heat_told(&rig, v);
    }
    assert!(rig.messages.len() - frames <= 2, "a constant rate needs no frames");
    let warm = |t: &tp::VesselThermal, ut: f64| 1.0 - sample(t.coolant.as_ref().unwrap().cold.as_ref().unwrap(), ut) / t.coolant.as_ref().unwrap().capacity;
    let hot = warm(&heat_told(&rig), rig.core.ut());
    assert!(hot > 0.5, "{hot}");

    // Boiling cools it, and each step of the capacity is told with a ramp
    // of its own, as warm as the last one left it.
    rig.ui_command(tp::command::Op::SetEvaporator(tp::SetEvaporator { parts: vec![evaporator.part], on: true }));
    let start = rig.core.ut();
    let mut last = assert_heat_told(&rig, v);
    assert!(last.evaporators[0].on && last.evaporators[0].cooling == evaporator.rated);
    let evaporation = nova_server::catalog::Catalog::builtin().resource("Ammonia").unwrap().coolant.unwrap().evaporation_j_per_l;
    assert!((last.evaporators[0].litres_per_s * evaporation - evaporator.rated).abs() < 1e-6);
    let mut steps = 0;
    for k in 1..=100 {
        rig.frame(start + 2.0 * k as f64);
        let told = assert_heat_told(&rig, v);
        let (a, b) = (last.coolant.as_ref().unwrap(), told.coolant.as_ref().unwrap());
        if a.capacity != b.capacity {
            steps += 1;
            let at = b.cold.as_ref().unwrap().ut;
            assert!(b.capacity < a.capacity && (warm(&last, at) - warm(&told, at)).abs() < 1e-6, "no jump at a step: {a:?}, {b:?}");
        }
        last = told;
    }
    assert!(steps >= 3, "{steps} steps");
    assert!(warm(&last, rig.core.ut()) < hot - 0.2);
}

/// The relay with no panel and no radiator but its cryogenic tank's, so that
/// its cell runs and makes more heat than is rejected; `ammonia` litres.
fn cell_sat(name: &str, ammonia: f64) -> (Rig, u32) {
    use nova_server::catalog::{Catalog, CraftPart, TankDef, TIER_MLI};
    let mut c = Catalog::builtin().clone();
    let mut craft = nova_server::catalog::CraftDef::clone(c.craft("power-sat").unwrap());
    craft.name = "cell-sat".into();
    craft.parts.retain(|p| p.part != "solarPanel" && p.part != "radiator");
    for p in &mut craft.parts {
        p.parent = match p.part.as_str() {
            "probeCore" => None,
            "fuelCell" => Some(1),
            _ => Some(0),
        };
    }
    if ammonia > 0.0 {
        craft.parts.push(CraftPart {
            part: "serviceTank".into(),
            parent: Some(0),
            tanks: Some(vec![TankDef::full("Ammonia".to_string(), ammonia, TIER_MLI)]),
            ..craft.parts[1].clone()
        });
    }
    c.insert_craft_for_test(craft);
    hot_craft(name, Some(c), "cell-sat")
}

#[test]
fn therm_6_heat_made_counts_the_fuel_cells() {
    let (mut rig, v) = cell_sat("cell-heat", 100.0);
    assert!(assert_heat_told(&rig, v).fuel_cells[0].heat == 0.0, "it launches with its batteries full");
    let mut running = 0;
    for k in 1..=60 {
        rig.frame(1.0 + 1000.0 * k as f64);
        let told = assert_heat_told(&rig, v);
        if told.fuel_cells[0].heat > 0.0 {
            running += 1;
            assert!(told.made > told.rejecting && told.coolant.unwrap().cold.unwrap().rate < 0.0, "the rest warms the coolant");
        }
    }
    assert!(running > 0, "the cell never ran");
}

#[test]
fn therm_6_a_cell_held_back_by_heat_is_told_so_on_both_topics_and_only_when_it_changes() {
    let (mut rig, v) = cell_sat("cell-held", 0.0);
    rig.subscribe(10, TopicKind::VesselPower, v);
    let held = |rig: &Rig| {
        let (heat, cell) = (assert_heat_told(rig, v).fuel_cells[0], *rig.device(PowerDeviceKind::FuelCell));
        assert_eq!(cell.held_back, heat.held_back, "{cell:?}, {heat:?}");
        assert!(!cell.held_back || (cell.on && cell.power < cell.rated_power), "{cell:?}");
        (cell.held_back, cell.on)
    };
    assert_eq!(held(&rig), (false, false), "it launches with its batteries full");
    let until = |rig: &mut Rig, state: (bool, bool)| {
        let from = rig.core.ut();
        for k in 1..=200 {
            rig.frame(from + 200.0 * k as f64);
            if held(rig) == state {
                return;
            }
        }
        panic!("never {state:?}");
    };
    until(&mut rig, (true, true));
    // Nothing changes, and nothing is told, however many ticks go by.
    let (frames, from) = (rig.messages.len(), rig.core.ut());
    for k in 1..=100 {
        rig.frame(from + 0.02 * k as f64);
    }
    assert!(rig.messages.len() - frames <= 2, "{} messages", rig.messages.len() - frames);
    // With what it can give it fills the batteries in the end, and is off.
    until(&mut rig, (false, false));
}
