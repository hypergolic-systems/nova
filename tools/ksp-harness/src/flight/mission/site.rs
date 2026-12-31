//! Where a craft can land on Nova's own ground.
//!
//! Judged by [`Terrain::height`]. The ground a craft meets is the finest
//! patches', flat between vertices 1.5 m apart on the Mun. Measured at level
//! places there, it is within a centimetre of that height at the place itself;
//! 10 m off it may differ by more, and the slope between the two was up to
//! 0.7° from the one judged (a hundredth of a degree as a rule).

use nova_terrain::math::{add, cross, dot, length, normalize, scale, sub, V};
use nova_terrain::{PatchKey, Terrain};
use std::f64::consts::{PI, TAU};

/// The steepest ground to land on, degrees: a craft on legs stands on it
/// far from tipping, and it is what a descent is planned for.
const SLOPE_DEG: f64 = 3.0;
/// The ground judged is this far round the place, m: the spread of a
/// lander's legs and what it may miss the place by.
const OVER_M: f64 = 10.0;
/// It is looked at this often on the way out, m: about half the Mun's
/// smallest crater (4.7 m across), so that one crossed near its
/// middle has a look into it. Between two looks the ground may be a little
/// steeper than was seen.
const EVERY_M: f64 = 2.5;
/// And in this many directions: 1.3 m apart at 10 m, closer than the finest
/// vertices, between which ground is flat.
const DIRECTIONS: usize = 48;
/// Directions are looked in this many further on each time, so that steep
/// ground shows itself soon, whichever way it falls. It has no factor in
/// common with [`DIRECTIONS`], so each has its turn.
const TURN: usize = 19;
/// How far apart the places tried are, m: half of what is judged round each.
const APART_M: f64 = 5.0;
/// Or, farther out, this share of the way there: the places tried then grow
/// with the logarithm of the reach, not its square (a wide one is seconds,
/// not hours). What is found is the nearest to within this.
const APART: f64 = 0.02;

/// The nearest place to `near` on level ground: dry, not over a cave, and
/// under 3° from there to the ground 2.5, 5, 7.5 and 10 m off, all round (it
/// may be slightly more to places between those). Lava is not judged: ground
/// it covers passes for any other. Directions are unit and fixed to the body;
/// `reach` is in metres over the ground. "Nearest" is to within 5 m, or 2 % of
/// the way from 250 m out. If there is none, the error says so to a person.
pub fn level_near(terrain: &Terrain, near: [f64; 3], reach: f64) -> Result<[f64; 3], String> {
    let long = length(near);
    if !(long.is_finite() && long > 0.0) {
        return Err(format!("There is no place in the direction {near:?}."));
    }
    if !(reach.is_finite() && reach >= 0.0) {
        return Err(format!("Level ground cannot be looked for within {reach} m."));
    }
    let near = normalize(near);
    let radius = terrain.planet().radius_m + terrain.height(near);
    // The other side of the body is as far as there is.
    let reach = reach.min(PI * radius);
    let round = Round::new(near, radius);
    let (mut least, mut sea, mut cave) = (f64::INFINITY, false, false);
    let mut far = 0.0;
    loop {
        let apart = APART_M.max(APART * far);
        let places = (TAU * radius * (far / radius).sin().abs() / apart).ceil().max(1.0) as usize;
        for k in 0..places {
            let at = round.away(far, k as f64 / places as f64);
            match judge(terrain, at, least) {
                Ground::Level => return Ok(at),
                Ground::Steep(slope) => least = slope,
                Ground::NoBetter => {}
                Ground::Sea => sea = true,
                Ground::Cave => cave = true,
            }
        }
        if far >= reach {
            break;
        }
        far = (far + apart).min(reach);
    }
    let mut said = format!("There is no level ground (under {SLOPE_DEG}° over {OVER_M} m, dry and not over a cave) within {reach:.0} m");
    if least.is_finite() {
        // Rounded up: 3.0° would be said of 3.04° and seem level.
        said += &format!(": the least slope is {:.1}°", (least * 10.0).ceil() / 10.0);
    }
    said += match (sea, cave) {
        (true, true) => "; some of it is sea or shore, and some is over a cave",
        (true, false) if least.is_finite() => "; some of it is sea or shore",
        (true, false) => ": all of it is sea or shore",
        (false, true) => "; what is level is over a cave",
        (false, false) => "",
    };
    Err(said + ".")
}

