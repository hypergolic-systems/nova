//! The autopilot flying a small rigid vessel (tests/model): the design's
//! promises (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md
//! §2, §3) without a server.

mod model;

use model::{Model, KERBIN, PAD};
use nova_autopilot::{plan, Autopilot, Command, Doing, Fault, Limits, Place, Program, Vec3d, VesselState};

/// Fly until finished, a step every `every` ticks, each command acting
/// `late` ticks after its state. `watch` sees every tick.
fn fly(m: &mut Model, a: &mut Autopilot, seconds: f64, every: u64, late: u64, mut watch: impl FnMut(&Model, &Autopilot, &Command)) {
    let end = m.ut + seconds;
    let mut command = Command::HANDS_OFF;
    while m.ut < end && !a.status().finished {
        if m.tick % every == 0 {
            command = a.step(&m.state(), late as f64 * model::DT);
            m.send(command, late);
        }
        m.step();
        watch(m, a, &command);
    }
}

fn hop(to: Place, height: f64, speed: f64) -> Vec<Program> {
    vec![Program::Climb { height }, Program::Translate { to }, Program::Descend { speed, onto: Some(to) }]
}

/// A fair landing (design §3, check 1), and within a metre of the place.
fn fair(a: &Autopilot, speed: f64) {
    let s = a.status();
    assert_eq!(s.fault, None, "{s:?}");
    assert!(s.finished, "{s:?}");
    let t = s.touchdown.expect("it touched down");
    assert!((t.down - speed).abs() < 0.2, "down at {} m/s, asked {speed}: {t:?}", t.down);
    assert!(t.sideways < 0.1 && t.foot_sideways < 0.1, "sideways: {t:?}");
    assert!(t.lean.to_degrees() < 1.0, "lean {}°: {t:?}", t.lean.to_degrees());
    assert!(t.off_place < 1.0, "{t:?}");
}

/// The design's first flight, for each touchdown speed of its table, with
/// inputs acting from one tick to a sixth of a second after their state,
/// the thrust line off the vessel's axis, and steps as sparse as the
/// harness's: a fair landing in the time there is fuel for, never leaning
/// beyond the limit.
#[test]
fn hops_and_lands_whatever_the_delay() {
    let to = PAD.offset(KERBIN.radius, 150.0, 80.0);
    for speed in [0.5, 1.0, 2.0] {
        for (every, late) in [(1, 1), (1, 4), (2, 8), (3, 8), (5, 6)] {
            for trim in [0.0f64, 1.5] {
                let mut m = Model::on_the_pad(trim.to_radians());
                let start = m.ut;
                let mut a = Autopilot::new(hop(to, 100.0, speed), Limits::default());
                let mut most = 0.0f64;
                fly(&mut m, &mut a, 200.0, every, late, |m, _, _| most = most.max(m.lean()));
                println!("speed {speed} every {every} late {late} trim {trim}: {:.0} s, lean {:.2}°, {:?}", m.ut - start, most.to_degrees(), a.status().touchdown);
                fair(&a, speed);
                assert!(most <= Limits::default().max_lean, "leaned {}° (every {every}, late {late}, trim {trim})", most.to_degrees());
                assert!(m.mass > m.dry, "it landed on what propellant it had");
            }
        }
    }
}

/// Other vessels and other flights than the first scenario's: light and
/// heavy, slender and squat, with little thrust to spare and with far too
/// much, near and far, standing taller. Nothing in the autopilot is about
/// one craft.
#[test]
fn any_vessel_that_can_hover_lands() {
    for mass in [900.0, 4100.0, 40_000.0] {
        for spare in [1.4, 3.0, 9.0] {
            for girth in [0.5, 2.0] {
                for (east, north, height) in [(0.0, 0.0, 10.0), (-15.0, 5.0, 20.0), (500.0, -300.0, 60.0)] {
                    let mut m = Model::on_the_pad(0.015);
                    let ut = m.ut;
                    m.mass = mass;
                    m.dry = mass * 0.4;
                    m.full_thrust = spare * mass * 9.81;
                    m.wheel = 0.05 * mass * girth;
                    m.inertia_per_kg = m.inertia_per_kg * girth;
                    let taller = girth;
                    m.foot.z -= taller;
                    m.at += m.at.normalize() * taller;
                    let to = PAD.offset(KERBIN.radius, east, north);
                    let mut a = Autopilot::new(hop(to, height, 1.0), Limits::default());
                    let mut most = 0.0f64;
                    fly(&mut m, &mut a, 400.0, 2, 5, |m, _, _| most = most.max(m.lean()));
                    println!("{mass} kg, thrust {spare} weights, girth {girth}, {east} {north}: {:.0} s, {:.2}°, {:?}", m.ut - ut, most.to_degrees(), a.status().touchdown);
                    fair(&a, 1.0);
                    assert!(most <= Limits::default().max_lean, "leaned {}°", most.to_degrees());
                }
            }
        }
    }
}

