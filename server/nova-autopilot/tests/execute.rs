//! The program that executes a maneuver, flown by the small rigid vessel in
//! orbit: what is judged is the orbit it is on afterwards, against the one
//! planned.

mod model;

use model::{Model, KERBIN};
use nova_autopilot::plan::{self, Maneuver};
use nova_autopilot::{Autopilot, Command, Doing, Fault, Limits, Program, Vec3d};
use nova_sim::{kepler, OrbitalElements};

/// The model in a circular orbit 100 km up, its nose along +Z of the body:
/// square to the way it goes.
fn in_orbit(thrust: f64) -> Model {
    let mut m = Model::on_the_pad(0.01);
    let r = KERBIN.radius + 100_000.0;
    m.at = Vec3d::new(r, 0.0, 0.0);
    m.moving = Vec3d::new(0.0, (KERBIN.mu / r).sqrt(), 0.0);
    m.q = [0.0, 0.0, 0.0, 1.0];
    m.contact = false;
    m.full_thrust = thrust;
    m
}

fn orbit(m: &Model) -> OrbitalElements {
    kepler::from_state(KERBIN.mu, [m.at.x, m.at.y, m.at.z], [m.moving.x, m.moving.y, m.moving.z], m.ut).unwrap()
}

/// Fly `maneuver`; when the burn began and ended.
fn execute(m: &mut Model, maneuver: Maneuver, every: u64, late: u64) -> (Autopilot, f64, f64) {
    let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
    let (mut began, mut ended) = (0.0, 0.0);
    while m.ut < maneuver.ut + 400.0 && !a.status().finished {
        if m.tick % every == 0 {
            let c = a.step(&m.state(), late as f64 * model::DT);
            m.send(c, late);
        }
        m.step();
        if m.acting.throttle > 0.0 {
            ended = m.ut;
            if began == 0.0 {
                began = m.ut;
            }
        }
    }
    (a, began, ended)
}

/// Every direction of burn, by a strong engine and a weak one, with inputs
/// acting late: the orbit afterwards is the one planned, to what its burn's
/// length and a pilot's precision cost.
#[test]
fn the_orbit_it_makes_is_the_one_planned() {
    for (thrust, every, late) in [(215_000.0, 1, 1), (20_000.0, 1, 1), (60_000.0, 2, 6), (215_000.0, 3, 8)] {
        for (prograde, normal, radial) in [(100.0, 0.0, 0.0), (-100.0, 0.0, 0.0), (0.0, 80.0, 0.0), (0.0, 0.0, -60.0), (50.0, 40.0, 30.0), (3.0, 0.0, 0.0)] {
            let mut m = in_orbit(thrust);
            let maneuver = Maneuver { ut: m.ut + 150.0, prograde, normal, radial };
            let planned = maneuver.after(KERBIN.mu, &orbit(&m)).unwrap();
            let (a, began, ended) = execute(&mut m, maneuver, every, late);
            let s = a.status();
            assert_eq!(s.fault, None, "{s:?}");
            assert!(s.finished, "{s:?}");
            let half = plan::burn_time(maneuver.size() / 2.0, thrust, m.exhaust, 4100.0).unwrap();
            assert!((began - (maneuver.ut - half)).abs() < 0.3, "began {} s before its time, half is {half}", maneuver.ut - began);
            assert!(ended > maneuver.ut);
            // The velocity it has beside the one it should have, there.
            let (r, v) = kepler::state_at(KERBIN.mu, &planned, m.ut).unwrap();
            let off = (m.moving - Vec3d::new(v[0], v[1], v[2])).norm();
            let away = (m.at - Vec3d::new(r[0], r[1], r[2])).norm();
            println!("{thrust} N, {maneuver:?}: {off:.3} m/s and {away:.1} m off, burn {:.1} s", ended - began);
            // A burn spread over a time is not the impulse planned: gravity
            // turns by (time / orbit) of the change while it lasts.
            let turning = (ended - began) * (KERBIN.mu / m.at.norm().powi(3)).sqrt();
            let allowed = 0.05 + maneuver.size() * (0.005 + turning * turning);
            assert!(off < allowed, "{off} m/s off, allowed {allowed}");
        }
    }
}

/// It waits, pointing, with the engine cut, and says when it will burn.
#[test]
fn it_points_and_waits() {
    let mut m = in_orbit(215_000.0);
    let maneuver = Maneuver { ut: m.ut + 100.0, prograde: 50.0, normal: 0.0, radial: 0.0 };
    let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
    let along = maneuver.delta_v(KERBIN.mu, &orbit(&m)).unwrap().normalize();
    for _ in 0..4000 {
        let c = a.step(&m.state(), 0.02);
        assert_eq!(c.throttle, 0.0);
        let Doing::Waiting { burn_at } = a.status().doing else { panic!("{:?}", a.status()) };
        assert!(burn_at < maneuver.ut && burn_at > maneuver.ut - 1.0);
        m.send(c, 1);
        m.step();
    }
    let points = model::turn(m.q, m.thrust_line);
    assert!(points.cross(along).norm() < 0.01 && points.dot(along) > 0.0, "it points along the burn");
}

/// A maneuver whose time has passed is not flown.
#[test]
fn a_maneuver_in_the_past_is_a_fault() {
    let m = in_orbit(215_000.0);
    let maneuver = Maneuver { ut: m.ut - 50.0, prograde: 50.0, normal: 0.0, radial: 0.0 };
    let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
    assert_eq!(a.step(&m.state(), 0.02), Command::HANDS_OFF);
    assert_eq!(a.status().fault, Some(Fault::Maneuver));
}

/// Planned and flown: a circular orbit raised to another by both burns of a
/// Hohmann transfer, coasting between as the model's own gravity takes it.
#[test]
fn a_transfer_planned_and_flown() {
    let mut m = in_orbit(215_000.0);
    let from = orbit(&m);
    let to = KERBIN.radius + 160_000.0;
    let up = plan::change_apoapsis(KERBIN.mu, &from, to, m.ut + 200.0).unwrap();
    let (a, ..) = execute(&mut m, up, 1, 2);
    assert_eq!(a.status().fault, None);
    let round = plan::circularise(KERBIN.mu, &orbit(&m), plan::next_apoapsis(KERBIN.mu, &orbit(&m), m.ut).unwrap()).unwrap();
    let (a, ..) = execute(&mut m, round, 1, 2);
    assert_eq!(a.status().fault, None);
    let o = orbit(&m);
    println!("{:.0} x {:.0} m, asked {to}", kepler::periapsis(&o), kepler::apoapsis(&o));
    for apsis in [kepler::periapsis(&o), kepler::apoapsis(&o)] {
        assert!((apsis - to).abs() < 500.0, "{apsis} for {to}");
    }
}
