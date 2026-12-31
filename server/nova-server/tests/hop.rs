//! The autopilot (`nova-autopilot`) flying a real `nova-server`: the
//! `attitude-stock` craft from the pad to level ground and down onto its
//! engine bell, by stick and throttle alone, as a player would
//! (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md §2, §3).
//!
//! What the ground does to the craft after it touches is not judged here:
//! that is the flight scenarios' (#229).

mod common;

use common::TestServer;
use nova_autopilot::{plan, Autopilot, Body, Limits, Place, Program, Status, Vec3d};
use nova_proto::control as cp;
use nova_proto::topics::TopicKind;
use nova_scripted_client::autopilot::{fly_step, standing_foot, synthetic_ground, vessel_state, Site};
use nova_scripted_client::client::DT;
use nova_scripted_client::math::IDENTITY;
use nova_scripted_client::ScriptedClient;
use nova_sim::kepler;

/// A server on the shipped definitions, with no GameData: every part is
/// taken on trust, on the attach nodes extracted from a real KSP.
/// On KSP's ground, the client's synthetic quads: level where the autopilot is
/// told it is (`synthetic_ground`), which Nova's own is not.
fn server() -> TestServer {
    let (shipped, extracted) = (common::shipped_definitions(), common::extracted_definitions());
    TestServer::start(&["--terrain", "ksp", "--definitions", shipped.to_str().unwrap(), "--definitions", extracted.to_str().unwrap()])
}

/// On the pad, SAS off, the engine lit at no throttle, and where it is.
fn on_the_pad(server: &TestServer) -> (ScriptedClient, Site, Place) {
    let mut c = server.client();
    c.new_game().unwrap();
    c.command_ok(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report())).unwrap();
    let v = c.launch(nova_server::crafts::ATTITUDE_STOCK).unwrap();
    c.run_until(10.0, |c| c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).is_some_and(|r| r.vessel == v)).unwrap();
    c.run_for(1.0).unwrap();
    assert!(!c.controls.get(&v).is_some_and(|s| s.sas), "SAS is off at a launch");
    c.throttle = 0.0;
    c.stage().unwrap();
    c.run_for(0.2).unwrap();
    let body = Body::of(c.bodies.bodies().iter().find(|b| b.id.0 == 1).unwrap());
    let ground = synthetic_ground(&c).unwrap();
    let p = c.vessels[&v].position;
    let foot = standing_foot(&body, p, ground);
    let place = Place::under(&body, Vec3d::new(p[0], p[1], p[2]), c.ut);
    (c, Site { body, control: IDENTITY, foot, ground }, place)
}

/// On a circle 100 km over Kerbin, the engine lit at no throttle.
fn in_orbit(server: &TestServer) -> (ScriptedClient, Site) {
    let mut c = server.client();
    c.new_game().unwrap();
    c.command_ok(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report())).unwrap();
    let round = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = c.place_in_orbit(nova_server::crafts::ATTITUDE_STOCK, "Burner", round, true).unwrap();
    c.request_scene(cp::Scene::Flight).unwrap();
    c.run_until(10.0, |c| c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).is_some_and(|r| r.vessel == v)).unwrap();
    c.throttle = 0.0;
    c.stage().unwrap();
    c.run_for(0.2).unwrap();
    let body = Body::of(c.bodies.bodies().iter().find(|b| b.id.0 == 1).unwrap());
    (c, Site { body, control: IDENTITY, foot: Vec3d::ZERO, ground: 0.0 })
}

/// Fly `flight` to its end; the last status, and the most lean, rad.
fn fly(c: &mut ScriptedClient, site: &mut Site, flight: Vec<Program>, seconds: f64) -> (Status, f64) {
    let mut autopilot = Autopilot::new(flight, Limits::default());
    let (until, mut most) = (c.ut + seconds, 0.0f64);
    let mut next = c.ut;
    loop {
        site.ground = synthetic_ground(c).unwrap();
        let flown = fly_step(c, &mut autopilot, site).unwrap().expect("a state to fly on");
        let s = flown.status;
        most = most.max(s.lean);
        if c.ut >= next {
            println!("{:7.1} {:?} height {:.2} climbing {:.2} sideways {:.3} lean {:.2}° off {:.2} {:?}", c.ut, s.doing, s.height, s.climbing, s.sideways, s.lean.to_degrees(), s.off_place, flown.command);
            next += 4.0;
        }
        if s.finished || c.ut > until {
            return (s, most);
        }
    }
}

/// Design §3, check 1.
fn fair(s: &Status, speed: f64) {
    println!("{s:?}");
    assert_eq!(s.fault, None, "{s:?}");
    assert!(s.finished, "{s:?}");
    let t = s.touchdown.expect("a touchdown");
    assert!((t.down - speed).abs() < 0.2, "down at {}, asked {speed}", t.down);
    assert!(t.sideways < 0.1 && t.foot_sideways < 0.1, "sideways {} and {} at its foot", t.sideways, t.foot_sideways);
    assert!(t.lean.to_degrees() < 1.0, "lean {}°", t.lean.to_degrees());
    assert!(t.off_place < 1.0, "{} m off", t.off_place);
}

