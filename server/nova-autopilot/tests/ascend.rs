//! The program that climbs out of the air to an apoapsis, and burns that go
//! on over a staging, flown by the small rigid vessel made about the rocket
//! of the mission to the Mun
//! (docs/superpowers/plans/2026-12-30-mun-mission.md).

mod model;

use model::{turn, Air, Model, Stage, DT, KERBIN, PAD};
use nova_autopilot::plan::Maneuver;
use nova_autopilot::{Autopilot, Body, Command, Doing, Fault, Limits, Program, Vec3d};
use nova_sim::{kepler, OrbitalElements};

const G0: f64 = 9.80665;
/// How deep Kerbin's air is, m, and the apoapsis asked for there.
const AIR: f64 = 70_000.0;
const APOAPSIS: f64 = 680_000.0;
/// A body like the Mun: 1.63 m/s² at 200 km, a turn in 38.6 h.
const MOON: Body = Body { mu: 1.63 * 200_000.0 * 200_000.0, radius: 200_000.0, spin: std::f64::consts::TAU / 138_984.0, angle_at_zero: 0.4 };

/// The transfer stage, with what is above it: 1850 m/s.
const TRANSFER: Stage = Stage {
    mass: 8_400.0,
    dry: 4_970.0,
    inertia_per_kg: Vec3d { x: 5.0, y: 5.0, z: 0.3 },
    com: Vec3d { x: 0.01, y: 0.0, z: -4.0 },
    full_thrust: 60_000.0,
    exhaust: 360.0 * G0,
    gimbal: 0.07,
    lever: 3.0,
};
/// The lander, with the pod: 2020 m/s.
const LANDER: Stage = Stage {
    mass: 3_900.0,
    dry: 2_200.0,
    inertia_per_kg: Vec3d { x: 1.5, y: 1.5, z: 0.3 },
    com: Vec3d { x: 0.01, y: 0.0, z: -1.5 },
    lever: 1.5,
    ..TRANSFER
};

/// The rocket on Kerbin's pad: 53.4 t under 650 kN, its booster good for
/// `booster` m/s (4000 as designed). It is 2.5 m across, 4.9 m²; a slender
/// body's drag coefficient is about 0.3.
fn rocket(booster: f64) -> Model {
    let mut m = Model::on_the_pad(0.005);
    let exhaust = 338.0 * G0;
    m.above = vec![Stage {
        mass: 53_400.0,
        dry: 53_400.0 * (-booster / exhaust).exp(),
        inertia_per_kg: Vec3d::new(33.0, 33.0, 0.8),
        com: Vec3d::new(0.02, 0.01, -9.0),
        full_thrust: 650_000.0,
        exhaust,
        gimbal: 2f64.to_radians(),
        lever: 8.0,
    }, TRANSFER];
    m.stage();
    m.foot = Vec3d::new(0.0, 0.0, -20.0);
    m.wheel = 5_000.0;
    m.stand_on(KERBIN, PAD.latitude, 75.0);
    m.air = Some(Air { density: 1.225, depth: AIR, drag_area: 1.5 });
    m
}

fn on_the_moon(ground: f64) -> Model {
    let mut m = Model::on_the_pad(0.005);
    m.above = vec![LANDER];
    m.stage();
    m.wheel = 5_000.0;
    m.stand_on(MOON, 0.1, ground);
    m
}

fn orbit(m: &Model) -> OrbitalElements {
    kepler::from_state(m.body.mu, [m.at.x, m.at.y, m.at.z], [m.moving.x, m.moving.y, m.moving.z], m.ut).unwrap()
}

/// What a circle at its apoapsis still takes, m/s.
fn to_circle(m: &Model) -> f64 {
    let o = orbit(m);
    let (r, a) = (kepler::apoapsis(&o), (kepler::apoapsis(&o) + kepler::periapsis(&o)) / 2.0);
    (m.body.mu / r).sqrt() - (m.body.mu * (2.0 / r - 1.0 / a)).sqrt()
}