/// The ground a craft meets at `at` (unit, fixed to the body): the point of
/// the finest patch there, m from the body's centre. `None` at the opening
/// of a cave.
pub fn ground_at(terrain: &Terrain, at: V) -> Option<V> {
    let mesh = terrain.patch(PatchKey::containing(at, terrain.planet().max_level));
    let vertex = |i: u32| add(mesh.centre, mesh.positions[i as usize].map(f64::from));
    mesh.triangles.iter().find_map(|t| {
        let [a, b, c] = t.map(vertex);
        let normal = cross(sub(b, a), sub(c, a));
        // Inside, seen from the body's centre, or on an edge.
        let inside = [(a, b), (b, c), (c, a)].iter().all(|(p, q)| dot(cross(*p, *q), at) >= -1e-6 * length(*p));
        (inside && dot(normal, at) > 0.0).then(|| scale(at, dot(normal, a) / dot(normal, at)))
    })
}

/// The most a craft on four legs can lean from upright standing on ground
/// judged level, rad. The ground under each foot may be [`SLOPE_DEG`] up or
/// down as seen from the middle, and it stands on three of them: the
/// steepest there is, is two opposite ones up and the one between down,
/// which is twice the slope from the middle to a foot.
pub fn leans() -> f64 {
    (2.0 * SLOPE_DEG.to_radians().tan()).atan()
}

enum Ground {
    Level,
    /// Its slope, degrees: less than any before it.
    Steep(f64),
    NoBetter,
    /// Sea, or within [`OVER_M`] of it.
    Sea,
    /// Level, but over a cave, or within [`OVER_M`] of one.
    Cave,
}

/// What a place is to land on. One found to be as steep as `least` degrees,
/// the best so far, is looked at no further.
fn judge(terrain: &Terrain, at: V, least: f64) -> Ground {
    let height = terrain.height(at);
    let dry = |height: f64| terrain.planet().sea.is_none() || height > 0.0;
    if !dry(height) {
        return Ground::Sea;
    }
    let round = Round::new(at, terrain.planet().radius_m + height);
    let steps = (OVER_M / EVERY_M) as usize;
    let looks = || (1..=steps).rev().flat_map(|s| (0..DIRECTIONS).map(move |k| (s as f64 * EVERY_M, (k * TURN % DIRECTIONS) as f64 / DIRECTIONS as f64)));
    let mut slope = 0.0f64;
    for (far, turn) in looks() {
        let there = terrain.height(round.away(far, turn));
        if !dry(there) {
            return Ground::Sea;
        }
        slope = slope.max(((there - height).abs() / far).atan().to_degrees());
        if slope >= least {
            return Ground::NoBetter;
        }
    }
    if slope >= SLOPE_DEG {
        return Ground::Steep(slope);
    }
    if hollow(terrain, at) || looks().any(|(far, turn)| hollow(terrain, round.away(far, turn))) {
        return Ground::Cave;
    }
    Ground::Level
}

/// Whether there is a cave under a place, at any depth, or its opening.
fn hollow(terrain: &Terrain, at: V) -> bool {
    if terrain.volumes().is_empty() {
        return false;
    }
    let height = terrain.height(at);
    let up = terrain.planet().radius_m + height;
    // Down to the bottom of the deepest.
    let down = terrain.volumes().iter().map(|v| up - (length(v.centre) - v.half_m)).fold(0.0, f64::max);
    // In the opening the height is the cave's floor, and what is asked here
    // counts as air what is as near a wall as that.
    terrain.roof_beside_m(at, height, down).is_finite()
}

/// The ground round a place, `radius` m from the body's centre.
pub(super) struct Round {
    at: V,
    x: V,
    y: V,
    radius: f64,
}

impl Round {
    pub(super) fn new(at: V, radius: f64) -> Round {
        // Turns are counted from the equator's plane, or at the poles,
        // where that is every way, from any.
        let along = cross([0.0, 0.0, 1.0], at);
        let x = if length(along) > 1e-6 { normalize(along) } else { normalize(cross([0.0, 1.0, 0.0], at)) };
        Round { at, x, y: cross(at, x), radius }
    }

