//! How far round the body to turn a way down for it to end on the other kind
//! of ground: on land where it ended in the sea, in the sea where it ended on
//! land. A path turned round the axis, flown at the same time, passes over
//! the same places turned as far, so where it ends is known beforehand. Pure.

use super::site::Round;
use nova_autopilot::Place;
use nova_terrain::math::{cross, dot, length, V};
use std::f64::consts::{PI, TAU};
use std::ops::Range;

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

/// The turns eastward of a path about the axis, rad, that keep it out of a
/// sphere it does not turn with: `looks` are places of the vessel and, at the
/// same moments, of the sphere's middle, m from the body's; `sphere` is its
/// radius. They run from past the sphere, where it is ahead, round to it on
/// the other side, or to where they began.
/// `None` if there is a moment at which no turn does.
///
/// Turned, a place's distance from the sphere's middle goes with the cosine
/// of the angle between the two about the axis, and so it is in the sphere
/// for one stretch of turns, the same to either side of the middle.
pub fn clear_of(looks: &[(V, V)], sphere: f64) -> Option<Range<f64>> {
    let mut clear = 0.0..TAU;
    for (at, middle) in looks {
        let out = |p: &V| p[0].hypot(p[1]);
        // The cosine at which it is at the sphere's edge.
        let edge = (dot(*at, *at) + dot(*middle, *middle) - sphere * sphere - 2.0 * at[2] * middle[2]) / (2.0 * out(at) * out(middle));
        if edge >= 1.0 {
            continue;
        }
        if edge <= -1.0 {
            return None;
        }
        let between = (middle[1].atan2(middle[0]) - at[1].atan2(at[0]) + PI).rem_euclid(TAU) - PI;
        clear.start = clear.start.max(between + edge.acos());
        clear.end = clear.end.min(between - edge.acos() + TAU);
    }
    (clear.start < clear.end).then_some(clear)
}

/// The first turn eastward, of those `within`, that takes `from` to a place
/// all of `kind` for `margin` m round. `ground` is how high it is over the sea in a direction
/// fixed to the body, of `radius`: below 0 under water. The turns tried are
/// the margin apart, over the ground.
pub fn first(from: Place, kind: Kind, margin: f64, radius: f64, within: Range<f64>, ground: impl Fn(V) -> f64) -> Result<Turn, String> {
    let step = margin / (radius * from.latitude.cos());
    let turns = 1..=(TAU / step) as usize;
    turns
        .map(|k| k as f64 * step)
        .filter(|angle| within.contains(angle))
        .map(|angle| Turn { angle, to: Place { longitude: (from.longitude + angle + PI).rem_euclid(TAU) - PI, ..from } })
        .find(|t| all_round(direction(t.to), margin, radius, |at| kind.is(ground(at))))
        .ok_or_else(|| format!("nowhere round from {:.0} to {:.0} degrees on, {:.1} degrees north, is there {kind:?} for {:.0} km about, looked for every {:.1} degrees", within.start.to_degrees(), within.end.to_degrees(), from.latitude.to_degrees(), margin / 1e3, step.to_degrees()))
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
        let t = first(from, kind, MARGIN, RADIUS, 0.0..TAU, ground)?;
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
    fn a_turn_not_allowed_is_passed_over() {
        let ground = with(30.0, 60.0, 500.0, with(90.0, 120.0, 500.0, |_| -3e3));
        let from = Place { latitude: 0.0, longitude: 0.0 };
        let turn = |within: Range<f64>| first(from, LAND, MARGIN, RADIUS, within, &ground).map(|t| t.angle.to_degrees());
        let past = turn(70f64.to_radians()..TAU).unwrap();
        assert!(in_reach(past, 90.0), "{past}");
        assert!(turn(130f64.to_radians()..TAU).is_err());
        assert!(turn(0.0..20f64.to_radians()).is_err());
    }

    /// Against the distance itself, turn by turn: a vessel that falls away
    /// from just outside a moon's sphere while the moon goes on round.
    #[test]
    fn turns_clear_of_a_sphere_are_those_that_never_come_into_it() {
        const SPHERE: f64 = 2.4e6;
        let (far, moon_at) = (12e6, |t: f64| 0.4 * t);
        let looks: Vec<(V, V)> = (0..=100)
            .map(|i| f64::from(i) / 100.0)
            .map(|t| {
                let (s, c) = (-0.17 + 0.3 * t).sin_cos();
                let r = (far - 0.7 * SPHERE) * (1.0 - 0.9 * t * t);
                let (ms, mc) = moon_at(t).sin_cos();
                ([r * c, r * s, 0.05 * r], [far * mc, far * ms, 0.0])
            })
            .collect();
        let nearest = |turn: f64| {
            let (s, c) = turn.sin_cos();
            looks.iter().map(|(p, m)| length([c * p[0] - s * p[1] - m[0], s * p[0] + c * p[1] - m[1], p[2] - m[2]])).fold(f64::INFINITY, f64::min)
        };
        let clear = clear_of(&looks, SPHERE).unwrap();
        assert!(nearest(0.0) > SPHERE && clear.start > 0.0, "clear as it is, it has the sphere in the way of the first turns: {clear:?}");
        for i in 0..3600 {
            let turn = f64::from(i) / 3600.0 * TAU;
            if clear.contains(&turn) {
                assert!(nearest(turn) >= SPHERE, "{turn}: {}", nearest(turn));
            }
        }
        // They begin where it is touched; and with everything the other way
        // round, where it is behind, they end there.
        let touched = |edge: f64, into: f64| (nearest(edge) - SPHERE).abs() < 1.0 && nearest(edge + into) < SPHERE;
        assert!(touched(clear.start, -1e-3) && clear.end == TAU, "{clear:?}");
        let mirrored: Vec<(V, V)> = looks.iter().map(|(p, m)| ([p[0], -p[1], p[2]], [m[0], -m[1], m[2]])).collect();
        let behind = clear_of(&mirrored, SPHERE).unwrap();
        assert!(behind.start == 0.0 && (behind.end - (TAU - clear.start)).abs() < 1e-12, "{behind:?}");
        assert_eq!(clear_of(&looks[90..], SPHERE), Some(0.0..TAU), "far from it, any turn will do");
        assert_eq!(clear_of(&looks, 3.0 * far), None);
    }

    #[test]
    fn places_are_as_far_apart_as_the_way_between_them() {
        let p = |latitude: f64, longitude: f64| Place { latitude: latitude.to_radians(), longitude: longitude.to_radians() };
        let degree = RADIUS * 1f64.to_radians();
        assert!((apart(p(0.0, 179.5), p(0.0, -179.5), RADIUS) - degree).abs() < 1e-6);
        assert!((apart(p(60.0, 10.0), p(61.0, 10.0), RADIUS) - degree).abs() < 1e-6);
    }
}