/// Fly to the end, or for an hour, staging when it is told there is no
/// thrust and there is a stage to drop. `each` sees every tick.
fn fly(m: &mut Model, a: &mut Autopilot, every: u64, late: u64, mut each: impl FnMut(&Model, &Autopilot)) {
    let end = m.ut + 3600.0;
    while m.ut < end && !a.status().finished {
        if m.tick % every == 0 {
            let c = a.step(&m.state(), late as f64 * DT);
            m.send(c, late);
        }
        each(m, a);
        if a.status().spent && !m.above.is_empty() {
            m.stage();
        }
        m.step();
    }
}

fn ascent(apoapsis: f64, air: f64, inclination: f64) -> Autopilot {
    Autopilot::new(vec![Program::Ascend { apoapsis, air, inclination }], Limits::default())
}

fn degrees_between(a: Vec3d, b: Vec3d) -> f64 {
    a.cross(b).norm().atan2(a.dot(b)).to_degrees()
}

/// From the pad, with inputs acting at once and late.
#[test]
fn an_ascent_ends_above_the_air_at_its_apoapsis() {
    for (every, late) in [(1, 0), (3, 7)] {
        let mut m = rocket(4000.0);
        let mut a = ascent(APOAPSIS, AIR, 0.0);
        let began = m.ut;
        let (mut climbed, mut coasted) = (false, false);
        fly(&mut m, &mut a, every, late, |_, a| match a.status().doing {
            Doing::Ascending => climbed = true,
            Doing::Coasting => coasted = true,
            Doing::Finished => {}
            other => panic!("{other:?}"),
        });
        let (s, o) = (a.status(), orbit(&m));
        let cost = m.given + to_circle(&m);
        println!("{:.0} x {:.0} m after {:.0} s, {:.0} m up: {:.0} m/s and {:.0} to circle", kepler::periapsis(&o), kepler::apoapsis(&o), m.ut - began, m.altitude(), m.given, to_circle(&m));
        assert_eq!(s.fault, None, "{s:?}");
        assert!(s.finished && climbed && coasted, "{s:?}");
        assert!(m.altitude() > AIR, "it is still in the air, {} m up", m.altitude());
        assert!((kepler::apoapsis(&o) - APOAPSIS).abs() < 1000.0, "{}", kepler::apoapsis(&o));
        // The rocket's budget has 3400 for this, and this much margin.
        assert!(cost < 3600.0, "{cost} m/s");
    }
}

/// Whatever it is like: twice the drag or a third of it, a thrust from just
/// over its weight to twice that, and off across the body's turning. It
/// climbs all the way, and never falls back into the air.
#[test]
fn an_ascent_does_not_fall_back() {
    for drag_area in [0.5, 1.5, 3.0] {
        for weights in [1.24, 1.5, 2.0] {
            for inclination in [0.0, std::f64::consts::FRAC_PI_2] {
                let mut m = rocket(4500.0);
                m.full_thrust = weights * m.mass * G0;
                if let Some(air) = &mut m.air {
                    air.drag_area = drag_area;
                }
                let mut a = ascent(APOAPSIS, AIR, inclination);
                let (mut highest, mut sank) = (0f64, 0f64);
                fly(&mut m, &mut a, 1, 1, |m, _| {
                    highest = highest.max(m.altitude());
                    sank = sank.max(highest - m.altitude());
                });
                let of = format!("{drag_area} m², {weights} g, {inclination} rad");
                println!("{of}: {:.0} m/s and {:.0} to circle, {:.0} m", m.given, to_circle(&m), kepler::apoapsis(&orbit(&m)));
                assert_eq!(a.status().fault, None, "{of}");
                assert!(a.status().finished, "{of}");
                assert!(sank < 1.0, "it sank {sank} m: {of}");
                assert!((kepler::apoapsis(&orbit(&m)) - APOAPSIS).abs() < 1000.0, "{of}");
            }
        }
    }
}