/// A delay that is not what the caller says it is, by 60 ms either way.
#[test]
fn a_wrong_delay_is_survived() {
    let to = PAD.offset(KERBIN.radius, 60.0, 0.0);
    for (said, real) in [(3, 6), (6, 3), (1, 4), (8, 5)] {
        let mut m = Model::on_the_pad(0.02);
        let mut a = Autopilot::new(hop(to, 30.0, 1.0), Limits::default());
        while m.ut < 700.0 && !a.status().finished {
            let c = a.step(&m.state(), said as f64 * model::DT);
            m.send(c, real);
            m.step();
        }
        fair(&a, 1.0);
    }
}

/// From the step that says contact on the command is hands off, exactly,
/// whatever the vessel then does, and before contact nothing pushes it
/// harder than its weight: a late flag does no harm.
#[test]
fn contact_cuts_everything_for_good() {
    let mut m = Model::on_the_pad(0.01);
    let mut a = Autopilot::new(vec![Program::Climb { height: 10.0 }, Program::Descend { speed: 1.0, onto: None }], Limits::default());
    let mut lift = vec![];
    fly(&mut m, &mut a, 200.0, 1, 4, |m, a, c| {
        if a.status().doing == Doing::Landing && m.state().height() < 0.3 {
            lift.push(c.throttle * m.full_thrust / (m.mass * 9.81));
        }
    });
    fair(&a, 1.0);
    assert!(!lift.is_empty() && lift.iter().all(|t| *t < 1.02), "thrust over weight: {lift:?}");
    let mut s = m.state();
    for k in 0..50 {
        // It bounces: no contact, moving, leaning.
        s.ut += 0.02;
        s.contact = k % 3 == 0;
        s.velocity += Vec3d::new(1.0, -1.0, 0.5);
        assert_eq!(a.step(&s, 0.08), Command::HANDS_OFF);
    }
}

/// Rest is hands off for its time, and the next program then begins.
#[test]
fn two_hops_with_a_rest_between() {
    let mut m = Model::on_the_pad(0.005);
    let mut flight = hop(PAD.offset(KERBIN.radius, 20.0, 0.0), 10.0, 0.5);
    flight.push(Program::Rest { seconds: 5.0 });
    flight.extend(hop(PAD, 10.0, 1.0));
    let mut a = Autopilot::new(flight, Limits::default());
    let (mut rested, mut first) = (0.0, None);
    fly(&mut m, &mut a, 300.0, 1, 3, |_, a, c| {
        if a.status().doing == Doing::Resting {
            rested += model::DT;
            first = first.or(a.status().touchdown);
            assert_eq!(*c, Command::HANDS_OFF);
        }
    });
    assert!((rested - 5.0).abs() < 0.05, "{rested}");
    assert!((first.expect("a first landing").down - 0.5).abs() < 0.2);
    fair(&a, 1.0);
}

/// The same states give the same bytes, a repeated state the same command
/// and nothing changed.
#[test]
fn the_same_inputs_give_the_same_bytes() {
    let run = |twice: bool| {
        let mut m = Model::on_the_pad(0.01);
        let mut a = Autopilot::new(hop(PAD.offset(KERBIN.radius, 30.0, 10.0), 20.0, 1.0), Limits::default());
        let mut out = vec![];
        while m.ut < 600.0 {
            let c = a.step(&m.state(), 0.08);
            if twice {
                assert_eq!(a.step(&m.state(), 0.12), c);
            }
            m.send(c, 4);
            m.step();
            out.push([c.pitch, c.yaw, c.roll, c.throttle].map(f64::to_bits));
        }
        out
    };
    assert_eq!(run(false), run(false));
    assert_eq!(run(false), run(true));
}

/// Commands are within the stick's range, and numbers, for any state.
#[test]
fn nothing_given_makes_it_panic_or_answer_nonsense() {
    let bad = [f64::NAN, f64::INFINITY, -f64::INFINITY, 0.0, -1.0, 1e300, 1e-300];
    let good = Model::on_the_pad(0.01).state();
    let spoil: Vec<fn(&mut VesselState, f64)> = vec![
        |s, x| s.ut = x,
        |s, x| s.position.x = x,
        |s, x| s.position = Vec3d::new(x, x, x),
        |s, x| s.velocity.y = x,
        |s, x| s.rotation[0] = x,
        |s, x| s.rotation = [x; 4],
        |s, x| s.angular_velocity.z = x,
        |s, x| s.mass = x,
        |s, x| s.centre_of_mass.x = x,
        |s, x| s.inertia.principal.x = x,
        |s, x| s.inertia.axes[3] = x,
        |s, x| s.control[3] = x,
        |s, x| s.thrust.z = x,
        |s, x| s.torque.positive[1] = x,
        |s, x| s.foot.z = x,
        |s, x| s.ground = x,
        |s, x| s.body.mu = x,
        |s, x| s.body.radius = x,
        |s, x| s.body.spin = x,
    ];
    let maneuver = |ut: f64, prograde: f64| plan::Maneuver { ut, prograde, normal: 0.0, radial: 0.0 };
    let flights = [
        hop(PAD, 10.0, 1.0),
        vec![Program::Climb { height: f64::NAN }],
        vec![Program::Translate { to: Place { latitude: f64::NAN, longitude: f64::INFINITY } }],
        vec![Program::Descend { speed: f64::NAN, onto: None }],
        vec![Program::Descend { speed: 0.0, onto: Some(Place { latitude: 9.0, longitude: 1e300 }) }],
        vec![Program::Rest { seconds: f64::NAN }],
        vec![Program::Execute { maneuver: maneuver(600.0, f64::NAN), exhaust_velocity: f64::NAN }],
        vec![Program::Execute { maneuver: maneuver(501.0, 1e300), exhaust_velocity: 3000.0 }],
    ];
    for flight in &flights {
        for f in &spoil {
            for x in bad {
                let mut a = Autopilot::new(flight.clone(), Limits::default());
                for k in 0..4 {
                    let mut s = good;
                    s.ut += 0.02 * k as f64;
                    s.contact = k == 0;
                    if k % 2 == 1 {
                        f(&mut s, x);
                    }
                    let c = a.step(&s, if k == 2 { x } else { 0.1 });
                    for v in [c.pitch, c.yaw, c.roll] {
                        assert!((-1.0..=1.0).contains(&v), "{c:?}");
                    }
                    assert!((0.0..=1.0).contains(&c.throttle), "{c:?}");
                }
            }
        }
    }
}

