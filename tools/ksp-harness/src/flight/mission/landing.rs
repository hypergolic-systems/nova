//! From a low orbit of the Mun to its ground, and an hour standing there.
//!
//! The way down is flown beforehand ([`approach`]) over the ground there
//! is, to choose when to leave the orbit: [`Program::Brake`] clears only
//! what rises by less than its height, so it is sent where that is so.
//!
//! The stage that made the orbit brakes too, all the way to the hover, and
//! is dropped there: it has twice what that takes, and what the lander does
//! not burn on the way down it has for the way home. It goes [`HOVER`] m up
//! with the vessel at rest. From there the lander would fall for 25 s, and
//! its engine is lit in the tick it is let go, so there is time to see that
//! it burns. The stage falls straight down, and the lander goes [`ASIDE`] m
//! to one side before it comes down: never onto it.

use super::approach::{self, Lander, Way};
use super::ascent::left;
use super::orbit::{burn, cost, mun, no_plan};
use super::phase::Phase;
use super::{rules, site, Mission};
use crate::flight::touchdown::{rest_within, Ground, STANDS_S};
use crate::scenario::Scenario;
use anyhow::{Context, Result};
use nova_autopilot::{plan, Body, Limits, Place, Program, Vec3d};
use nova_proto::topics as tp;
use nova_scripted_client::ground;
use nova_server::crafts::MUN_ROCKET;
use nova_server::trajectory;
use nova_sim::kepler;
use nova_terrain::Terrain;
use std::cell::Cell;

pub const ALL: &[Scenario] = &[Scenario {
    name: "mission/landing",
    about: "all the way from the pad onto the Mun: out of the orbit there over ground looked at beforehand, onto its legs on a level place, and an hour's warp standing on it",
    ..Scenario::mission(|m| {
        m.to_pad(MUN_ROCKET)?;
        super::ascent::ascent(m)?;
        super::orbit::transfer(m)?;
        super::orbit::capture(m)?;
        landing(m)?;
        stay(m)?;
        // Leaves the save the way home begins from.
        m.begin(Phase::Return)
    })
}];

/// Where the braking ends, m over the ground.
const HOVER: f64 = 500.0;
/// How low the path from the orbit is aimed, m under the body's radius:
/// under its lowest ground (4.2 km down) as far again, so that wherever it
/// is left for, the path meets the ground, and not at a graze.
const AIMED_UNDER: f64 = 10_000.0;
/// The vessel has this long to turn to its burn, s: the pod's wheel turns
/// it end for end in half of that.
const TURN_S: f64 = 120.0;
/// One time to leave the orbit is this share of a round from the next: 5°,
/// 17 km over the ground, half as far as a braking goes.
const TRIES: usize = 72;
/// The Sun stands at least this high over the place, degrees, from the
/// touchdown on for [`DAYLIGHT_S`]: a ridge keeps the light from it only if
/// it rises one in four from there, steeper than the Mun is over kilometres.
const SUN: f64 = 15.0;
/// The stay, and as long again to leave in, s.
const DAYLIGHT_S: f64 = 2.0 * STAY_S;
/// How far from the hover the lander comes down, m, and how far round there
/// a level place is looked for. The stage dropped at the hover lies within
/// some tens of metres of the point beneath it.
const ASIDE: f64 = 300.0;
const REACH: f64 = 100.0;
/// How far off the point flown to beforehand the hover may be, m: two
/// seconds at the speed the braking begins at. The burn that leaves the
/// orbit is flown before that, so what is left to go wrong is the braking
/// itself, begun or ended late.
const HOVERS_WITHIN: f64 = 1_100.0;
/// How far the lander may lean to get there, degrees. The autopilot's own 5°
/// push it aside with a twelfth of its weight, which is 0.14 m/s² here: it
/// would be minutes on its way. 20° give 0.6, two thirds of what 5° give on
/// Kerbin, and are far from the 45° that are a fault. And how fast it goes
/// there and down, m/s: hovering costs 1.6 m/s each second. It has 15 m/s² to
/// stop with, and is asked for 2.
const LEAN: f64 = 20.0;
const ACROSS: f64 = 15.0;
const DOWN: f64 = 25.0;
/// The speed asked for at the ground, m/s: that of `landing/legs-*`.
const TOUCHES_AT: f64 = 1.0;
/// How far off its place it may touch down, m. The place was judged 10 m
/// round it for its feet and its misses together, and its feet are 2 m out.
const OFF_PLACE: f64 = 5.0;
/// How near the place anything of the dropped stage may come, m: that judged
/// ground's 10 m, and the stage's own length.
const FALLS_CLEAR: f64 = 20.0;
/// What the rocket's plan counts on from the orbit to the ground, m/s
/// (docs/superpowers/plans/2026-12-30-mun-mission.md).
const BUDGET: f64 = 790.0;