/// Straight up while it is slow, then near its own velocity while the air
/// is thick: a rocket turned across the wind breaks.
#[test]
fn it_keeps_its_nose_to_the_wind_low_down() {
    for (every, late) in [(1, 0), (3, 7)] {
        let mut m = rocket(4000.0);
        let mut a = ascent(APOAPSIS, AIR, 0.0);
        let (mut leaned, mut off) = (0f64, 0f64);
        fly(&mut m, &mut a, every, late, |m, _| {
            let wind = m.against_air();
            if m.altitude() < AIR / 2.0 {
                if wind.norm() < 60.0 {
                    leaned = leaned.max(m.lean().to_degrees());
                } else {
                    off = off.max(degrees_between(turn(m.q, Vec3d::new(0.0, 0.0, 1.0)), wind));
                }
            }
        });
        println!("leaned {leaned:.2}° going up, {off:.2}° off the wind");
        assert!(a.status().finished);
        assert!(leaned < 1.0, "{leaned}° from upright");
        // The limit is 5°; the loop that holds it may be 1° out.
        assert!(off < 6.0, "{off}° off the wind");
    }
}

/// The plane asked for, from a place that turns with the body; and where no
/// plane so flat passes over the place, the flattest that does.
#[test]
fn it_flies_in_the_plane_asked_for() {
    let least = PAD.latitude.abs();
    for asked in [0.0, 0.2, 1.0, std::f64::consts::FRAC_PI_2, 3.0] {
        let mut m = rocket(4600.0);
        let mut a = ascent(APOAPSIS, AIR, asked);
        fly(&mut m, &mut a, 1, 1, |_, _| {});
        let normal = m.at.cross(m.moving).normalize();
        let got = normal.z.clamp(-1.0, 1.0).acos();
        println!("{:.2}° for {:.2}°, {:.0} m/s", got.to_degrees(), asked.to_degrees(), m.given);
        assert_eq!(a.status().fault, None);
        assert!(a.status().finished);
        // Half a degree of plane costs 20 m/s to put right in orbit.
        assert!((got - asked.max(least)).abs() < 0.5f64.to_radians(), "{}° for {}°", got.to_degrees(), asked.to_degrees());
    }
}

/// A booster that ends early: the status says so once it has been without
/// thrust for 0.3 s, and the ascent is finished on the next stage.
#[test]
fn a_stage_that_runs_dry_is_said_and_the_ascent_goes_on() {
    let mut m = rocket(2400.0);
    let mut a = ascent(APOAPSIS, AIR, 0.0);
    let (mut dry, mut said) = (None, None);
    fly(&mut m, &mut a, 1, 1, |m, a| {
        if m.above.len() == 1 && m.mass <= m.dry {
            dry.get_or_insert(m.ut);
        }
        if a.status().spent {
            said.get_or_insert(m.ut);
            assert_eq!(m.above.len(), 1, "it is said of the booster only");
        }
    });
    let waited = said.expect("said") - dry.expect("dry");
    println!("said {waited:.2} s after; {:.0} x {:.0} m", kepler::periapsis(&orbit(&m)), kepler::apoapsis(&orbit(&m)));
    assert!((0.3 - DT..0.3 + 2.0 * DT).contains(&waited), "{waited} s");
    assert_eq!(a.status().fault, None);
    assert!(a.status().finished && !a.status().spent);
    assert!(m.altitude() > AIR);
    assert!((kepler::apoapsis(&orbit(&m)) - APOAPSIS).abs() < 1000.0);
}

/// With nobody staging, the lack of thrust is a fault, but only after the
/// time a caller may take over it.
#[test]
fn a_spent_stage_is_a_fault_after_five_seconds() {
    let burn = Maneuver { ut: 600.0, prograde: 500.0, normal: 0.0, radial: 0.0 };
    for program in [Program::Ascend { apoapsis: APOAPSIS, air: AIR, inclination: 0.0 }, Program::Execute { maneuver: burn, exhaust_velocity: 3530.0 }] {
        let mut m = rocket(300.0);
        if let Program::Execute { .. } = program {
            m = in_orbit(300.0);
        }
        m.above.clear();
        let mut a = Autopilot::new(vec![program], Limits::default());
        let mut dry = None;
        while m.ut < 800.0 && dry.is_none_or(|t| m.ut < t + 8.0) {
            let c = a.step(&m.state(), 0.0);
            m.send(c, 0);
            if m.mass <= m.dry {
                let since = m.ut - *dry.get_or_insert(m.ut);
                let fault = a.status().fault;
                if since < 4.9 {
                    assert_eq!(fault, None, "{since} s after");
                } else if since > 5.1 {
                    assert_eq!(fault, Some(Fault::Thrust), "{since} s after");
                }
                assert!(since < 0.4 || a.status().spent);
            }
            m.step();
        }
        assert!(dry.is_some(), "it never ran dry: {:?}", a.status());
    }
}

