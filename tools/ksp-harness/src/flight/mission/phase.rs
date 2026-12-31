//! The phases of a mission, and which of them a world can begin.

use anyhow::{Context, Result};
use nova_autopilot::Vec3d;
use nova_server::trajectory::Trajectory;
use nova_server::world::{atmosphere_depth, Orbit};
use nova_sim::{kepler, Ephemeris};

/// In the order they are flown. Each begins from a save of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Phase {
    /// From the pad to an orbit clear of the air.
    Ascent,
    /// Onto a path that meets the Mun.
    Transfer,
    /// Into a low orbit of the Mun.
    Capture,
    /// Down onto its legs.
    Landing,
    /// Standing there through a warp.
    Stay,
    /// Off the Mun, onto a path that comes down into Kerbin's air.
    Return,
    /// Down under its parachute.
    Home,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Ascent => "ascent",
            Phase::Transfer => "transfer",
            Phase::Capture => "capture",
            Phase::Landing => "landing",
            Phase::Stay => "stay",
            Phase::Return => "return",
            Phase::Home => "home",
        }
    }

    /// The name of the save it begins with.
    pub fn save(self) -> String {
        format!("mission-{}", self.name())
    }

    /// Whether it is flown by burning engines above the air: a stay is not,
    /// and the way home is a fall.
    pub fn burns(self) -> bool {
        !matches!(self, Phase::Stay | Phase::Home)
    }

    /// What a vessel must be doing for it to begin.
    fn wants(self) -> &'static str {
        match self {
            Phase::Ascent => "standing on Kerbin",
            Phase::Transfer => "in an orbit of Kerbin clear of its air",
            Phase::Capture => "on a path that meets the Mun",
            Phase::Landing => "in an orbit of the Mun clear of its ground",
            Phase::Stay | Phase::Return => "standing on the Mun",
            Phase::Home => "on a path that comes down into Kerbin's air",
        }
    }
}

/// Where a vessel is and where that takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    Standing,
    Flying {
        /// Above the body's radius, m; the apoapsis infinite for a path that
        /// leaves.
        periapsis: f64,
        apoapsis: f64,
        /// It comes to the Mun before anything else (or falls toward it now,
        /// from outside).
        meets_mun: bool,
        /// Its path round Kerbin, now or after the Mun, dips into the air.
        meets_air: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub vessel: String,
    pub body: String,
    pub is: Where,
}

const HOME: &str = "Kerbin";
const MUN: &str = "Mun";

impl Found {
    /// The phases a mission can go on with from here.
    pub fn begins(&self) -> &'static [Phase] {
        match (self.body.as_str(), self.is) {
            (HOME, Where::Standing) => &[Phase::Ascent],
            (MUN, Where::Standing) => &[Phase::Stay, Phase::Return],
            // A path past the Mun may well come back into the air: the Mun
            // is first.
            (HOME | MUN, Where::Flying { meets_mun: true, .. }) => &[Phase::Capture],
            (HOME | MUN, Where::Flying { meets_air: true, .. }) => &[Phase::Home],
            (HOME, Where::Flying { apoapsis, .. }) if apoapsis.is_finite() => &[Phase::Transfer],
            (MUN, Where::Flying { periapsis, apoapsis, .. }) if apoapsis.is_finite() && periapsis > 0.0 => &[Phase::Landing],
            _ => &[],
        }
    }

    /// Whether `phase` can begin here; if not, why, for a person.
    pub fn fits(&self, phase: Phase) -> Result<(), String> {
        let begins = self.begins();
        if begins.contains(&phase) {
            return Ok(());
        }
        let could = match begins {
            [] => "no phase of the mission begins there".to_string(),
            some => format!("that is where the {} begins", some.iter().map(|p| p.name()).collect::<Vec<_>>().join(" or the ")),
        };
        Err(format!("the {} cannot begin here: it needs a vessel {}, and {self}; {could}", phase.name(), phase.wants()))
    }
}

impl std::fmt::Display for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is ", self.vessel)?;
        match self.is {
            Where::Standing => write!(f, "standing on {}", self.body),
            Where::Flying { periapsis, apoapsis, meets_mun, meets_air } => {
                if apoapsis.is_finite() {
                    write!(f, "in an orbit of {} from {:.1} to {:.1} km up", self.body, periapsis / 1e3, apoapsis / 1e3)?;
                } else {
                    write!(f, "on a path away from {} whose lowest point is {:.1} km up", self.body, periapsis / 1e3)?;
                }
                match (meets_mun, meets_air) {
                    (true, _) => write!(f, ", which meets the Mun"),
                    (_, true) => write!(f, ", which comes down into Kerbin's air"),
                    _ => Ok(()),
                }
            }
        }
    }
}

