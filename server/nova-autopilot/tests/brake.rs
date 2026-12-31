//! The program that brakes from a path that meets the ground to a hover
//! over it, flown by the small rigid vessel made about the lander of the
//! mission to the Mun (docs/superpowers/plans/2026-12-30-mun-mission.md).

mod model;

use model::{turn, Model, Stage, DT};
use nova_autopilot::{Autopilot, Body, Command, Doing, Fault, Limits, Place, Program, Vec3d};

const G0: f64 = 9.80665;
const TAU: f64 = std::f64::consts::TAU;
/// A body like the Mun: 1.63 m/s² at 200 km, a turn in 38.6 h.
const MOON: Body = Body { mu: 1.63 * 200_000.0 * 200_000.0, radius: 200_000.0, spin: TAU / 138_984.0, angle_at_zero: 0.4 };
const WEIGHT: f64 = 1.63;
/// The orbit it comes down from, m up, and the hover asked for.
const ORBIT: f64 = 30_000.0;
const HOVER: f64 = 500.0;
/// The mission's budget for its landing, m/s.
const TO_LAND: f64 = 700.0;

/// The lander, with the pod: 2020 m/s.
const LANDER: Stage = Stage {
    mass: 3_900.0,
    dry: 2_200.0,
    inertia_per_kg: Vec3d { x: 1.5, y: 1.5, z: 0.3 },
    com: Vec3d { x: 0.01, y: 0.0, z: -1.5 },
    full_thrust: 60_000.0,
    exhaust: 360.0 * G0,
    gimbal: 0.07,
    lever: 1.5,
};

/// The lander in space over the moon, its thrust `weights` of its weight.
fn in_space(weights: f64) -> Model {
    let mut m = Model::on_the_pad(0.005);
    m.above = vec![LANDER];
    m.stage();
    m.full_thrust = weights * m.mass * WEIGHT;
    m.wheel = 5_000.0;
    (m.body, m.ground, m.contact) = (MOON, 0.0, false);
    m
}

/// Just after its deorbit burn, half way round from the lowest point the
/// path would have, `lowest` m up (under 0: under the ground), in a plane
/// of `inclination`. And what that burn cost, m/s.
fn deorbited(weights: f64, lowest: f64, inclination: f64) -> (Model, f64) {
    let mut m = in_space(weights);
    let (r, low) = (MOON.radius + ORBIT, MOON.radius + lowest);
    let (circle, slow) = ((MOON.mu / r).sqrt(), (MOON.mu * (2.0 / r - 2.0 / (r + low))).sqrt());
    m.at = Vec3d::new(r, 0.0, 0.0);
    m.moving = Vec3d::new(0.0, inclination.cos(), inclination.sin()) * slow;
    (m, circle - slow)
}

fn brake(height: f64) -> Autopilot {
    Autopilot::new(vec![Program::Brake { height }], Limits::default())
}

/// The foot's height over the ground, by the model's own arithmetic, m.
fn height(m: &Model) -> f64 {
    (m.at + turn(m.q, m.foot - m.com)).norm() - m.body.radius - m.ground
}

/// How far it has come round the body since longitude 0 was under it, m
/// along the ground at its radius. The paths of these tests start there.
fn gone(m: &Model, from: Place) -> f64 {
    let (a, b) = (from.direction(&m.body, m.ut), m.at.normalize());
    a.dot(b).clamp(-1.0, 1.0).acos() * m.body.radius
}

/// Fly to the end, or for two hours, over ground as high as `ground` makes
/// it (m) so far along the way (m). `each` sees every tick.
fn fly(m: &mut Model, a: &mut Autopilot, (every, late): (u64, u64), ground: impl Fn(f64) -> f64, mut each: impl FnMut(&mut Model, &Autopilot)) {
    let from = Place::under(&m.body, m.at, m.ut);
    let end = m.ut + 7200.0;
    while m.ut < end && !a.status().finished && !m.contact {
        m.ground = ground(gone(m, from));
        if m.tick % every == 0 {
            let c = a.step(&m.state(), late as f64 * DT);
            m.send(c, late);
        }
        each(m, a);
        m.step();
    }
}

