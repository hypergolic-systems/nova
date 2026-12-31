//! The way down from an orbit ([`way_down`]) and up to one ([`way_up`]),
//! flown beforehand: [`Program::Brake`] or [`Program::Ascend`] by its own
//! guidance, on a point that thrusts exactly where and as hard as it is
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

/// The vessel as a point, and the way it points.
struct Point {
    ut: f64,
    mass: f64,
    at: Vec3d,
    v: Vec3d,
    points: Vec3d,
}

impl Point {
    /// What the guidance is told of it, over ground `beneath` m above the
    /// body's radius.
    fn state(&self, body: &Body, lander: &Lander, beneath: f64) -> VesselState {
        let mass = self.mass;
        VesselState {
            ut: self.ut,
            body: *body,
            position: self.at,
            velocity: self.v,
            rotation: turned_to(self.points),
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
        }
    }

    /// Go on for [`STEP_S`] as `aim` asks. The change of velocity given, m/s.
    fn step(&mut self, body: &Body, lander: &Lander, aim: Aim) -> f64 {
        let mut push = 0.0;
        if let Aim::Thrust { direction, newtons, .. } = aim {
            (self.points, push) = (direction, newtons.clamp(0.0, lander.thrust) / self.mass);
        }
        let points = self.points;
        let pull = |at: Vec3d| body.gravity(at) + points * push;
        let half = self.v + pull(self.at) * (STEP_S / 2.0);
        self.at += half * STEP_S;
        self.v = half + pull(self.at) * (STEP_S / 2.0);
        self.mass *= (-push * STEP_S / lander.exhaust_velocity).exp();
        self.ut += STEP_S;
        push * STEP_S
    }
}

/// Fly [`Program::Brake`] to `height` from `orbit`, which `lander` is on at
/// `from` (UT), over `ground` (m above the body's radius). The error says
/// why it does not end in a hover.
pub fn way_down(body: &Body, orbit: &OrbitalElements, from: f64, lander: &Lander, height: f64, ground: impl Fn(Place) -> f64) -> Result<Way, String> {
    let mut guidance = Guidance::new(vec![Program::Brake { height }], Limits::default());
    let vector = |a: [f64; 3]| Vec3d::new(a[0], a[1], a[2]);
    let on_orbit = |ut| kepler::state_at(body.mu, orbit, ut).map(|(r, v)| (vector(r), vector(v))).ok_or("there is no such orbit");
    let (at, v) = on_orbit(from)?;
    let mut p = Point { ut: from, mass: lander.mass, at, v, points: v.normalize() * -1.0 };
    let mut way = Way { brakes: f64::NAN, from: f64::NAN, to: Place::under(body, at, from), ends: from, cost: 0.0, rises: 0.0, clears: f64::INFINITY };
    let mut lowest = f64::INFINITY;
    loop {
        way.to = Place::under(body, p.at, p.ut);
        let beneath = ground(way.to);
        let state = p.state(body, lander, beneath);
        let (up, ut) = (state.height(), p.ut);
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
            p.ut += ((burn_at - ut) / 2.0).max(STEP_S);
            (p.at, p.v) = on_orbit(p.ut)?;
            p.points = p.v.normalize() * -1.0;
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
        way.cost += p.step(body, lander, aim);
    }
}

/// A way up, to where it stops rising.
#[derive(Clone, Copy, Debug)]
pub struct Up {
    /// When the engine is cut.
    pub cut: f64,
    /// The propellant it takes to there, m/s.
    pub cost: f64,
    /// The most the ground beneath rises over where the vessel stood, as a
    /// share of how far the vessel has risen by then ([`share_risen`]).
    pub rises: f64,
}

impl Up {
    /// Whether the ground leaves the vessel room: it takes up no more than
    /// half of the vessel's height, and the vessel may fly lower than was
    /// flown here by the other half.
    pub fn is_clear(&self) -> bool {
        self.rises <= 0.5
    }
}

/// How far the ground under `s` rises over `stood` (the ground it left, m
/// above the body's radius), as a share of how far the vessel's foot has
/// risen over the same: 0 over ground no higher, 1 at the ground.
pub fn share_risen(s: &VesselState, stood: f64) -> f64 {
    let ground = s.ground - stood;
    if ground <= 0.0 { 0.0 } else { ground / (s.height() + ground) }
}