    /// The place `far` m off over the ground, `turn` of a circle round.
    pub(super) fn away(&self, far: f64, turn: f64) -> V {
        let ((s, c), (out, up)) = ((turn * TAU).sin_cos(), (far / self.radius).sin_cos());
        normalize(add(scale(self.at, up), scale(add(scale(self.x, c), scale(self.y, s)), out)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_terrain::math::direction;
    use nova_terrain::{recipe, MUN_CAVE_LATITUDE, MUN_CAVE_LONGITUDE};
    use std::sync::LazyLock;

    static MUN: LazyLock<Terrain> = LazyLock::new(|| Terrain::new(recipe::by_name("Mun").unwrap(), Vec::new()));
    static KERBIN: LazyLock<Terrain> = LazyLock::new(|| Terrain::new(recipe::by_name("Kerbin").unwrap(), Vec::new()));

    /// The place `m` metres from `from` over ground `r` m from the centre,
    /// towards `turn` of a circle.
    fn away(from: V, r: f64, m: f64, turn: f64) -> V {
        // Any axis well off `from` will do to count the turn from.
        let least = (0..3).min_by(|a, b| from[*a].abs().total_cmp(&from[*b].abs())).unwrap();
        let x = normalize(cross(std::array::from_fn(|c| (c == least) as u8 as f64), from));
        let y = cross(from, x);
        let ((s, c), (up, out)) = ((turn * TAU).sin_cos(), ((m / r).cos(), (m / r).sin()));
        std::array::from_fn(|i| from[i] * up + (x[i] * c + y[i] * s) * out)
    }

    /// The steepest way from a place to one 10 m off, of 16, degrees.
    fn slope(t: &Terrain, at: V) -> f64 {
        slope_to(t, at, 10.0)
    }

    /// The same to one `m` metres off.
    fn slope_to(t: &Terrain, at: V, m: f64) -> f64 {
        let h = t.height(at);
        let r = t.planet().radius_m + h;
        (0..16).map(|k| ((t.height(away(at, r, m, k as f64 / 16.0)) - h).abs() / m).atan().to_degrees()).fold(0.0, f64::max)
    }

    fn metres(t: &Terrain, a: V, b: V) -> f64 {
        length(cross(a, b)).atan2(dot(a, b)) * (t.planet().radius_m + t.height(a))
    }

    /// Whether there is a cave's air anywhere under a place.
    fn over_a_cave(t: &Terrain, at: V) -> bool {
        t.volumes().iter().any(|v| {
            let middle = length(v.centre);
            let tall = (2.0 * v.half_m) as i32;
            (0..tall).any(|k| t.is_in_volume(scale(at, middle - v.half_m + k as f64), 0.0))
        })
    }

    /// Places all over a body, the same ones every time.
    fn places(n: usize) -> impl Iterator<Item = V> {
        (0..n).map(move |i| {
            let (z, turn) = (1.0 - 2.0 * (i as f64 + 0.5) / n as f64, i as f64 * 0.618_034);
            let ((s, c), out) = ((turn * TAU).sin_cos(), (1.0 - z * z).sqrt());
            [out * c, out * s, z]
        })
    }

    #[test]
    fn the_place_found_is_level() {
        let mut found = 0;
        for near in places(40) {
            let Ok(at) = level_near(&MUN, near, 500.0) else { continue };
            found += 1;
            assert!((length(at) - 1.0).abs() < 1e-12, "{at:?} is not a direction");
            assert!(slope(&MUN, at) < 3.0, "{at:?} is on a slope of {:.2}°", slope(&MUN, at));
            assert!(metres(&MUN, near, at) < 500.0 + 0.01, "{} m off", metres(&MUN, near, at));
            assert_eq!(level_near(&MUN, near, 500.0), Ok(at), "another answer the second time");
        }
        assert!(found > 0, "nowhere on the Mun is there level ground");
    }

    /// A place level all round is its own answer, and from farther off
    /// nothing is found that is farther than it.
    #[test]
    fn it_finds_the_nearest() {
        let r = MUN.planet().radius_m;
        // Level by a margin for the directions `slope` does not look in, and
        // so are the places tried nearest to it, 5 m apart.
        let level = |at: V| slope(&MUN, at) < 2.0 && [2.0, 4.0].iter().all(|m| (0..8).all(|k| level_near(&MUN, away(at, r, *m, k as f64 / 8.0), 0.0).is_ok()));
        let mut found = 0;
        for at in places(300).filter(|at| level(*at)) {
            found += 1;
            assert!(metres(&MUN, at, level_near(&MUN, at, 500.0).unwrap()) < 1e-3);
            // A direction a little off unit length is the same place.
            assert!(metres(&MUN, at, level_near(&MUN, scale(at, 1.001), 0.0).unwrap()) < 1e-3);
            for (k, m) in [15.0, 60.0, 150.0].into_iter().enumerate() {
                let near = away(at, r, m, 0.3 * k as f64);
                let far = metres(&MUN, near, level_near(&MUN, near, 500.0).unwrap());
                assert!(far < m + 5.0, "{far} m from {near:?}, which has level ground {m} m off");
            }
        }
        assert!(found > 0, "nowhere on the Mun is there level ground");
    }

    /// Ground that is level but for a hollow or a bump some way out is not
    /// level: one case for each distance inside the 10 m.
    #[test]
    fn what_is_level_10_m_off_may_not_be_closer_in() {
        let inside = [2.5, 5.0, 7.5];
        for steep in inside {
            // Clear of the limit either way, for the directions that are
            // looked in here and not there.
            let only = |at: &V| slope(&MUN, *at) < 2.5 && inside.iter().filter(|m| **m != steep).all(|m| slope_to(&MUN, *at, *m) < 2.5) && slope_to(&MUN, *at, steep) > 3.5;
            let at = places(30_000).find(only).unwrap_or_else(|| panic!("nowhere on the Mun is steep {steep} m off and level else"));
            assert!(level_near(&MUN, at, 0.0).is_err(), "{at:?} is steep {steep} m off");
        }
    }

    /// Where east is no direction, too.
    #[test]
    fn the_poles_are_places_like_any_other() {
        for pole in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            let at = level_near(&MUN, pole, 2000.0).unwrap();
            assert!(slope(&MUN, at) < 3.0 && metres(&MUN, pole, at) < 2000.0 + 0.01, "{at:?}");
        }
    }

    /// The steepest of the places looked at: a wall, all of it steep for 20 m.
    fn wall() -> V {
        places(3000).max_by(|a, b| slope(&MUN, *a).total_cmp(&slope(&MUN, *b))).unwrap()
    }

    #[test]
    fn a_crater_wall_has_none_within_20_m() {
        let wall = wall();
        let steep = |m: f64| (0..16).map(move |k| k as f64 / 16.0).map(move |turn| slope(&MUN, away(wall, MUN.planet().radius_m, m, turn)));
        let least = [0.0, 5.0, 10.0, 15.0, 20.0].into_iter().flat_map(steep).fold(f64::MAX, f64::min);
        assert!(least > 3.0, "not a wall: {least:.1}° within 20 m");
        let said = level_near(&MUN, wall, 20.0).unwrap_err();
        // What was looked for, how far, and the least slope there was.
        assert!(said.contains("3°") && said.contains("10 m") && said.contains("20 m"), "{said}");
        let told: f64 = said.rsplit_once('°').and_then(|(a, _)| a.rsplit(' ').next()?.parse().ok()).unwrap_or_else(|| panic!("no slope in: {said}"));
        assert!(told >= 3.0 && told <= slope(&MUN, wall) + 1.0, "{said}");
    }

    /// Whichever three of four feet it stands on, with the ground under each
    /// as far up or down as judged ground may be; and no less than the worst.
    #[test]
    fn a_craft_on_level_ground_leans_no_more_than_its_feet_can_make_it() {
        // On feet 1 m from the middle: a slope is a height.
        let h = SLOPE_DEG.to_radians().tan();
        let feet = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let mut most = 0.0f64;
        for lifted in 0..4 {
            for heights in 0..27 {
                let on: Vec<V> = (0..4).filter(|i| *i != lifted).enumerate().map(|(n, i)| [feet[i][0], feet[i][1], h * (heights / 3i32.pow(n as u32) % 3 - 1) as f64]).collect();
                let n = normalize(cross(sub(on[1], on[0]), sub(on[2], on[0])));
                most = most.max(n[2].abs().acos());
            }
        }
        assert!((most - leans()).abs() < 1e-9, "{:.2} degrees, {:.2} allowed", most.to_degrees(), leans().to_degrees());
        assert!(leans() < 10f64.to_radians(), "one foot in a hole passes");
    }

    #[test]
    fn never_over_a_cave() {
        let skylight = direction(MUN_CAVE_LATITUDE, MUN_CAVE_LONGITUDE);
        let mut kept_off = 0;
        for k in 0..60 {
            let near = away(skylight, MUN.planet().radius_m, 4.0 * k as f64, 0.25 * (k % 4) as f64);
            // Level by a margin all the way in, so that only the cave speaks
            // against it.
            let roof = over_a_cave(&MUN, near) && [2.5, 5.0, 7.5, 10.0].iter().all(|m| slope_to(&MUN, near, *m) < 2.5);
            kept_off += roof as usize;
            match level_near(&MUN, near, 400.0) {
                Ok(at) => assert!(!over_a_cave(&MUN, at), "{at:?} is over the cave"),
                Err(e) => panic!("{e}"),
            }
            if roof {
                let said = level_near(&MUN, near, 0.0).unwrap_err();
                assert!(said.contains("what is level is over a cave"), "{said}");
            }
        }
        assert!(kept_off > 0, "none of the cave's roof is level: this checked nothing");
    }

    /// Beside a cave is no place either, though there is rock all the way
    /// down under it: not where the air begins within 10 m.
    #[test]
    fn nor_within_10_m_of_one() {
        let cave = &MUN.volumes()[0];
        let (middle, r) = (normalize(cave.centre), MUN.planet().radius_m);
        let air = |at: V, m: f64| (0..16).any(|k| over_a_cave(&MUN, away(at, r, m, k as f64 / 16.0)));
        let mut beside = 0;
        for m in (0..cave.half_m as i32).step_by(8) {
            for k in 0..32 {
                let at = away(middle, r, m as f64, k as f64 / 32.0);
                let level = || [2.5, 5.0, 7.5, 10.0].iter().all(|m| slope_to(&MUN, at, *m) < 2.5);
                // Air 9 m off, and none as near as a cave's mesh may reach.
                if over_a_cave(&MUN, at) || !air(at, 9.0) || air(at, 3.0) || air(at, 6.0) || !level() {
                    continue;
                }
                beside += 1;
                let said = level_near(&MUN, at, 0.0).expect_err("it is 9 m from a cave");
                assert!(said.contains("what is level is over a cave"), "{said}");
            }
        }
        assert!(beside > 0, "no level ground lies beside the cave: this checked nothing");
    }

    #[test]
    fn the_sea_is_no_ground() {
        let sea = places(200).find(|d| KERBIN.height(*d) < -500.0).unwrap();
        let said = level_near(&KERBIN, sea, 100.0).unwrap_err();
        assert!(said.contains("sea"), "{said}");
        // By a shore, what is found is dry, all 10 m round.
        let mut found = 0;
        for near in places(400).filter(|d| (-15.0..5.0).contains(&KERBIN.height(*d))) {
            let Ok(at) = level_near(&KERBIN, near, 3000.0) else { continue };
            found += 1;
            let r = KERBIN.planet().radius_m;
            assert!((0..16).all(|k| KERBIN.height(away(at, r, 10.0, k as f64 / 16.0)) > 0.0), "{at:?} is in the sea");
        }
        assert!(found > 0, "no shore was looked at");
    }

    #[test]
    fn what_is_no_place_or_no_reach_is_refused() {
        for (near, reach) in [([0.0; 3], 10.0), ([f64::NAN, 0.0, 1.0], 10.0), ([f64::INFINITY, 0.0, 1.0], 10.0), ([1.0, 0.0, 0.0], -1.0), ([1.0, 0.0, 0.0], f64::NAN), ([1.0, 0.0, 0.0], f64::INFINITY)] {
            assert!(level_near(&MUN, near, reach).is_err(), "{near:?}, {reach} m");
        }
    }
}