/// The transfer stage and the lander 100 km up, going round, with `left`
/// m/s in the first.
fn in_orbit(left: f64) -> Model {
    let mut m = Model::on_the_pad(0.005);
    m.above = vec![TRANSFER, LANDER];
    m.stage();
    m.wheel = 5_000.0;
    m.dry = m.mass * (-left / m.exhaust).exp();
    let r = KERBIN.radius + 100_000.0;
    m.at = Vec3d::new(r, 0.0, 0.0);
    m.moving = Vec3d::new(0.0, (KERBIN.mu / r).sqrt(), 0.0);
    m.q = [0.0, 0.0, 0.0, 1.0];
    m.contact = false;
    m
}

/// A maneuver whose stage runs dry part of the way: the next stage gives
/// what was left of it.
#[test]
fn a_burn_goes_on_over_a_staging() {
    for (every, late) in [(1, 0), (3, 7)] {
        let mut m = in_orbit(60.0);
        let maneuver = Maneuver { ut: m.ut + 150.0, prograde: 100.0, normal: 0.0, radial: 0.0 };
        let planned = maneuver.after(KERBIN.mu, &orbit(&m)).unwrap();
        let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
        fly(&mut m, &mut a, every, late, |_, _| {});
        let o = orbit(&m);
        println!("{:.0} x {:.0} m, planned {:.0} x {:.0}", kepler::periapsis(&o), kepler::apoapsis(&o), kepler::periapsis(&planned), kepler::apoapsis(&planned));
        assert!(m.above.is_empty(), "it staged");
        assert_eq!(a.status().fault, None);
        assert!(a.status().finished);
        // As tests/hop.rs asks of a burn on one stage.
        assert!((kepler::periapsis(&o) - kepler::periapsis(&planned)).abs() < 200.0);
        assert!((kepler::apoapsis(&o) - kepler::apoapsis(&planned)).abs() < 200.0);
    }
}

/// A burn mostly left to a much weaker stage takes far longer than the
/// first stage would have, and is not late for it.
#[test]
fn a_weaker_stage_is_given_its_time() {
    let mut m = in_orbit(60.0);
    m.full_thrust = 600_000.0;
    m.above[0].full_thrust = 15_000.0;
    let maneuver = Maneuver { ut: m.ut + 100.0, prograde: 800.0, normal: 0.0, radial: 0.0 };
    let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
    fly(&mut m, &mut a, 1, 1, |_, _| {});
    assert_eq!(a.status().fault, None);
    assert!(a.status().finished);
}

/// A stage that ends turning, with nothing to steer by until the next is
/// lit: that it is spent is said all the while it points away from the burn,
/// and the weaker stage has its own time all the same.
#[test]
fn a_vessel_that_drifts_while_spent_is_still_spent() {
    // rad/s: away from the burn after it is said, and before.
    for spin in [0.2, 0.5] {
        let mut m = in_orbit(60.0);
        m.full_thrust = 600_000.0;
        m.above[0].full_thrust = 15_000.0;
        let maneuver = Maneuver { ut: m.ut + 100.0, prograde: 800.0, normal: 0.0, radial: 0.0 };
        let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
        let (end, wheel) = (m.ut + 3600.0, m.wheel);
        let mut dry = None;
        while m.ut < end && !a.status().finished {
            let c = a.step(&m.state(), 0.0);
            m.send(c, 0);
            if !m.above.is_empty() && m.mass <= m.dry {
                if dry.is_none() {
                    m.spin = Vec3d::new(spin, 0.0, 0.0);
                    // As good as none; the model divides by it.
                    m.wheel = 1e-3;
                }
                let since = m.ut - *dry.get_or_insert(m.ut);
                // To a tick either way of the 0.3 s.
                if !(0.3 - 1.5 * DT..0.3 + 1.5 * DT).contains(&since) {
                    assert_eq!(a.status().spent, since > 0.3, "{since} s after, turning at {spin}");
                }
                if since > 1.5 {
                    m.stage();
                    m.wheel = wheel;
                }
            }
            m.step();
        }
        assert!(m.above.is_empty(), "it staged");
        assert_eq!(a.status().fault, None);
        assert!(a.status().finished && !a.status().spent);
    }
}