/// Fly [`Program::Ascend`] with no air, to `apoapsis` in the plane of
/// `inclination`, from standing at `from` at `ut`, over `ground` (m above the
/// body's radius), and on to the top of the coast after it. The error says
/// why it does not get there.
pub fn way_up(body: &Body, from: Place, ut: f64, lander: &Lander, apoapsis: f64, inclination: f64, ground: impl Fn(Place) -> f64) -> Result<Up, String> {
    let mut guidance = Guidance::new(vec![Program::Ascend { apoapsis, air: 0.0, inclination }], Limits::default());
    let (up, stood) = (from.direction(body, ut), ground(from));
    let at = up * (body.radius + stood + lander.stands);
    let mut p = Point { ut, mass: lander.mass, at, v: body.ground_velocity(at), points: up };
    let mut way = Up { cut: f64::NAN, cost: 0.0, rises: 0.0 };
    // The way to the top is less than half of an orbit lower, and so
    // quicker, than the round one there.
    let longest = std::f64::consts::TAU * (apoapsis.powi(3) / body.mu).sqrt();
    loop {
        if p.ut - ut > longest {
            return Err(format!("it does not come to a top within {longest:.0} s"));
        }
        let state = p.state(body, lander, ground(Place::under(body, p.at, p.ut)));
        // It stands on the ground to begin with.
        if p.ut > ut && state.height() <= 0.0 {
            return Err(format!("it meets the ground {:.0} s on, {:.0} m/s fast", p.ut - ut, state.ground_velocity().norm()));
        }
        way.rises = way.rises.max(share_risen(&state, stood));
        let mut aim = Aim::HandsOff;
        if way.cut.is_nan() {
            aim = guidance.step(&state, &state);
            if let Some(fault) = guidance.status().fault {
                return Err(format!("{fault:?} {:.0} s on", p.ut - ut));
            }
            if guidance.status().finished {
                way.cut = p.ut;
            }
        } else if p.at.dot(p.v) <= 0.0 {
            return Ok(way);
        }
        way.cost += p.step(body, lander, aim);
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

    /// Up to 20 km over the Mun from its equator, eastward unless said.
    fn up(inclination: f64, ground: impl Fn(Place) -> f64) -> Result<Up, String> {
        let body = falling().0;
        way_up(&body, Place { latitude: 0.0, longitude: 0.0 }, 0.0, &Lander { mass: 3_000.0, thrust: 60_000.0, ..lander(0.0) }, body.radius + 20_000.0, inclination, ground)
    }

    #[test]
    fn over_level_ground_the_way_up_is_clear_and_costs_what_it_must() {
        for high in [0.0, 1_300.0, -1_300.0] {
            let way = up(0.0, |_| high).unwrap();
            assert_eq!(way.rises, 0.0);
            assert!(way.is_clear());
            // To come up to 20 km takes least straight up and most level, an
            // ellipse's speed at its lowest point; and its weight on top for
            // as long as it burns.
            let body = falling().0;
            let (low, top) = (body.radius + high, body.radius + 20_000.0);
            let straight = (2.0 * body.mu * (1.0 / low - 1.0 / top)).sqrt();
            let level = (2.0 * body.mu * top / (low * (low + top))).sqrt();
            assert!(way.cost > straight && way.cost < level + body.mu / (low * low) * way.cut, "{straight} {way:?} {level}");
        }
    }

    /// A ridge across the way: how high it may be grows with how far off it
    /// is, and one that is on the other side is no matter.
    #[test]
    fn a_ridge_in_the_way_up_counts_by_the_height_it_is_passed_at() {
        let ridge = |from: f64, m: f64| move |p: Place| if (from..from + 2.0).contains(&p.longitude.to_degrees()) { m } else { 0.0 };
        let near = up(0.0, ridge(2.0, 500.0)).unwrap();
        assert!(near.rises > 0.0 && near.rises < 1.0, "{near:?}");
        // The lowest pass is where the ridge begins, and twice the ridge
        // takes up twice the share.
        let twice = up(0.0, ridge(2.0, 1_000.0)).unwrap();
        assert!((twice.rises - 2.0 * near.rises).abs() < 0.01, "{near:?} {twice:?}");
        let far = up(0.0, ridge(20.0, 500.0)).unwrap();
        assert!(far.rises < near.rises, "{far:?} {near:?}");
        let west = up(std::f64::consts::PI, ridge(2.0, 500.0)).unwrap();
        assert_eq!(west.rises, 0.0);
        assert!(up(0.0, ridge(0.5, 15_000.0)).is_err(), "into a wall");
    }

    /// An engine that is past the speed of escape before it can be cut.
    #[test]
    fn a_way_up_that_never_comes_to_a_top_is_none() {
        let body = falling().0;
        let strong = Lander { mass: 3_000.0, thrust: 3_000.0 * 50_000.0, ..lander(0.0) };
        assert!(way_up(&body, Place { latitude: 0.0, longitude: 0.0 }, 0.0, &strong, body.radius + 20_000.0, 0.0, |_| 0.0).is_err());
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
