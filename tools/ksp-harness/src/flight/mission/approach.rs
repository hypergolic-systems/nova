//! The way down from an orbit, flown beforehand: [`Program::Brake`] by its
//! own guidance, on a point that thrusts exactly where and as hard as it is
//! asked to, over the ground there will be. It says where the way ends and
//! what it passes over, which the program itself does not know as it flies.
//! Pure.

use nova_autopilot::{Aim, Body, Doing, Guidance, Inertia, Limits, Place, Program, Torque, Vec3d, VesselState};
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;

/// The vessel, as far as it matters here.
#[derive(Clone, Copy, Debug)]
pub struct Lander {
    pub mass: f64,
    /// Of the engines lit, together at full throttle, N, and their exhaust
    /// velocity, m/s.
    pub thrust: f64,
    pub exhaust_velocity: f64,
    /// Its centre of mass above its foot, m.
    pub stands: f64,
}

/// A way down, to where it hovers.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    /// When the braking begins, UT, and how high then, m over the ground.
    pub brakes: f64,
    pub from: f64,
    /// Where and when it ends.
    pub to: Place,
    pub ends: f64,
    /// The propellant it takes, m/s.
    pub cost: f64,
    /// The most the ground beneath the braking rises over any it has
    /// crossed before, m: what [`Program::Brake`] asks to be less than its
    /// height.
    pub rises: f64,
    /// The nearest the vessel's foot comes to the ground, m.
    pub clears: f64,
}

impl Way {
    /// Whether the ground leaves [`Program::Brake`] to `height` the room it
    /// asks for, and as much again: half its height for the ground to rise
    /// by, and half for the vessel to come by lower than was flown here.
    pub fn is_clear(&self, height: f64) -> bool {
        self.rises <= height / 2.0 && self.clears >= height / 2.0
    }
}

/// A step of the braking, s: some 50 m of the way at its fastest, which is
/// finer than anything that rises by hundreds.
const STEP_S: f64 = 0.1;
/// A braking from an orbit of the Mun takes two minutes, and what is no
/// nearer its end after this long is not coming down, s.
const LONGEST_S: f64 = 1_000.0;

/// Fly [`Program::Brake`] to `height` from `orbit`, which `lander` is on at
/// `from` (UT), over `ground` (m above the body's radius). The error says
/// why it does not end in a hover.
pub fn way_down(body: &Body, orbit: &OrbitalElements, from: f64, lander: &Lander, height: f64, ground: impl Fn(Place) -> f64) -> Result<Way, String> {
    let mut guidance = Guidance::new(vec![Program::Brake { height }], Limits::default());
    let vector = |a: [f64; 3]| Vec3d::new(a[0], a[1], a[2]);
    let on_orbit = |ut| kepler::state_at(body.mu, orbit, ut).map(|(r, v)| (vector(r), vector(v))).ok_or("there is no such orbit");
    let (mut ut, mut mass) = (from, lander.mass);
    let (mut at, mut v) = on_orbit(ut)?;
    let mut points = v.normalize() * -1.0;
    let mut way = Way { brakes: f64::NAN, from: f64::NAN, to: Place::under(body, at, ut), ends: ut, cost: 0.0, rises: 0.0, clears: f64::INFINITY };
    let mut lowest = f64::INFINITY;
    loop {
        way.to = Place::under(body, at, ut);
        let beneath = ground(way.to);
        let state = VesselState {
            ut,
            body: *body,
            position: at,
            velocity: v,
            rotation: turned_to(points),
            angular_velocity: Vec3d::ZERO,
            mass,
            centre_of_mass: Vec3d::ZERO,
            inertia: Inertia { principal: Vec3d::new(mass, mass, mass), axes: [0.0, 0.0, 0.0, 1.0] },
            control: [0.0, 0.0, 0.0, 1.0],
            thrust: Vec3d::new(0.0, 0.0, lander.thrust),
            torque: Torque::default(),
            foot: Vec3d::new(0.0, 0.0, -lander.stands),
            ground: beneath,
            contact: false,
        };
        let up = state.height();
        if up <= 0.0 {
            return Err(format!("it meets the ground at {ut:.0} s, {:.0} m/s fast", state.ground_velocity().norm()));
        }
        let aim = guidance.step(&state, &state);
        let status = guidance.status();
        if let Some(fault) = status.fault {
            return Err(format!("{fault:?} at {ut:.0} s, {up:.0} m up at {:.0} m/s", state.ground_velocity().norm()));
        }
        way.ends = ut;
        way.clears = way.clears.min(up);
        if status.finished {
            return Ok(way);
        }
        if let Doing::Waiting { burn_at } = status.doing {
            // Halfway there and looked at again, as the runner warps to it.
            ut += ((burn_at - ut) / 2.0).max(STEP_S);
            (at, v) = on_orbit(ut)?;
            points = v.normalize() * -1.0;
            continue;
        }
        if way.brakes.is_nan() {
            (way.brakes, way.from) = (ut, up);
        }
        if ut - way.brakes > LONGEST_S {
            return Err(format!("it does not come to a hover within {LONGEST_S} s"));
        }
        lowest = lowest.min(beneath);
        way.rises = way.rises.max(beneath - lowest);
        let mut push = 0.0;
        if let Aim::Thrust { direction, newtons, .. } = aim {
            (points, push) = (direction, newtons.clamp(0.0, lander.thrust) / mass);
        }
        let pull = |at: Vec3d| body.gravity(at) + points * push;
        let half = v + pull(at) * (STEP_S / 2.0);
        at += half * STEP_S;
        v = half + pull(at) * (STEP_S / 2.0);
        mass *= (-push * STEP_S / lander.exhaust_velocity).exp();
        way.cost += push * STEP_S;
        ut += STEP_S;
    }
}