/// A burn that gets a fiftieth of the thrust it is told of is late, though
/// that thrust is lost for a moment now and then: a gap is not a new stage.
#[test]
fn a_burn_that_makes_no_headway_is_late() {
    // Ticks without thrust in every 20 s, all shorter than a spent stage's.
    for gap in [0, 1, 10] {
        let mut m = in_orbit(1000.0);
        let told = m.full_thrust;
        m.full_thrust = told / 50.0;
        let maneuver = Maneuver { ut: m.ut + 100.0, prograde: 100.0, normal: 0.0, radial: 0.0 };
        let length = nova_autopilot::plan::burn_time(maneuver.size(), told, m.exhaust, m.mass).unwrap();
        let mut a = Autopilot::new(vec![Program::Execute { maneuver, exhaust_velocity: m.exhaust }], Limits::default());
        // Ten times what the burn should take, and a minute over.
        while m.ut < maneuver.ut + 10.0 * length + 60.0 {
            let mut state = m.state();
            state.thrust = if m.tick % 1000 < gap { Vec3d::ZERO } else { state.thrust * 50.0 };
            let c = a.step(&state, 0.0);
            m.send(c, 0);
            m.step();
            assert!(!a.status().spent, "a gap of {gap} ticks is no spent stage");
        }
        assert_eq!(a.status().fault, Some(Fault::Late), "with gaps of {gap} ticks: {:?}", a.status());
    }
}

/// Off a body with no air, from ground below its datum and above. There is
/// no wind to keep to: it turns as fast as the pitch asks.
#[test]
fn an_ascent_with_no_air_to_climb_out_of() {
    for ground in [-3_000.0, -1_000.0, 0.0, 6_000.0] {
        let mut m = on_the_moon(ground);
        let mut a = ascent(220_000.0, 0.0, 0.1);
        let mut below = 0f64;
        let mut highest = f64::MIN;
        let mut off = 0f64;
        fly(&mut m, &mut a, 1, 1, |m, _| {
            // Above the datum nothing would hold it, whatever did below.
            if m.altitude() < 0.0 && m.against_air().norm() > 60.0 {
                off = off.max(degrees_between(turn(m.q, Vec3d::new(0.0, 0.0, 1.0)), m.against_air()));
            }
            below = below.max(highest - m.altitude());
            highest = highest.max(m.altitude());
        });
        let (o, cost) = (orbit(&m), m.given + to_circle(&m));
        println!("from {ground} m: {:.0} x {:.0} m, {:.0} m/s and {:.0} to circle, {off:.1}° off its velocity below the datum", kepler::periapsis(&o), kepler::apoapsis(&o), m.given, to_circle(&m));
        assert_eq!(a.status().fault, None);
        assert!(ground >= 0.0 || off > 6.0, "it was held to the wind, {off}° off");
        assert!(a.status().finished);
        assert!((kepler::apoapsis(&o) - 220_000.0).abs() < 1000.0);
        assert!(below < 1.0, "it sank {below} m");
        // What the lander has for it: 1960, less 700 to land and 280 home.
        assert!(cost < 980.0, "{cost} m/s");
    }
}

/// An apoapsis inside the air is no place to coast to, nor is one below the
/// vessel; numbers that are none are refused before the start.
#[test]
fn an_ascent_to_nowhere_is_refused() {
    for (apoapsis, air) in [(660_000.0, AIR), (500_000.0, 0.0)] {
        let mut a = ascent(apoapsis, air, 0.0);
        assert_eq!(a.step(&rocket(4000.0).state(), 0.0), Command::HANDS_OFF);
        assert_eq!(a.status().fault, Some(Fault::Maneuver));
    }
    for (apoapsis, air, inclination) in [(f64::NAN, AIR, 0.0), (APOAPSIS, -1.0, 0.0), (APOAPSIS, AIR, f64::INFINITY), (APOAPSIS, AIR, 4.0)] {
        assert_eq!(ascent(apoapsis, air, inclination).status().fault, Some(Fault::Program));
    }
}