/// Where a vessel at `r` and `v` about `body` is going, m and m/s.
pub fn flying(bodies: &Ephemeris, body: &nova_sim::Body, r: Vec3d, v: Vec3d, ut: f64) -> Result<Where> {
    let named = |name: &str| bodies.bodies().iter().find(|b| b.name == name).with_context(|| format!("there is no {name}"));
    let (kerbin, mun) = (named(HOME)?, named(MUN)?);
    let orbit = kepler::from_state(body.mu, [r.x, r.y, r.z], [v.x, v.y, v.z], ut).context("the vessel is on no orbit")?;
    let mut path = Trajectory::new(bodies, Orbit { body: body.id.0, elements: orbit }, ut);
    path.extend(bodies, ut);
    let falls_to_mun = body.id == mun.id && !kepler::closed(&orbit) && r.dot(v) < 0.0;
    let air = kerbin.radius + atmosphere_depth(kerbin);
    // Its first way down into the air. The path goes on as if there were
    // none, and may well meet the Mun after it.
    let dips = path.patches.iter().find_map(|p| {
        let down = kepler::radius_crossing(kerbin.mu, &p.orbit.elements, air, false, p.start);
        down.filter(|ut| p.orbit.body == kerbin.id.0 && *ut < p.end)
    });
    let mun_at = path.patches.iter().skip(1).find(|p| p.orbit.body == mun.id.0).map(|p| p.start);
    Ok(Where::Flying {
        periapsis: kepler::periapsis(&orbit) - body.radius,
        apoapsis: kepler::apoapsis(&orbit) - body.radius,
        meets_mun: falls_to_mun || mun_at.is_some_and(|at| dips.is_none_or(|ut| at < ut)),
        meets_air: path.patches.iter().any(|p| p.orbit.body == kerbin.id.0 && kepler::periapsis(&p.orbit.elements) < air),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::ValueEnum;

    fn found(body: &str, is: Where) -> Found {
        Found { vessel: "Mun Rocket".into(), body: body.into(), is }
    }

    fn path(periapsis: f64, apoapsis: f64, meets_mun: bool, meets_air: bool) -> Where {
        Where::Flying { periapsis, apoapsis, meets_mun, meets_air }
    }

    /// Where each phase ends is where the next begins, and no other does.
    #[test]
    fn a_mission_passes_through_each_phase_in_turn() {
        let away = f64::INFINITY;
        let way = [
            (found("Kerbin", Where::Standing), vec![Phase::Ascent]),
            (found("Kerbin", path(99e3, 101e3, false, false)), vec![Phase::Transfer]),
            (found("Kerbin", path(100e3, 11_500e3, true, false)), vec![Phase::Capture]),
            (found("Mun", path(30e3, away, true, false)), vec![Phase::Capture]),
            (found("Mun", path(15e3, 16e3, false, false)), vec![Phase::Landing]),
            (found("Mun", Where::Standing), vec![Phase::Stay, Phase::Return]),
            (found("Mun", path(10e3, away, false, true)), vec![Phase::Home]),
            (found("Kerbin", path(35e3, 11_500e3, false, true)), vec![Phase::Home]),
        ];
        for (f, can) in way {
            for phase in Phase::value_variants() {
                assert_eq!(f.fits(*phase).is_ok(), can.contains(phase), "{f}: {phase:?}");
            }
        }
    }

    #[test]
    fn a_free_return_meets_the_mun_first() {
        assert_eq!(found("Kerbin", path(100e3, 11_500e3, true, true)).begins(), [Phase::Capture]);
    }

    #[test]
    fn a_save_of_another_phase_is_refused_by_name() {
        let why = found("Kerbin", path(99e3, 101e3, false, false)).fits(Phase::Landing).unwrap_err();
        for said in ["the landing cannot begin", "in an orbit of the Mun", "Mun Rocket", "in an orbit of Kerbin from 99.0 to 101.0 km", "the transfer begins"] {
            assert!(why.contains(said), "{said:?} is not in: {why}");
        }
        let why = found("Duna", Where::Standing).fits(Phase::Ascent).unwrap_err();
        assert!(why.contains("standing on Duna") && why.contains("no phase"), "{why}");
    }

    fn begins(body: &str, r: Vec3d, v: Vec3d) -> &'static [Phase] {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let at = bodies.bodies().iter().find(|b| b.name == body).unwrap();
        Found { vessel: "It".into(), body: body.into(), is: flying(&bodies, at, r, v, 0.0).unwrap() }.begins()
    }

    /// From low orbit to the Mun's distance: which way it leaves decides
    /// whether the Mun is there, and that alone tells the transfer from the
    /// capture.
    #[test]
    fn only_a_path_that_meets_the_mun_begins_the_capture() {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let get = |name: &str| bodies.bodies().iter().find(|b| b.name == name).unwrap().clone();
        let (mu, far) = (get("Kerbin").mu, get("Mun").orbit.unwrap().semi_major_axis);
        let low = 700e3;
        let speed = (mu * (2.0 / low - 2.0 / (low + far))).sqrt();
        let ways = (0..36).map(|i| {
            let (s, c) = (f64::from(i) * std::f64::consts::TAU / 36.0).sin_cos();
            begins("Kerbin", Vec3d::new(c, s, 0.0) * low, Vec3d::new(-s, c, 0.0) * speed)
        });
        let ways: Vec<_> = ways.collect();
        assert!(ways.contains(&&[Phase::Capture][..]) && ways.contains(&&[Phase::Transfer][..]), "{ways:?}");
        let round = (mu / low).sqrt();
        assert_eq!(begins("Kerbin", Vec3d::new(low, 0.0, 0.0), Vec3d::new(0.0, round, 0.0)), [Phase::Transfer]);
    }

    /// On its way down from the Mun's distance into the air, wherever the Mun
    /// is when it would be out there again: the air is first.
    #[test]
    fn a_path_down_into_the_air_begins_home_though_the_mun_is_beyond() {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let get = |name: &str| bodies.bodies().iter().find(|b| b.name == name).unwrap().clone();
        let (kerbin, mun) = (get("Kerbin"), get("Mun"));
        let (high, low) = (0.7 * mun.orbit.unwrap().semi_major_axis, kerbin.radius + 30e3);
        let far = mun.orbit.unwrap().semi_major_axis;
        let speed = |r: f64| (kerbin.mu * (2.0 / r - 2.0 / (low + far))).sqrt();
        let across = speed(low) * low / high;
        let down = (speed(high).powi(2) - across.powi(2)).sqrt();
        for i in 0..36 {
            let (s, c) = (f64::from(i) * std::f64::consts::TAU / 36.0).sin_cos();
            let (out, along) = (Vec3d::new(c, s, 0.0), Vec3d::new(-s, c, 0.0));
            let begins = begins("Kerbin", out * high, along * across - out * down);
            // Or the Mun is in the way.
            assert!(begins == [Phase::Home] || begins == [Phase::Capture] && close(&bodies, &mun, out * high), "{i}: {begins:?}");
        }
    }

    /// Within twice the Mun's sphere of it now.
    fn close(bodies: &Ephemeris, mun: &nova_sim::Body, at: Vec3d) -> bool {
        let (m, _) = nova_server::trajectory::body_state(bodies, mun, 0.0);
        (Vec3d::new(m[0], m[1], m[2]) - at).norm() < 2.0 * mun.soi_radius
    }

    #[test]
    fn at_the_mun_it_is_captured_coming_and_goes_home_leaving() {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let mun = bodies.bodies().iter().find(|b| b.name == "Mun").unwrap();
        let low = mun.radius + 20e3;
        assert_eq!(begins("Mun", Vec3d::new(low, 0.0, 0.0), Vec3d::new(0.0, (mun.mu / low).sqrt(), 0.0)), [Phase::Landing]);
        // Near its edge, against the Mun's own way round Kerbin and as fast,
        // it stops over Kerbin and falls.
        let (at, way) = nova_server::trajectory::body_state(&bodies, mun, 0.0);
        let (at, way) = (Vec3d::new(at[0], at[1], at[2]).normalize(), Vec3d::new(way[0], way[1], way[2]));
        let edge = way.normalize() * (-0.9 * mun.soi_radius) + at * 10e3;
        assert_eq!(begins("Mun", edge, way * -1.0), [Phase::Home]);
        assert_eq!(begins("Mun", edge, way), [Phase::Capture]);
    }
}