/// A short spell of unusable states repeats the last command; a second of
/// them, or a clock set back, is a fault and hands off for good.
#[test]
fn a_blind_autopilot_lets_go() {
    let start = || {
        let mut m = Model::on_the_pad(0.0);
        let mut a = Autopilot::new(vec![Program::Climb { height: 50.0 }], Limits::default());
        for _ in 0..100 {
            let c = a.step(&m.state(), 0.02);
            m.send(c, 1);
            m.step();
        }
        let c = a.step(&m.state(), 0.02);
        assert!(c.throttle > 0.0);
        (m, a, c)
    };
    let (m, mut a, last) = start();
    let mut s = m.state();
    s.mass = f64::NAN;
    s.ut += 0.1;
    assert_eq!(a.step(&s, 0.02), last);
    assert_eq!(a.status().fault, None);
    s.ut += 1.5;
    assert_eq!(a.step(&s, 0.02), Command::HANDS_OFF);
    assert_eq!(a.status().fault, Some(Fault::State));
    let mut well = m.state();
    well.ut += 3.0;
    assert_eq!(a.step(&well, 0.02), Command::HANDS_OFF);

    let (m, mut a, _) = start();
    let mut s = m.state();
    s.ut -= 100.0;
    assert_eq!(a.step(&s, 0.02), Command::HANDS_OFF);
    assert_eq!(a.status().fault, Some(Fault::State));
}

/// A flight that asks for what cannot be flown to never begins.
#[test]
fn nonsense_is_refused_whole() {
    let place = Place { latitude: f64::NAN, longitude: 0.0 };
    for program in [
        Program::Climb { height: -5.0 },
        Program::Translate { to: place },
        Program::Descend { speed: 0.0, onto: None },
        Program::Descend { speed: 1.0, onto: Some(place) },
    ] {
        let mut a = Autopilot::new(vec![Program::Climb { height: 50.0 }, program], Limits::default());
        assert_eq!(a.step(&Model::on_the_pad(0.0).state(), 0.02), Command::HANDS_OFF);
        assert_eq!(a.status().fault, Some(Fault::Program), "{program:?}");
    }
    let still = Limits { sideways_speed: 0.0, ..Limits::default() };
    assert_eq!(Autopilot::new(vec![], still).status().fault, Some(Fault::Program));
}

/// A vessel its engines cannot lift says so.
#[test]
fn too_little_thrust_is_a_fault() {
    let mut m = Model::on_the_pad(0.0);
    m.full_thrust = 30_000.0;
    let mut a = Autopilot::new(vec![Program::Climb { height: 50.0 }], Limits::default());
    fly(&mut m, &mut a, 5.0, 1, 1, |_, _, _| {});
    assert_eq!(a.status().fault, Some(Fault::Thrust));
}

/// A place is where the turning body has it, and `under` undoes
/// `direction`.
#[test]
fn places_turn_with_the_body() {
    for ut in [0.0, 5000.0, 1e7] {
        let p = Place::under(&KERBIN, PAD.direction(&KERBIN, ut) * 700_000.0, ut);
        assert!((p.latitude - PAD.latitude).abs() < 1e-9 && (p.longitude - PAD.longitude).abs() < 1e-8, "{p:?}");
    }
    let (a, b) = (PAD.direction(&KERBIN, 0.0), PAD.offset(KERBIN.radius, 300.0, 400.0).direction(&KERBIN, 0.0));
    assert!(((a - b).norm() * KERBIN.radius - 500.0).abs() < 0.01);
    assert!(b.z > a.z, "north is +Z");
    // Eastward is the way the ground goes.
    assert!(KERBIN.ground_velocity(a).dot(b - a) > 0.0);
}
