//! How far round the body to turn a way down for it to end on the other kind
//! of ground: on land where it ended in the sea, in the sea where it ended on
//! land. A path turned round the axis, flown at the same time, passes over
//! the same places turned as far, so where it ends is known beforehand. Pure.

use super::site::Round;
use nova_autopilot::Place;
use nova_terrain::math::{cross, dot, length, V};
use std::f64::consts::{PI, TAU};

/// The ground is looked at this often over the margin, m: thousands of looks
/// at any place taken. What is narrower than this may be missed, and
/// is a small share of what the vessel can come down on there.
const EVERY_M: f64 = 250.0;

/// The ground to end on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Sea,
    /// No higher than this over the sea, m.
    Land { highest: f64 },
}

impl Kind {
    fn is(self, height: f64) -> bool {
        match self {
            Kind::Sea => height <= 0.0,
            Kind::Land { highest } => height > 0.0 && height <= highest,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Turn {
    /// Eastward, rad.
    pub angle: f64,
    pub to: Place,
}

/// The first turn eastward that takes `from` to a place all of `kind` for
/// `margin` m round. `ground` is how high it is over the sea in a direction
/// fixed to the body, of `radius`: below 0 under water. The turns tried are
/// the margin apart, over the ground.
pub fn first(from: Place, kind: Kind, margin: f64, radius: f64, ground: impl Fn(V) -> f64) -> Result<Turn, String> {
    let step = margin / (radius * from.latitude.cos());
    let turns = 1..=(TAU / step) as usize;
    turns
        .map(|k| k as f64 * step)
        .map(|angle| Turn { angle, to: Place { longitude: (from.longitude + angle + PI).rem_euclid(TAU) - PI, ..from } })
        .find(|t| all_round(direction(t.to), margin, radius, |at| kind.is(ground(at))))
        .ok_or_else(|| format!("nowhere all the way round, {:.1} degrees north, is there {kind:?} for {:.0} km about, looked for every {:.1} degrees", from.latitude.to_degrees(), margin / 1e3, step.to_degrees()))
}

/// Whether `holds` at a place and wherever it is looked at within `margin` m.
fn all_round(at: V, margin: f64, radius: f64, holds: impl Fn(V) -> bool) -> bool {
    let round = Round::new(at, radius);
    let rings = (margin / EVERY_M).ceil() as usize;
    holds(at)
        && (1..=rings).all(|i| {
            let far = margin * i as f64 / rings as f64;
            let looks = (TAU * far / EVERY_M).ceil() as usize;
            (0..looks).all(|k| holds(round.away(far, k as f64 / looks as f64)))
        })
}

/// How far apart two places are over the ground, m.
pub fn apart(a: Place, b: Place, radius: f64) -> f64 {
    let (a, b) = (direction(a), direction(b));
    let across = length(cross(a, b));
    radius * across.atan2(dot(a, b))
}

fn direction(p: Place) -> V {
    let ((sl, cl), (so, co)) = (p.latitude.sin_cos(), p.longitude.sin_cos());
    [cl * co, cl * so, sl]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADIUS: f64 = 600e3;
    const MARGIN: f64 = 20e3;
    const LAND: Kind = Kind::Land { highest: 2e3 };

    /// Ground that is `height` between two longitudes, degrees, and else what
    /// it was.
    fn with(from: f64, to: f64, height: f64, else_: impl Fn(V) -> f64) -> impl Fn(V) -> f64 {
        move |d| if (from..to).contains(&d[1].atan2(d[0]).to_degrees()) { height } else { else_(d) }
    }

    fn turned(kind: Kind, ground: impl Fn(V) -> f64) -> Result<f64, String> {
        let from = Place { latitude: 0.0, longitude: 0.0 };
        let t = first(from, kind, MARGIN, RADIUS, ground)?;
        assert!((t.to.longitude - t.angle).abs() < 1e-12 && t.to.latitude == 0.0, "{t:?}");
        Ok(t.angle.to_degrees())
    }

    /// The margin as an angle, degrees.
    fn margin() -> f64 {
        (MARGIN / RADIUS).to_degrees()
    }

    /// The first turn whose whole margin is between two longitudes: found
    /// within one step of where it could be.
    fn in_reach(turn: f64, from: f64) -> bool {
        (from + margin() - 1e-9..=from + 2.0 * margin() + 1e-9).contains(&turn)
    }

    #[test]
    fn from_the_sea_it_goes_well_onto_the_first_land() {
        let turn = turned(LAND, with(30.0, 60.0, 500.0, with(90.0, 120.0, 500.0, |_| -3e3))).unwrap();
        assert!(in_reach(turn, 30.0), "{turn}");
    }

    #[test]
    fn from_land_it_goes_well_out_to_the_first_sea() {
        let turn = turned(Kind::Sea, with(40.0, 80.0, -50.0, |_| 700.0)).unwrap();
        assert!(in_reach(turn, 40.0), "{turn}");
    }

    #[test]
    fn a_narrow_island_is_passed_over() {
        // Not as wide as the margin on both sides of any place.
        let island = |d: V| with(20.0, 20.0 + 1.8 * margin(), 500.0, |_| -3e3)(d);
        let turn = turned(LAND, with(70.0, 100.0, 500.0, island)).unwrap();
        assert!(in_reach(turn, 70.0), "{turn}");
        // As is a sea with an island in reach.
        let turn = turned(Kind::Sea, |d| if d[1].atan2(d[0]).to_degrees() < 50.0 { with(20.0, 20.5, 500.0, with(17.0, 23.0, -10.0, |_| 500.0))(d) } else { -10.0 }).unwrap();
        assert!(in_reach(turn, 50.0), "{turn}");
    }

    #[test]
    fn high_ground_is_passed_over_and_so_is_ground_beside_it() {
        let peak = |d: V| with(30.0, 40.0, 2_500.0, with(25.0, 30.0, 500.0, |_| -3e3))(d);
        let lone = with(25.0 + 1.5 * margin(), 30.0, 2_500.0, peak);
        let turn = turned(LAND, with(70.0, 100.0, 500.0, lone)).unwrap();
        assert!(in_reach(turn, 70.0), "{turn}");
    }

    #[test]
    fn where_there_is_none_all_the_way_round_it_says_so() {
        let why = turned(LAND, |_| -3e3).unwrap_err();
        assert!(why.contains("round"), "{why}");
        assert!(turned(Kind::Sea, |_| 10.0).is_err());
        // Where it came from is no turn.
        assert!(turned(LAND, with(-1.3 * margin(), 1.3 * margin(), 500.0, |_| -3e3)).is_err());
    }

    #[test]
    fn places_are_as_far_apart_as_the_way_between_them() {
        let p = |latitude: f64, longitude: f64| Place { latitude: latitude.to_radians(), longitude: longitude.to_radians() };
        let degree = RADIUS * 1f64.to_radians();
        assert!((apart(p(0.0, 179.5), p(0.0, -179.5), RADIUS) - degree).abs() < 1e-6);
        assert!((apart(p(60.0, 10.0), p(61.0, 10.0), RADIUS) - degree).abs() < 1e-6);
    }
}