fn level(_: f64) -> f64 {
    0.0
}

/// Nearly still at its height, and fit for the program that follows: its
/// lean within what that one may lean.
fn assert_hovering(m: &Model, a: &Autopilot, asked: f64, of: &str) {
    assert_eq!(a.status().fault, None, "{of}: {:?}", a.status());
    assert_saved(m, a, asked, of);
}

/// The same, whatever was feared for it on the way.
fn assert_saved(m: &Model, a: &Autopilot, asked: f64, of: &str) {
    assert!(a.status().finished && !m.contact, "{of}: {:?}", a.status());
    assert!((height(m) - asked).abs() < 50.0, "{of}: {} m up", height(m));
    assert!(m.against_air().norm() < 2.0, "{of}: {} m/s", m.against_air().norm());
    assert!(m.lean() < Limits::default().max_lean + 0.01, "{of}: leans {}°", m.lean().to_degrees());
    assert!(m.spin.norm() < 0.1, "{of}: turns at {} rad/s", m.spin.norm());
}

/// Down from 30 km, on paths that graze the ground and steep ones, with the
/// body's turning, across it and against it, inputs acting at once and late.
#[test]
fn it_ends_nearly_still_at_its_height() {
    for weights in [3.0, 10.0] {
        for (lowest, inclination) in [(-3_000.0, 0.0), (-10_000.0, 0.0), (-10_000.0, TAU / 4.0), (-10_000.0, TAU / 2.0), (-60_000.0, 0.3)] {
            // At once on one path, which stands for the rest.
            for lag in if lowest == -3_000.0 { vec![(1, 0), (3, 7)] } else { vec![(3, 8)] } {
                let (mut m, deorbit) = deorbited(weights, lowest, inclination);
                let mut a = brake(HOVER);
                let mut lowest_seen = f64::INFINITY;
                fly(&mut m, &mut a, lag, level, |m, _| lowest_seen = lowest_seen.min(height(m)));
                let of = format!("{weights} g, lowest {lowest} m, {inclination:.1} rad, {lag:?}");
                println!("{of}: {:.0} m/s, and {deorbit:.0} to deorbit; {:.1} m up at {:.2} m/s, never under {lowest_seen:.0} m", m.given, height(&m), m.against_air().norm());
                assert_hovering(&m, &a, HOVER, &of);
                assert!(m.given + deorbit < TO_LAND, "{of}: {} m/s", m.given + deorbit);
            }
        }
    }
}

/// Whatever the thrust, the height asked for and how high the ground is.
#[test]
fn it_is_not_made_for_one_vessel_or_place() {
    for (weights, asked, ground) in [(1.3, 50.0, 0.0), (2.0, 3_000.0, 0.0), (30.0, 50.0, 0.0), (30.0, HOVER, 5_000.0)] {
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut a = brake(asked);
        // Ten steps a second: the weak one brakes for twenty minutes.
        fly(&mut m, &mut a, (5, 5), |_| ground, |_, _| {});
        let of = format!("{weights} g, {asked} m over {ground} m");
        println!("{of}: {:.0} m/s", m.given);
        assert_hovering(&m, &a, asked, &of);
    }
}