/// How long it stands in real time first, and then in warp, s.
const FIRST_S: f64 = 60.0;
const STAY_S: f64 = 3_600.0;
/// How far it may have moved over the ground by the end of either, m.
const STAYS_WITHIN: f64 = 0.01;

fn told(p: Place) -> String {
    format!("{:.4} N {:.4} E", p.latitude.to_degrees(), p.longitude.to_degrees())
}

/// To a place from the body's centre, in the axes that turn with it.
fn up(p: Place) -> Vec3d {
    let up = ground::up(p.latitude, p.longitude);
    Vec3d::new(up.x, up.y, up.z)
}

/// The distance over the ground, m.
fn apart(radius: f64, a: Place, b: Place) -> f64 {
    let (a, b) = (up(a), up(b));
    a.cross(b).norm().atan2(a.dot(b)) * radius
}

/// Level ground [`ASIDE`] m from under the hover, or why there is none. The
/// way it came from first: a stage that ran dry in the braking lies ahead.
fn beside(terrain: &Terrain, radius: f64, hover: Place) -> Result<Place, String> {
    let mut why = String::new();
    for k in 0..12 {
        let (n, e) = (k as f64 / 12.0 * std::f64::consts::TAU).sin_cos();
        let near = hover.offset(radius, -ASIDE * e, ASIDE * n);
        match site::level_near(terrain, ground::up(near.latitude, near.longitude).into(), REACH) {
            Ok([x, y, z]) => return Ok(Place { latitude: z.asin(), longitude: y.atan2(x) }),
            Err(e) => why = e,
        }
    }
    Err(format!("none of 12 places {ASIDE} m round {} is near level ground; at the last, {why}", told(hover)))
}

