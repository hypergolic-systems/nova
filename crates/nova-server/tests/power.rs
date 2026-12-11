//! What the event-driven time layer shows at server level, with the core
//! driven directly: a battery and its fuel cell on the VESSEL_POWER topic, a
//! threshold alarm, a year of warp in one frame, and a quickload in the
//! middle of all of it.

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
    seq: u64,
    ut: f64,
    next_command: u32,
    /// The UI's state of the power and tank topics, merged by the protocol's
    /// rules, and every ServerMessage it received.
    power: BTreeMap<u32, tp::PartPower>,
    tanks: BTreeMap<u32, tp::PartTanks>,
    clock: Option<tp::Clock>,
    messages: Vec<tp::ServerMessage>,
    results: Vec<tp::CommandResult>,
    last_frame: Option<cp::FrameOutput>,
}

/// What the cryocooler of the fixture's 2000 L hydrogen slice draws
/// (broad-area cooling, about 4 W: `resources.rs`, `cooler_watts`), and
/// what a satellite or a two-stage craft with that tank therefore draws
/// with its 30 W of avionics.
fn cooler() -> f64 {
    2000.0 * 5.0e-6 * 0.07 * 1000.0 * 0.09 / (0.20 * 20.3 / (280.0 - 20.3))
}

fn bus_load() -> f64 {
    30.0 + cooler()
}