/// It waits with the engine cut until 0.8 of full thrust is what it takes,
/// and then takes that: over level ground no more, and little less as the
/// vessel grows lighter. When it will begin is said beforehand.
#[test]
fn it_begins_as_late_as_its_margin_allows() {
    for weights in [3.0, 10.0] {
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut a = brake(HOVER);
        let (mut said, mut began, mut most) = (None, None, 0f64);
        let mut throttles = vec![];
        fly(&mut m, &mut a, (1, 1), level, |m, a| match a.status().doing {
            Doing::Waiting { burn_at } => {
                assert!(began.is_none(), "it waits again");
                assert_eq!(m.acting.throttle, 0.0);
                said.get_or_insert(burn_at);
            }
            Doing::Braking => {
                began.get_or_insert(m.ut);
                // While it is fast: the last seconds stand it up.
                if m.against_air().norm() > 100.0 && m.ut > began.unwrap() + 1.0 {
                    most = most.max(m.acting.throttle);
                    throttles.push(m.acting.throttle);
                }
            }
            Doing::Finished => {}
            other => panic!("{other:?}"),
        });
        let (said, began) = (said.expect("it waited"), began.expect("it braked"));
        println!("{weights} g: said {said:.1}, began {began:.1}; throttle {:.3} at first, {:.3} at the end, {most:.3} at most", throttles[0], throttles[throttles.len() - 1]);
        assert!((said - began).abs() < 1.0, "said {said}, began {began}");
        assert!((throttles[0] - 0.8).abs() < 0.02, "{}", throttles[0]);
        assert!(most < 0.82, "{most}");
        // What it burns, 15 % of its mass at most, is what it needs less by.
        assert!(throttles.iter().all(|t| *t > 0.8 * 0.85 - 0.02), "{throttles:?}");
    }
}

/// Ground that rises by less than the height asked for, wherever along the
/// way: two ridges, one after the other, and a plain that begins with a scarp.
/// It is cleared, and the hover is over whatever is there at the end.
#[test]
fn it_clears_ground_that_rises_less_than_its_height() {
    for weights in [3.0, 10.0] {
        // From a minute before it brakes. And where it stops over level
        // ground: the last stretch before that is where the path is lowest.
        let (mut m, _) = deorbited(weights, -3_000.0, 0.0);
        let mut before_it = None;
        fly(&mut m, &mut brake(HOVER), (1, 1), level, |m, a| match a.status().doing {
            Doing::Waiting { burn_at } if burn_at - m.ut < 60.0 && before_it.is_none() => before_it = Some(m.clone()),
            _ => {}
        });
        let start = before_it.expect("it waited");
        let stop = gone(&m, Place::under(&start.body, start.at, start.ut));
        for before in [10_000.0, 5_000.0, 2_000.0, 1_000.0, 300.0] {
            let at = stop - before;
            // 400 m high, its sides at 1 in 5: steep for the Mun.
            let ridge = |x: f64, at: f64| (400.0 - (x - at).abs() / 5.0).max(0.0);
            let shapes: [(&str, &dyn Fn(f64) -> f64); 3] = [
                ("ridges", &|x| ridge(x, at).max(ridge(x, at + 6_000.0))),
                ("up a scarp", &|x| if x > at { 400.0 } else { 0.0 }),
                ("down a scarp", &|x| if x > at { -400.0 } else { 0.0 }),
            ];
            for (name, ground) in shapes {
                let mut m = start.clone();
                let mut a = brake(HOVER);
                let mut clear = f64::INFINITY;
                fly(&mut m, &mut a, (3, 8), ground, |m, _| clear = clear.min(height(m)));
                let of = format!("{weights} g, {name} {before} m before the stop");
                println!("{of}: {clear:.0} m clear, {:.0} m/s", m.given);
                assert!(!m.contact && clear > 0.0, "{of}: it hit");
                assert_hovering(&m, &a, HOVER, &of);
            }
        }
    }
}