pub fn landing(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Landing)?;
    let before = left(m)?;
    let mun = mun(m)?;
    let (body, terrain) = (Body::of(&mun), m.grounds.get(&mun.id.0).context("the Mun has no ground")?.clone());
    let (_, orbit) = m.orbit()?;

    // When to leave: the soonest there is.
    let (state, exhaust_velocity) = (m.state()?, m.rated_exhaust_velocity()?);
    let stands = state.centre_of_mass.z - m.shaped_foot()?.z;
    let ship = Lander { mass: state.mass, thrust: state.thrust.norm(), exhaust_velocity, stands };
    let sun = |m: &Mission, at: Place, ut: f64| -> Result<f64> {
        let [x, y, z] = trajectory::sun_direction(&m.bodies, mun.id.0, ut).context("the Sun is nowhere")?;
        Ok(at.direction(&body, ut).dot(Vec3d::new(x, y, z)).asin().to_degrees())
    };
    let round = kepler::period(mun.mu, &orbit);
    let mut passed_over = Vec::new();
    let mut found = None;
    for k in 0..TRIES {
        let ut = state.ut + TURN_S + round * k as f64 / TRIES as f64;
        let leave = plan::correct_periapsis(mun.mu, &orbit, mun.radius - AIMED_UNDER, ut).map_err(no_plan("way down"))?;
        let path = leave.after(mun.mu, &orbit).context("no path after the burn")?;
        let ship = Lander { mass: ship.mass * (-leave.size() / exhaust_velocity).exp(), ..ship };
        let why = match approach::way_down(&body, &path, ut, &ship, HOVER, |p| m.ground(&mun, p)) {
            Err(e) => e,
            Ok(way) => {
                let low = sun(m, way.to, way.ends)?.min(sun(m, way.to, way.ends + DAYLIGHT_S)?);
                if !way.is_clear(HOVER) {
                    format!("the ground rises {:.0} m on the way, which comes within {:.0} m of it", way.rises, way.clears)
                } else if low < SUN {
                    format!("the Sun is {low:.0} degrees up")
                } else if let Err(e) = beside(&terrain, mun.radius, way.to) {
                    e
                } else {
                    found = Some((leave, way));
                    break;
                }
            }
        };
        passed_over.push(format!("{ut:.0} s: {why}"));
    }
    let Some((leave, planned)) = found else {
        anyhow::bail!("there is no way down to a level place in daylight within a round of the orbit: {}", passed_over.join("; "));
    };
    m.report.metric("landing_passed_over", passed_over.join("; "));
    m.report.metric("deorbit_m_s", format!("{:.1} at {:.1} s", leave.size(), leave.ut));
    m.report.metric("way_down_planned", way(&planned));
    burn(m, leave)?;

    // Again from the path it is on now.
    let (_, path) = m.orbit()?;
    let s = m.state()?;
    let expected = approach::way_down(&body, &path, s.ut, &Lander { mass: s.mass, ..ship }, HOVER, |p| m.ground(&mun, p)).map_err(anyhow::Error::msg)?;
    m.report.metric("way_down_expected", format!("{}; {:.0} m from the one planned", way(&expected), apart(mun.radius, expected.to, planned.to)));
    m.report.check(expected.is_clear(HOVER), format!("the ground on the way down from here rises {:.0} m, and it comes no nearer than {:.0} m, half the hover's {HOVER} m each", expected.rises, expected.clears))?;
    // From here on whatever is dropped is watched to where it falls.
    let (from, parted) = (s.ut, m.flown.client.separations.len());
    let had = left(m)?.iter().sum::<f64>();
    let least = Cell::new(f64::INFINITY);
    m.fly_until(vec![Program::Brake { height: HOVER }], Limits::default(), |s| {
        least.set(least.get().min(s.height()));
        false
    })?;
    let s = m.state()?;
    let hover = Place::under(&body, s.mass_position(), s.ut);
    m.report.metric("braking", format!("{:.0} m/s to a hover {:.1} m up at {:.1} s, {}; never under {:.0} m; {:.0} m/s flown beforehand", had - left(m)?.iter().sum::<f64>(), s.height(), s.ut, told(hover), least.get(), expected.cost));
    let off = apart(mun.radius, hover, expected.to);
    m.report.judge(off <= HOVERS_WITHIN, format!("it hovers {off:.0} m from where the way down was flown to beforehand, at most {HOVERS_WITHIN:.0}"));
    m.report.judge(least.get() >= HOVER / 2.0, format!("on the way it came no nearer the ground than {:.0} m, at least half the hover's {HOVER} m", least.get()));

    // Where it comes down is known before the stage that holds it up goes.
    let to = beside(&terrain, mun.radius, hover).map_err(anyhow::Error::msg)?;

    // The lander alone from here.
    let staging = m.staging()?;
    if rules::stages_to_fire(&super::thrusts(&staging)).is_some() {
        let had = staging.burning.map_or(0.0, |b| b.delta_v);
        m.hands_off()?;
        m.stage()?;
        m.report.metric("stage_dropped", format!("at {:.1} s, {HOVER} m up, with {had:.0} m/s left in it", s.ut));
    }
    m.legs_out()?;
    m.report.metric("site", format!("{}, {:.0} m from the hover, {:.0} m high", told(to), apart(mun.radius, to, hover), m.ground(&mun, to)));
    let limits = Limits { max_lean: LEAN.to_radians(), sideways_speed: ACROSS, descent_speed: DOWN, ..Limits::default() };
    m.fly(vec![Program::Translate { to }], limits)?;
    let legs = m.legs()?;
    m.report.check(!legs.is_empty() && legs.iter().all(|l| l.state() == tp::LegState::Out), format!("its {} legs are out before it comes down", legs.len()))?;
    let comes_down = m.ut()?;
    let status = m.fly(vec![Program::Descend { speed: TOUCHES_AT, onto: Some(to) }], limits)?;
    let inertia = m.state()?.inertia;
    let gravity = mun.mu / (mun.radius + m.ground(&mun, to)).powi(2);
    m.wait(rest_within(gravity) + STANDS_S + 1.0)?;

    let until = m.ut()?;
    let replay = m.replayed(from, until)?;
    let ours = m.vessel();
    let traced = replay.of(&body, ours)?;
    let last = traced.steps.last().context("an empty trace")?;
    // Four feet stand on three where the ground is not flat: what it is
    // square to is the ground under those.
    let under = last.contacts.iter().map(|c| c.normalize()).filter_map(|u| site::ground_at(&terrain, [u.x, u.y, u.z]));
    let normal = plane(&under.map(|[x, y, z]| Vec3d::new(x, y, z)).collect::<Vec<_>>()).context("it stands on fewer than three feet")?;
    let on = Ground { mu: mun.mu, spin: body.spin, normal };
    m.report.metric("stands_on", format!("{} feet, on ground of {:.1} degrees", last.contacts.len(), normal.dot(last.root.normalize()).acos().to_degrees()));
    let touched = traced.touchdown(comes_down, last.ut)?;
    let f = touched.figures(&inertia, &on, false)?;
    let off = status.touchdown.map_or(f64::NAN, |d| d.off_place);
    m.report.judge(f.fair(TOUCHES_AT), format!("1. a fair landing: {:.3} m/s down of {TOUCHES_AT} asked, {:.3} m/s sideways, {:.3} degrees of lean", f.down, f.sideways, f.lean));
    m.report.judge(off <= OFF_PLACE, format!("it touched down {off:.2} m from its place, at most {OFF_PLACE}"));
    m.report.judge(f.let_go(false), format!("the engine was cut {:.2} s after contact, and from then on nothing acts but the ground", f.cut_off_after));
    m.report.judge(traced.losses.is_empty(), format!("2. no part or joint is lost {}", traced.losses.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join("; ")));
    for (ok, what) in f.judged(true) {
        m.report.judge(ok, what);
    }
    // Square to its feet it would be too with one of them in a hole.
    let leans = f.stands_at;
    m.report.judge(leans <= site::leans().to_degrees(), format!("it stands {leans:.2} degrees from upright, at most the {:.2} that ground judged level can give it", site::leans().to_degrees()));
    m.report.metric("touchdown_swing", touched.stood(&on));

    // Whatever became of the stage, and of the pieces it broke into.
    let mut others: Vec<u32> = m.flown.client.separations[parted..].iter().flat_map(|s| s.result.iter().map(|v| v.vessel)).filter(|v| *v != ours).collect();
    others.sort_unstable();
    others.dedup();
    let (mut nearest, mut ends) = (f64::INFINITY, vec![]);
    for v in others {
        let t = replay.any(&body, v)?;
        // On its rails, or gone as it came to be.
        let Some(s) = t.steps.last() else { continue };
        let off = |c: Vec3d| up(to).cross(c.normalize()).norm() * mun.radius;
        nearest = t.steps.iter().map(|s| off(s.com)).fold(nearest, f64::min);
        ends.push(if s.ut < last.ut { format!("gone at {:.1} s, {:.0} m from the place", s.ut, off(s.com)) } else { format!("lying {:.0} m from it", off(s.com)) });
    }
    m.report.metric("stage_fell", ends.join("; "));
    m.report.judge(nearest.is_finite() && nearest >= FALLS_CLEAR, format!("nothing of the stage dropped came nearer than {nearest:.0} m to where the lander came down, at least {FALLS_CLEAR}"));
    cost(m, &before, BUDGET)?;
    m.held()
}