/// Take `flight` from the pad to a touchdown at `speed`, and check that the
/// landing was a fair one and that nothing broke on the way.
fn flies(flight: impl Fn(&Site, Place) -> Vec<Program>, speed: f64) {
    let server = server();
    let (mut c, mut site, pad) = on_the_pad(&server);
    let parts = c.active().unwrap().parts.len();
    let from = c.ut;
    let flight = flight(&site, pad);
    let (s, most) = fly(&mut c, &mut site, flight, 200.0);
    println!("{:.1} s, lean at most {:.2}°", c.ut - from, most.to_degrees());
    fair(&s, speed);
    assert!(most <= Limits::default().max_lean, "leaned {}°", most.to_degrees());
    assert!(c.destructions.is_empty() && c.separations.is_empty(), "nothing broke");
    assert_eq!(c.active().unwrap().parts.len(), parts);
    // For whoever reads the output: what the ground made of it (#229).
    for _ in 0..5 {
        c.run_for(1.0).unwrap();
        let state = c.last_snapshot.as_ref().and_then(|s| vessel_state(s, c.active_vessel, &site)).unwrap();
        println!("after: height {:.4} moving {:.4} turning {:.4} lean {:.2}°", state.height(), state.ground_velocity().norm(), state.angular_velocity.norm(), state.lean().to_degrees());
    }
}

/// The design's first touchdown: 100 m up, across to level ground.
#[test]
fn across_to_level_ground_at_half_a_metre_a_second() {
    flies(
        |site, pad| {
            let to = pad.offset(site.body.radius, 120.0, 60.0);
            vec![Program::Climb { height: 100.0 }, Program::Translate { to }, Program::Descend { speed: 0.5, onto: Some(to) }]
        },
        0.5,
    );
}

/// Its second and third, a hop to 10 m.
#[test]
fn a_hop_at_one_metre_a_second() {
    flies(|_, _| vec![Program::Climb { height: 10.0 }, Program::Descend { speed: 1.0, onto: None }], 1.0);
}

#[test]
fn a_hop_at_two_metres_a_second() {
    flies(|_, _| vec![Program::Climb { height: 10.0 }, Program::Descend { speed: 2.0, onto: None }], 2.0);
}

/// Its fourth, back onto the pad.
#[test]
fn out_and_back_onto_the_pad() {
    flies(
        |site, pad| {
            let out = pad.offset(site.body.radius, -80.0, 0.0);
            vec![Program::Climb { height: 30.0 }, Program::Translate { to: out }, Program::Translate { to: pad }, Program::Descend { speed: 1.0, onto: Some(pad) }]
        },
        1.0,
    );
}

/// As it is flown with KSP between: a step every other tick, its command for
/// the sixth tick after its state, in force 0.1 s after it.
#[test]
fn a_hop_with_inputs_that_act_late() {
    const LATE: u64 = 6;
    let server = server();
    let (mut c, mut site, _) = on_the_pad(&server);
    let mut autopilot = Autopilot::new(vec![Program::Climb { height: 10.0 }, Program::Descend { speed: 1.0, onto: None }], Limits::default());
    let mut coming = std::collections::VecDeque::new();
    for _ in 0..3000 {
        if c.tick % 2 == 0 {
            site.ground = synthetic_ground(&c).unwrap();
            let state = c.last_snapshot.as_ref().and_then(|s| vessel_state(s, c.active_vessel, &site)).unwrap();
            coming.push_back((c.tick + LATE, autopilot.step(&state, (LATE - 1) as f64 * DT)));
        }
        // What the client sends now is for the next tick.
        while coming.front().is_some_and(|(at, _)| *at <= c.tick + 1) {
            let (_, k) = coming.pop_front().unwrap();
            c.input = [k.pitch, k.yaw, k.roll, k.x, k.y, k.z];
            c.throttle = k.throttle;
        }
        c.step().unwrap();
        if autopilot.status().finished {
            break;
        }
    }
    fair(autopilot.status(), 1.0);
}

/// What the delay an autopilot is told counts from: the server applies the
/// sample for a tick in the whole of the step that ends in it, so one for
/// the tick after a state acts from that state on, 0 s after it.
#[test]
fn a_sample_acts_in_the_step_that_ends_in_its_tick() {
    let server = server();
    let (mut c, site) = in_orbit(&server);
    let turning = |c: &ScriptedClient| vessel_state(c.last_snapshot.as_ref().unwrap(), c.active_vessel, &site).unwrap().angular_velocity;
    let (tick, still) = (c.tick, turning(&c));
    c.input[0] = 1.0;
    c.step().unwrap();
    let s = c.last_snapshot.as_ref().unwrap();
    assert_eq!((s.tick, s.last_input_tick), (tick + 1, tick + 1), "the stick is for the next tick");
    let first = turning(&c) - still;
    c.step().unwrap();
    let second = turning(&c) - still - first;
    // The stick was over for all of the second tick, and so for all of the
    // first.
    println!("the stick gave {first:?} rad/s in its first tick, {second:?} in the next");
    assert!(second.norm() > 0.0 && (first - second).norm() < 0.01 * second.norm(), "the first tick gave {first:?} rad/s, the second {second:?}");
}