/// Where a vessel weighs a tenth of its thrust its gimbals steer with little
/// of it, and lean from stop to stop for a torque that is nothing to its
/// wheels. That is not how its thrust stands: it hovers still, and comes
/// down in the time it takes.
#[test]
fn it_lands_on_a_tenth_of_its_thrust() {
    for weights in [2.0, 5.0, 9.4, 12.0] {
        for trim in [0.0, 0.02] {
            let mut m = in_space(weights);
            m.thrust_line = Vec3d::new(f64::sin(trim), 0.0, f64::cos(trim));
            m.stand_on(MOON, 0.02, 0.0);
            m.at += m.at.normalize() * 60.0;
            let mut a = Autopilot::new(vec![Program::Descend { speed: 1.0, onto: None }], Limits::default());
            let (from, mut turns) = (m.ut, 0.0f64);
            fly(&mut m, &mut a, (1, 2), level, |m, _| if m.ut > from + 10.0 { turns = turns.max(m.spin.norm()) });
            a.step(&m.state(), 0.0);
            let s = a.status();
            println!("{weights} weights, trim {trim}: {:.0} s, at most {turns:.3} rad/s, {:?}", m.ut - from, s.touchdown);
            assert_eq!(s.fault, None, "{weights} weights, trim {trim}: {s:?}");
            let t = s.touchdown.unwrap_or_else(|| panic!("{weights} weights, trim {trim}: {s:?}"));
            assert!((t.down - 1.0).abs() < 0.2 && t.foot_sideways < 0.1 && t.lean.to_degrees() < 1.0, "{weights} weights, trim {trim}: {t:?}");
        }
    }
}


/// What follows takes over from it: to a place near by, and down.
#[test]
fn the_landing_goes_on_from_it() {
    for weights in [3.0, 10.0] {
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut a = brake(100.0);
        fly(&mut m, &mut a, (1, 1), level, |_, _| {});
        // The same vessel again, with the rest of the flight known.
        let to = Place::under(&m.body, m.at, m.ut).offset(m.body.radius, 40.0, 30.0);
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut a = Autopilot::new(vec![Program::Brake { height: 100.0 }, Program::Translate { to }, Program::Descend { speed: 1.0, onto: Some(to) }], Limits::default());
        let from = m.ut;
        while !a.status().finished && m.ut < from + 7200.0 {
            let c = a.step(&m.state(), 0.0);
            m.send(c, 0);
            m.step();
        }
        let s = a.status();
        println!("{weights} g: {:.0} m/s, {:?}", m.given, s.touchdown);
        assert_eq!(s.fault, None, "{s:?}");
        let t = s.touchdown.expect("it landed");
        assert!((t.down - 1.0).abs() < 0.2 && t.sideways < 0.2 && t.off_place < 1.0, "{t:?}");
    }
}

/// An engine too weak to hold the vessel up over the ground, though it
/// could where the vessel is.
#[test]
fn an_engine_too_weak_is_a_fault() {
    for weights in [0.5, 0.95] {
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut a = brake(HOVER);
        let from = m.ut;
        while m.ut < from + 2.0 {
            let c = a.step(&m.state(), 0.0);
            m.send(c, 0);
            m.step();
        }
        assert_eq!(a.status().fault, Some(Fault::Thrust), "{weights}");
    }
}

/// A fall that full thrust straight up could not stop in five times
/// the height there is: the fault is said well before the ground.
#[test]
fn a_fall_nothing_can_stop_is_a_fault() {
    let mut m = in_space(3.0);
    let (up, high, falls) = (Vec3d::new(1.0, 0.0, 0.0), 1_000.0, 200.0);
    assert!(falls * falls / (2.0 * 2.0 * WEIGHT) > 5.0 * high);
    m.at = up * (MOON.radius + high);
    m.moving = up * -falls;
    m.q = model::upright(up);
    let from = m.ut;
    let mut a = brake(HOVER);
    let mut said = None;
    fly(&mut m, &mut a, (3, 8), level, |m, a| {
        if a.status().fault.is_some() {
            said.get_or_insert(m.ut - from);
        }
    });
    assert_eq!(a.status().fault, Some(Fault::Thrust));
    // Once it has been so for a second, the time an engine has to light.
    let said = said.expect("it was said before the end");
    assert!(said < 1.2, "said after {said} s");
}

/// Gently rising ground, 1 in 20, which it knows nothing of beforehand.
fn slope(x: f64) -> f64 {
    x / 20.0
}