fn way(w: &Way) -> String {
    format!("brakes from {:.0} m up at {:.1} s to {} at {:.1} s, {:.0} m/s; the ground rises {:.0} m, it comes no nearer than {:.0} m", w.from, w.brakes, told(w.to), w.ends, w.cost, w.rises, w.clears)
}

/// The way out of a body's ground square to it, by the plane nearest to
/// `points` on it. `None` for fewer than three, or points in a row.
fn plane(points: &[Vec3d]) -> Option<Vec3d> {
    if points.len() < 3 {
        return None;
    }
    let middle = points.iter().fold(Vec3d::ZERO, |a, p| a + *p) / points.len() as f64;
    let up = middle.normalize();
    let x = Vec3d::new(0.0, 0.0, 1.0).cross(up).normalize();
    let y = up.cross(x);
    let (mut xx, mut xy, mut yy, mut xz, mut yz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points {
        let d = *p - middle;
        let (a, b, h) = (d.dot(x), d.dot(y), d.dot(up));
        (xx, xy, yy, xz, yz) = (xx + a * a, xy + a * b, yy + b * b, xz + a * h, yz + b * h);
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-9 * xx * yy {
        return None;
    }
    let (a, b) = ((xz * yy - yz * xy) / det, (yz * xx - xz * xy) / det);
    Some((up - x * a - y * b).normalize())
}

pub fn stay(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Stay)?;
    let body = Body::of(m.motion()?.1);
    // Its root's place, in the axes that turn with the ground.
    let at = |m: &Mission| -> Result<Vec3d> {
        let s = m.state()?;
        Ok(up(Place::under(&body, s.position, s.ut)) * s.position.norm())
    };
    let from = at(m)?;
    m.wait(FIRST_S)?;
    let moved = (at(m)? - from).norm();
    m.report.judge(moved < STAYS_WITHIN, format!("in {FIRST_S} s it moved {:.2} mm over the ground, less than {:.0}", moved * 1e3, STAYS_WITHIN * 1e3));
    let until = m.ut()? + STAY_S;
    m.coast(until)?;
    let moved = (at(m)? - from).norm();
    m.report.judge(moved < STAYS_WITHIN, format!("and after {STAY_S} s of warp {:.2} mm, less than {:.0}", moved * 1e3, STAYS_WITHIN * 1e3));
    m.report.judge(m.charge.iter().all(|c| c.lit), "it stood in daylight all the while");
    m.held()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_terrain::math::V;
    use nova_terrain::recipe;
    use std::sync::LazyLock;

    static MUN: LazyLock<Terrain> = LazyLock::new(|| Terrain::new(recipe::by_name("Mun").unwrap(), Vec::new()));

    fn places(n: usize) -> impl Iterator<Item = Place> {
        (0..n).map(move |i| Place { latitude: (1.0 - 2.0 * (i as f64 + 0.5) / n as f64).asin(), longitude: (i as f64 * 0.618_034).fract() * std::f64::consts::TAU })
    }

    fn level(at: Place) -> bool {
        site::level_near(&MUN, ground::up(at.latitude, at.longitude).into(), 0.0).is_ok()
    }

    /// Level, clear of the point beneath the hover, and on the side the
    /// vessel came from wherever that will do; or nothing, said to be so.
    #[test]
    fn a_place_beside_the_hover_is_level_and_not_beneath_it() {
        let radius = MUN.planet().radius_m;
        let (mut found, mut none) = (0, 0);
        for hover in places(200) {
            match beside(&MUN, radius, hover) {
                Ok(to) => {
                    found += 1;
                    assert!(level(to), "{to:?} is not level");
                    let off = apart(radius, to, hover);
                    assert!((ASIDE - REACH - 1.0..ASIDE + REACH + 1.0).contains(&off), "{off} m from beneath the hover");
                    let west = hover.offset(radius, -ASIDE, 0.0);
                    if level(west) {
                        assert!(apart(radius, to, west) < 0.01, "there is level ground the way it came");
                    }
                }
                Err(why) => {
                    none += 1;
                    assert!(why.contains("no level ground") || why.contains("near level ground"), "{why}");
                    for k in 0..12 {
                        let (n, e) = (k as f64 / 12.0 * std::f64::consts::TAU).sin_cos();
                        assert!(!level(hover.offset(radius, ASIDE * e, ASIDE * n)), "{hover:?} has level ground beside it");
                    }
                }
            }
        }
        assert!(found > 0 && none > 0, "{found} with a place beside them, {none} without: one of the two was not checked");
    }

    #[test]
    fn a_plane_is_square_to_the_ground_it_is_through() {
        let out = Vec3d::new(0.6, 0.0, 0.8);
        let normal = Vec3d::new(0.6, 0.05, 0.8).normalize();
        let (x, y) = (normal.cross(Vec3d::new(1.0, 0.0, 0.0)).normalize(), normal.cross(normal.cross(Vec3d::new(1.0, 0.0, 0.0)).normalize()));
        let at = |a: f64, b: f64| out * 200_000.0 + x * a + y * b;
        let three = [at(2.0, 0.0), at(-1.0, 1.5), at(-1.0, -1.5)];
        assert!(plane(&three).unwrap().dot(normal) > 1.0 - 1e-12);
        // Off it by as much this way as that, four are nearest to the same.
        let four: Vec<Vec3d> = [(2.0, 0.0, 0.01), (0.0, 2.0, -0.01), (-2.0, 0.0, 0.01), (0.0, -2.0, -0.01)].iter().map(|(a, b, h)| at(*a, *b) + normal * *h).collect();
        assert!(plane(&four).unwrap().dot(normal) > 1.0 - 1e-9);
        assert_eq!(plane(&three[..2]), None);
        assert_eq!(plane(&[at(0.0, 0.0), at(1.0, 1.0), at(2.0, 2.0)]), None, "in a row");
    }

    /// The point of the triangle beneath, which is no other than the ground
    /// the server's physics has there.
    #[test]
    fn the_ground_met_is_the_finest_patch_s() {
        for p in places(20) {
            let at: V = ground::up(p.latitude, p.longitude).into();
            let Some(met) = site::ground_at(&MUN, at) else { panic!("no ground at {p:?}") };
            let met = Vec3d::new(met[0], met[1], met[2]);
            assert!(up(p).cross(met.normalize()).norm() < 1e-12);
            // Between its vertices, a few metres apart, it is off the
            // ground's own height by what that bends in between.
            let off = met.norm() - MUN.planet().radius_m - MUN.height(at);
            assert!(off.abs() < 0.5, "{off} m off at {p:?}");
        }
    }
}