/// What that slice boils off with its cooler running, litres per second.
const BOILOFF: f64 = 2000.0 * 5.0e-6 * 0.01;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-power-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Rig {
    fn new(name: &str) -> Rig {
        let core = Core::new(Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        });
        let mut rig = Rig {
            core,
            now: 0.0,
            seq: 0,
            ut: 0.0,
            next_command: 1,
            power: BTreeMap::new(),
            tanks: BTreeMap::new(),
            clock: None,
            messages: Vec::new(),
            results: Vec::new(),
            last_frame: None,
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
            if let Some(cp::server_to_client::Kind::Frame(f)) = &message.kind {
                self.last_frame = Some(f.clone());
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
        let id = self.next_command;
        self.next_command += 1;
        self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let result = self.results.last().expect("a result");
        assert_eq!((result.id, result.status), (id, tp::CommandStatus::Ok as i32), "{}", result.message);
    }

    fn subscribe(&mut self, sub: u32, kind: TopicKind, id: u32) {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
            sub,
            topic: Some(tp::TopicRef { kind: kind as i32, id }),
        }));
    }

    /// One frame from KSP at `ut`, with events.
    fn frame_with(&mut self, ut: f64, events: Vec<cp::event::Kind>, snapshots: Vec<cp::Snapshot>) -> Output {
        self.seq += 1;
        self.ut = ut;
        let out = self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            ut,
            warp_rate: 1.0,
            events: events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect(),
            snapshots,
            ..Default::default()
        }));
        let frame = self.last_frame.as_ref().expect("a FrameOutput");
        assert!(!frame.stale);
        for r in &frame.event_results {
            assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        }
        out
    }

    fn frame(&mut self, ut: f64) -> Output {
        self.frame_with(ut, vec![], vec![])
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

    /// Launch `power-sat`, put it on rails in a 100 km orbit at UT 10 with
    /// its cryocooler on, and subscribe the UI to it.
    fn satellite(name: &str) -> (Rig, u32, Daylight) {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "power-sat".into(), ..Default::default() }));
        let r = 700_000.0;
        let kinematics = cp::Kinematics {
            body: 1,
            position: Some(cp::Vec3d { x: r, y: 0.0, z: 0.0 }),
            velocity: Some(cp::Vec3d { x: 0.0, y: (3.5316e12_f64 / r).sqrt(), z: 0.0 }),
            situation: cp::Situation::Orbiting as i32,
            ..Default::default()
        };
        rig.frame_with(10.0, vec![cp::event::Kind::OnRails(cp::OnRails { vessel: v, kinematics: Some(kinematics), ..Default::default() })], vec![]);
        let cryo = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "cryoTank").unwrap().id;
        rig.subscribe(POWER, TopicKind::VesselPower, v);
        rig.subscribe(TANKS, TopicKind::VesselTanks, v);
        rig.subscribe(CLOCK, TopicKind::Clock, 0);
        rig.ui_command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 0, slice: 0, stage: 1 }));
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
            .flat_map(|p| &p.slices)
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
    // The controller: on at exactly 20%, off at exactly 80%, once a night.
    // The frames carry the instant of the event, which is between two of
    // KSP's frames, not the frame at which the server noticed.
    assert_eq!((starts.len(), stops.len()), (2, 2));
    let night_to_start = 0.8 * 18_000.0 / bus_load();
    for (k, ramp) in starts.iter().enumerate() {
        assert_eq!(ramp.value, 3_600.0);
        assert!((ramp.rate - (50.0 - bus_load())).abs() < 1e-9, "the cell against the avionics and the cooler: {ramp:?}");
        assert!((ramp.ut - (sunset + k as f64 * d.period + night_to_start)).abs() < 1e-6, "{ramp:?}");
    }
    for ramp in &stops {
        assert_eq!(ramp.value, 14_400.0);
        assert!((ramp.rate - (60.0 - bus_load())).abs() < 1e-9, "the panel alone, charging: {ramp:?}");
    }
    assert!(lowest >= 3_600.0 - 1e-9 && lowest < 3_600.0 + bus_load() * 5.0, "down to the threshold and no further: {lowest}");
    assert!(!rig.battery().low);

    // Event-driven: five events an orbit (sunset, cell on, sunrise, cell
    // off, full), each one message, against hundreds of frames.
    assert!(frames > 700, "{frames}");
    assert_eq!(rig.power_messages(from), 10);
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

    rig.run(539.5, 0.7);
    assert_eq!(rig.power_messages(from), 0, "nothing to say while the battery runs down");
    assert!((rig.charge(rig.ut) - (18_000.0 - 30.0 * rig.ut)).abs() < 1e-6);

    rig.run(545.0, 0.7);
    let b = rig.battery().clone();
    let ramp = b.charge.unwrap();
    assert!(b.low, "the alarm is raised");
    assert_eq!((ramp.ut, ramp.value, ramp.rate), (540.0, b.low_below, -30.0), "at the threshold, at the instant it was crossed");
    assert_eq!(rig.power_messages(from), 1);

    rig.run(700.0, 0.7);
    let ramp = rig.battery().charge.unwrap();
    assert_eq!((ramp.value, ramp.rate), (0.0, 0.0));
    assert!((ramp.ut - 600.0).abs() < 1e-9);
    let load = *rig.device(PowerDeviceKind::Load);
    assert!(load.on && load.power == 0.0, "wanted, and starved: {load:?}");
    assert!(rig.battery().low);
    assert_eq!(rig.power_messages(from), 2, "the alarm, then empty");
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
    let from = rig.messages.len();

    // One Kerbin year on rails, in a single frame.
    let year = 9_203_545.0;
    let orbits = year / d.period;
    let wall = std::time::Instant::now();
    let out = rig.frame(start + year);
    let elapsed = wall.elapsed();
    eprintln!("a year on rails ({orbits:.0} orbits) in one frame: {elapsed:?}");
    assert!(orbits > 4_000.0);
    assert!(elapsed < std::time::Duration::from_secs(2), "{elapsed:?}");

    // KSP is told the world is there, and the cryo tank's new mass.
    let frame = rig.last_frame.clone().unwrap();
    assert_eq!(frame.simulated_through_ut, start + year);
    assert_eq!(frame.vessels.len(), 1);
    // The UI got one message for the whole year: where the clock is, and
    // the final segment of everything that moved.
    assert_eq!(out.topics.len(), 1);
    assert_eq!(rig.messages.len() - from, 1);
    let clock = rig.clock.unwrap();
    assert_eq!(clock.ut, start + year);
    rig.assert_bus_balances();
    let ramp = rig.battery().charge.unwrap();
    assert!(ramp.ut <= clock.ut && ramp.ut > clock.ut - d.period, "anchored in the last orbit: {ramp:?}");
    assert!(ramp.value >= 3_600.0 - 1e-9 && ramp.value <= 18_000.0, "{ramp:?}");
    let now = rig.charge(clock.ut);
    assert!((3_600.0 - 1e-9..=18_000.0).contains(&now), "the battery is where its controller keeps it: {now}");
    // What the UI shows agrees with the day or night it is.
    // (The shadow has gone once round the orbit in the year: the schedule
    // is the one for this UT, not the one the year began with.)
    let orbit = rig.core.world().vessels[&v].orbit.unwrap();
    let lit = daylight(rig.core.bodies(), &orbit, clock.ut).unwrap().lit(clock.ut);
    assert_eq!(rig.device(PowerDeviceKind::SolarPanel).on, lit);
    assert_eq!(rig.core.world().vessels[&v].sunlit, lit);

    // Every orbit burned the same hydrogen: the cell runs from 20% of the
    // battery, through sunrise, to 80%. The year's consumption is that,
    // times the orbits (give or take the one in progress at each end).
    let night = d.sunrise - d.sunset;
    let dark_run = night - 0.8 * 18_000.0 / bus_load();
    let run = dark_run + (0.6 * 18_000.0 - (50.0 - bus_load()) * dark_run) / (110.0 - bus_load());
    // (Less what boiled off in the year, at the hundredth its cooler leaves.)
    let burned = hydrogen_before - rig.hydrogen(clock.ut) - BOILOFF * year;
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
            assert_eq!(ramp.value, 3_600.0);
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
    // The save waits for KSP's snapshot (the first request has id 1).
    let save_ut = rig.ut + 10.0;
    rig.frame_with(save_ut, vec![], vec![cp::Snapshot { id: 1, vessels: vec![] }]);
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
    assert_eq!(rig.core.world(), &expect);

    // And from there it replays identically: same values at the same UTs,
    // and the same world at the end.
    rig.ut = save_ut;
    let second = record(&mut rig);
    assert_eq!(first, second);
    let mut expect = first_world;
    expect.vessels.get_mut(&v).unwrap().revision = 1;
    assert_eq!(rig.core.world(), &expect);
}
