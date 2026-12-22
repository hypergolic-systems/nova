//! The autopilot (`nova-autopilot`) flying a real `nova-server`: the
//! `attitude-stock` craft from the pad to level ground and down onto its
//! engine bell, by stick and throttle alone, as a player would
//! (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md §2, §3).
//!
//! What the ground does to the craft after it touches is not judged here:
//! that is the flight scenarios' (#229).

mod common;

use common::TestServer;
use nova_autopilot::{Autopilot, Body, Limits, Place, Program, Status};
use nova_proto::control as cp;
use nova_scripted_client::autopilot::{fly_step, standing_foot, synthetic_ground, vessel_state, Site};
use nova_scripted_client::math::IDENTITY;
use nova_scripted_client::ScriptedClient;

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
    let place = Place::under(&body, nova_autopilot::Vec3d::new(p[0], p[1], p[2]), c.ut);
    (c, Site { body, control: IDENTITY, foot, ground }, place)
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
    // No GameData: every shipped part is taken on trust, on the attach
    // nodes extracted from a real KSP.
    let (shipped, extracted) = (common::shipped_definitions(), common::extracted_definitions());
    let server = TestServer::start(&["--definitions", shipped.to_str().unwrap(), "--definitions", extracted.to_str().unwrap()]);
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