/// A stage lit in the middle of the braking that is weaker than the one
/// planned on, or stronger. Wherever full thrust straight up would stop the
/// fall in half the height there is, it does not meet the ground; and what
/// it meets it has been feared for.
#[test]
fn it_is_saved_on_another_engine() {
    for first in [3.0, 10.0] {
        let (mut m, _) = deorbited(first, -10_000.0, 0.0);
        let mut a = brake(HOVER);
        let mut track = vec![];
        fly(&mut m, &mut a, (1, 1), level, |m, a| {
            if a.status().doing == Doing::Braking && m.tick % 1000 == 0 {
                track.push((m.clone(), a.clone()));
            }
        });
        let mut saved = 0;
        for next in [1.7, 3.0, 10.0] {
            for (ground, land) in [("level", level as fn(f64) -> f64), ("a slope", slope)] {
                for (m, a) in &track {
                    let (mut m, mut a) = (m.clone(), a.clone());
                    m.full_thrust = next * m.mass * WEIGHT;
                    let (high, over) = (height(&m), m.against_air());
                    let falls = -over.dot(m.at.normalize());
                    let takes = falls * falls / (2.0 * (next - 1.0) * WEIGHT);
                    let of = format!("{first} g, then {next} g at {high:.0} m and {:.0} m/s, over {ground}", over.norm());
                    fly(&mut m, &mut a, (3, 8), land, |_, _| {});
                    if takes < high / 2.0 {
                        assert_saved(&m, &a, HOVER, &of);
                        saved += 1;
                    }
                    if m.contact {
                        assert_eq!(a.status().fault, Some(Fault::Thrust), "{of}");
                    }
                    if next >= first && ground == "level" {
                        assert_eq!(a.status().fault, None, "{of}");
                    }
                }
            }
        }
        assert!(saved > 6, "{saved} is not much of a test");
    }
}

/// Begun long after it should have: a vessel that can stop its fall with
/// ease does, over level ground with no fault said, and over rising ground.
#[test]
fn it_is_saved_from_a_late_start() {
    for weights in [3.0, 10.0] {
        let (mut m, _) = deorbited(weights, -10_000.0, 0.0);
        let mut due = None;
        fly(&mut m, &mut brake(HOVER), (1, 1), level, |m, a| {
            if a.status().doing == Doing::Braking && due.is_none() {
                due = Some(m.clone());
            }
        });
        for late in [5.0, 15.0, 25.0] {
            let mut start = due.clone().expect("it braked");
            start.acting = Command::HANDS_OFF;
            start.coming.clear();
            let from = start.ut;
            while start.ut < from + late {
                start.step();
            }
            for (ground, land) in [("level", level as fn(f64) -> f64), ("a slope", slope)] {
                let (mut m, mut a) = (start.clone(), brake(HOVER));
                let mut clear = f64::INFINITY;
                fly(&mut m, &mut a, (3, 8), land, |m, _| clear = clear.min(height(m)));
                let of = format!("{weights} g, {late} s late over {ground}");
                println!("{of}: {clear:.0} m clear, {:.0} m/s, {:?}", m.given - start.given, a.status().fault);
                assert_saved(&m, &a, HOVER, &of);
                if ground == "level" {
                    assert_eq!(a.status().fault, None, "{of}");
                }
            }
        }
    }
}

/// Straight down on a pole, where nothing turns: no orbit at all. It says
/// when it will begin all the same, also while it still rises.
#[test]
fn a_fall_straight_down_is_foretold() {
    let up = Vec3d::new(0.0, 0.0, 1.0);
    for rises in [0.0, 50.0] {
        let mut m = in_space(3.0);
        m.at = up * (MOON.radius + 10_000.0);
        m.moving = up * rises;
        let mut a = brake(HOVER);
        let (mut said, mut began) = (None, None);
        fly(&mut m, &mut a, (1, 1), level, |m, a| match a.status().doing {
            Doing::Waiting { burn_at } => {
                said.get_or_insert(burn_at);
            }
            Doing::Braking => {
                began.get_or_insert(m.ut);
            }
            _ => {}
        });
        assert_hovering(&m, &a, HOVER, "a fall");
        let (said, began) = (said.expect("it waited"), began.expect("it braked"));
        assert!((said - began).abs() < 1.0, "said {said}, began {began}");
    }
}