/// The rotation that takes +Z to `to`, a unit vector, the short way.
fn turned_to(to: Vec3d) -> [f64; 4] {
    let axis = Vec3d::new(-to.y, to.x, 0.0);
    let w = 1.0 + to.z;
    let n = (axis.dot(axis) + w * w).sqrt();
    if n < 1e-9 { [1.0, 0.0, 0.0, 0.0] } else { [axis.x / n, axis.y / n, 0.0, w / n] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_autopilot::plan;

    const HEIGHT: f64 = 500.0;

    /// The Mun, and a path from 30 km over it into the ground.
    fn falling() -> (Body, OrbitalElements) {
        let mun = nova_sim::fixtures::kerbol_bodies().into_iter().find(|b| b.name == "Mun").unwrap();
        let r = mun.radius + 30_000.0;
        let round = kepler::from_state(mun.mu, [r, 0.0, 0.0], [0.0, (mun.mu / r).sqrt(), 0.0], 0.0).unwrap();
        let leave = plan::correct_periapsis(mun.mu, &round, mun.radius - 10_000.0, 0.0).unwrap();
        (Body::of(&mun), leave.after(mun.mu, &round).unwrap())
    }

    /// One that pushes at `accel` m/s² at first.
    fn lander(accel: f64) -> Lander {
        Lander { mass: 7_000.0, thrust: 7_000.0 * accel, exhaust_velocity: 3_400.0, stands: 3.0 }
    }

    fn down(accel: f64, ground: impl Fn(Place) -> f64) -> Result<Way, String> {
        let (body, orbit) = falling();
        way_down(&body, &orbit, 0.0, &lander(accel), HEIGHT, ground)
    }

    #[test]
    fn over_level_ground_it_ends_in_a_hover_and_nothing_rises() {
        let way = down(5.0, |_| 0.0).unwrap();
        assert_eq!(way.rises, 0.0);
        assert!(way.is_clear(HEIGHT) && way.clears > HEIGHT - 5.0, "{way:?}");
        assert!(way.brakes > 0.0 && way.ends > way.brakes && way.from > HEIGHT, "{way:?}");
        // No less than the speed it falls with, and the weight it holds up
        // besides.
        assert!((550.0..700.0).contains(&way.cost), "{way:?}");
        // It is the same ground however high, but for the farther way down.
        let low = down(5.0, |_| -2_000.0).unwrap();
        assert_eq!(low.rises, 0.0);
        assert!(low.is_clear(HEIGHT) && low.ends > way.ends, "{low:?}");
    }

    /// What counts is how far the ground rises over any it crossed since
    /// the braking began, not how high it is nor what lies before or after.
    #[test]
    fn ground_that_rises_is_measured_from_the_lowest_crossed() {
        let level = down(5.0, |_| 0.0).unwrap();
        let (body, orbit) = falling();
        let (r, _) = kepler::state_at(body.mu, &orbit, level.brakes).unwrap();
        let begins = Place::under(&body, Vec3d::new(r[0], r[1], r[2]), level.brakes).longitude;
        let way = level.to.longitude - begins;
        // From so far along the braking to so far, as a share of it, `m` up.
        let step = |a: f64, b: f64, m: f64| move |p: Place| if (a..b).contains(&((p.longitude - begins) / way)) { m } else { 0.0 };
        for (m, clear) in [(200.0, true), (300.0, false)] {
            let over = down(5.0, step(0.5, 0.7, m)).unwrap();
            assert!((over.rises - m).abs() < 1e-9, "{over:?}");
            assert_eq!(over.is_clear(HEIGHT), clear, "{over:?}");
            // A hollow is no better than a hill of its depth beyond it.
            let hollow = down(5.0, step(0.5, 0.7, -m)).unwrap();
            assert!((hollow.rises - m).abs() < 1e-9 && hollow.is_clear(HEIGHT) == clear, "{hollow:?}");
            let before = down(5.0, step(-2.0, -0.5, m)).unwrap();
            assert_eq!(before.rises, 0.0, "{before:?}");
        }
    }

    #[test]
    fn a_way_that_ends_in_the_ground_is_none() {
        let level = down(5.0, |_| 0.0).unwrap();
        let wall = |p: Place| if p.longitude > level.to.longitude - 0.01 { 6_000.0 } else { 0.0 };
        assert!(down(5.0, wall).is_err());
        // Hardly more than its weight.
        assert!(down(1.7, |_| 0.0).is_err());
    }
}