/// What the autopilot's `Status::spent` rests on: an engine run dry gives a
/// thrust of exactly nothing in the server's response model, from one tick to
/// the next and from then on. It is said 0.3 s later, never while the engine
/// burns, and goes on being said while nobody stages.
#[test]
fn an_engine_flown_dry_is_said_to_be_spent() {
    let server = server();
    let (mut c, site) = in_orbit(&server);
    // More than its one tank gives (about 2.1 km/s).
    let more = plan::Maneuver { ut: c.ut + 60.0, prograde: 4000.0, normal: 0.0, radial: 0.0 };
    let mut autopilot = Autopilot::new(vec![Program::Execute { maneuver: more, exhaust_velocity: nova_server::catalog::G0 * 315.0 }], Limits::default());
    let until = c.ut + 300.0;
    let full = c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).unwrap().mass;
    let (mut dry, mut said, mut mass) = (None, None, full);
    while dry.is_none_or(|at| c.ut < at + 2.0) {
        assert!(c.ut < until, "the tank is not dry");
        let flown = fly_step(&mut c, &mut autopilot, &site).unwrap().expect("a state to fly on");
        let ut = flown.state.ut;
        if flown.state.thrust == Vec3d::ZERO {
            dry.get_or_insert(ut);
        } else {
            assert_eq!(dry, None, "thrust came back at {ut}, with nothing staged");
            mass = flown.state.mass;
        }
        if flown.status.spent {
            said.get_or_insert(ut);
        } else {
            assert_eq!(said, None, "no longer said to be spent, with nothing staged");
        }
    }
    let (dry, said) = (dry.unwrap(), said.expect("it is said to be spent"));
    println!("{full:.1} kg, {mass:.1} kg when dry; said {:.2} s later", said - dry);
    // It was the propellant that ended, not the vessel or its engine.
    assert!(c.destructions.is_empty() && c.separations.is_empty());
    // One of the two runs out first: oxygen, which also boils off.
    let mut ui = server.probe();
    ui.subscribe(TopicKind::VesselTanks, c.active_vessel).unwrap();
    ui.sync().unwrap();
    let least = ["RP-1", "Liquid Oxygen"].map(|r| ui.amount(c.active_vessel, r, c.ut)).into_iter().fold(f64::INFINITY, f64::min);
    assert!(least < 0.01, "{least} l left of the propellant it has least of");
    assert!((0.3 - 1e-6..=0.3 + 2.0 * DT).contains(&(said - dry)), "said {} s after it ran dry", said - dry);
}

/// A maneuver executed in orbit: planned on the orbit the server has the
/// vessel on, pointed at with its wheel, burnt, and judged by the orbit the
/// server has it on after.
#[test]
fn a_maneuver_in_orbit() {
    let server = server();
    let (mut c, site) = in_orbit(&server);
    let (v, body) = (c.active_vessel, site.body);
    let orbit = |c: &ScriptedClient| {
        let s = c.last_snapshot.as_ref().and_then(|s| vessel_state(s, v, &site)).unwrap();
        let (r, m) = (s.mass_position(), s.mass_velocity());
        kepler::from_state(body.mu, [r.x, r.y, r.z], [m.x, m.y, m.z], s.ut).unwrap()
    };
    let to = 760_000.0;
    let before = orbit(&c);
    // From a circle: anywhere on it is a periapsis, so there is time to turn.
    let maneuver = {
        let depart = c.ut + 60.0;
        let flat = kepler::state_at(body.mu, &before, depart).unwrap().0;
        let r = nova_scripted_client::math::norm(flat);
        let speed = (body.mu * (2.0 / r - 2.0 / (r + to))).sqrt() - (body.mu / r).sqrt();
        plan::Maneuver { ut: depart, prograde: speed, normal: 0.0, radial: 0.0 }
    };
    let isp = nova_server::catalog::G0 * 315.0;
    let mut autopilot = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: isp }], Limits::default());
    while c.ut < maneuver.ut + 60.0 && !autopilot.status().finished {
        fly_step(&mut c, &mut autopilot, &site).unwrap().expect("a state to fly on");
    }
    c.run_for(0.2).unwrap();
    let s = autopilot.status();
    assert!(s.finished && s.fault.is_none(), "{s:?}");
    let after = orbit(&c);
    println!("{:.0} x {:.0} m, asked 700000 x {to}", kepler::periapsis(&after), kepler::apoapsis(&after));
    // 1 m/s here is 1.7 km of apoapsis: a tenth of that.
    assert!((kepler::apoapsis(&after) - to).abs() < 200.0, "{}", kepler::apoapsis(&after));
    assert!((kepler::periapsis(&after) - 700_000.0).abs() < 200.0, "{}", kepler::periapsis(&after));
}