/// The transfer stage's last propellant goes into the braking, or it has
/// none left when the program begins: the status says so until the next is
/// lit, 2 s later, and the lander brakes on. With nobody staging it is a fault after 5 s.
#[test]
fn it_goes_on_over_a_staging() {
    // 8.4 t under the lander's own engine.
    let transfer = Stage { mass: 8_400.0, dry: 8_400.0, com: Vec3d::new(0.01, 0.0, -4.0), lever: 3.0, ..LANDER };
    for left in [200.0, 0.0] {
        for stages in [true, false] {
            let (mut m, _) = deorbited(3.0, -10_000.0, 0.0);
            m.above = vec![Stage { dry: transfer.mass * (-left / transfer.exhaust).exp(), ..transfer }];
            m.stage();
            if stages {
                m.above = vec![LANDER];
            }
            let mut a = brake(HOVER);
            let (mut dry, mut fault, mut said) = (None, None, None);
            fly(&mut m, &mut a, (1, 1), level, |m, a| {
                if m.mass <= m.dry {
                    dry.get_or_insert(m.ut);
                }
                if a.status().fault.is_some() {
                    fault.get_or_insert(m.ut);
                }
                if a.status().spent {
                    assert!(dry.is_some(), "it was not dry");
                    let since = m.ut - *said.get_or_insert(m.ut);
                    if stages {
                        assert!(!m.above.is_empty(), "it is said of the first stage only");
                        if since >= 2.0 {
                            m.stage();
                        }
                    }
                } else if said.is_some() {
                    assert!(m.above.is_empty() && stages, "it is no longer said");
                }
            });
            let of = format!("{left} m/s left, staged: {stages}");
            let dry = dry.expect("it ran dry");
            if stages {
                assert!(m.above.is_empty(), "{of}: never said");
                assert_hovering(&m, &a, HOVER, &of);
            } else {
                assert_eq!(a.status().fault, Some(Fault::Thrust), "{of}");
                let waited = fault.unwrap() - dry;
                assert!((waited - 5.0).abs() < 0.1, "{of}: after {waited} s");
            }
        }
    }
}

/// From under its height and rising, as after a hop: it does not push
/// itself back down.
#[test]
fn from_a_hop_it_rises_to_its_height() {
    let mut m = in_space(3.0);
    m.stand_on(MOON, 0.1, 0.0);
    let up = m.at.normalize();
    m.at += up * 50.0;
    m.moving += up * 20.0;
    m.contact = false;
    let mut a = brake(HOVER);
    fly(&mut m, &mut a, (1, 1), level, |_, _| {});
    assert_hovering(&m, &a, HOVER, "hop");
}

/// A path that does not come down to the height is not one to brake on.
#[test]
fn a_path_that_misses_the_ground_is_refused() {
    let away = {
        let mut m = in_space(3.0);
        m.at = Vec3d::new(MOON.radius + ORBIT, 0.0, 0.0);
        m.moving = Vec3d::new(2_000.0, 10.0, 0.0);
        m
    };
    for m in [deorbited(3.0, 5_000.0, 0.0).0, away] {
        let mut a = brake(HOVER);
        assert_eq!(a.step(&m.state(), 0.0), Command::HANDS_OFF);
        assert_eq!(a.status().fault, Some(Fault::Maneuver));
    }
    for height in [f64::NAN, 0.0, -10.0] {
        assert_eq!(brake(height).status().fault, Some(Fault::Program));
    }
}
