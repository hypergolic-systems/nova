//! What must hold in every phase of a mission
//! (docs/superpowers/specs/2026-12-30-mun-mission-design.md). Pure: each
//! judge takes what it needs, and gives whether it holds and what to say of
//! it ([`crate::scenario::Report::judge`]).

use nova_autopilot::Vec3d;
use nova_proto::{realtime as rp, topics as tp};
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;
use std::collections::BTreeSet;

/// How far the propellant a burn takes may be from the rocket equation's, a
/// share of it. An engine that swivels 10.5° to steer, as far as any of
/// stock's does, loses 1.7 % of its push along the way; oxygen boils off by
/// 1 % a day, nothing in a burn. More is a fault in the server's sums.
const PROPELLANT: f64 = 0.02;
/// The longest a tick may take with the commands given after it, s: five
/// ticks' time. A player's server that takes longer is seen to stop.
const STALL_S: f64 = 0.1;
/// A reloaded world's mass, kg, and places, m. The save holds both in double
/// precision, so what is left is the arithmetic of putting them back.
const SAME_MASS_KG: f64 = 1e-3;
const SAME_PLACE_M: f64 = 1.0;
/// And its clock, s: a hundredth of a tick, so that it is the same tick.
const SAME_UT_S: f64 = 2e-4;
/// The least a vessel's batteries may hold, a share of what they can: below
/// it the game warns its player (`nova_server::catalog::GAUGE_CAUTION`; amber
/// in specs/ui-design.md). A pod with none left does not fly.
const CHARGE: f64 = nova_server::catalog::GAUGE_CAUTION;

/// The orbit a phase is to end on.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    pub body: u32,
    /// From the body's centre, m, and how far either may be off.
    pub periapsis: f64,
    pub apoapsis: f64,
    pub within: f64,
    /// An orbit whose plane it is to lie in, and to within what angle, rad.
    pub plane: Option<(&'a OrbitalElements, f64)>,
}

/// The way an orbit goes round, a unit vector: its plane, and which way
/// along it.
fn normal(o: &OrbitalElements) -> Vec3d {
    let ((si, ci), (sl, cl)) = (o.inclination.sin_cos(), o.lan.sin_cos());
    Vec3d::new(si * sl, -si * cl, ci)
}

/// The angle between two orbits' planes, rad: 0 to pi, pi for the same one
/// flown the other way.
pub fn between_planes(a: &OrbitalElements, b: &OrbitalElements) -> f64 {
    let (a, b) = (normal(a), normal(b));
    a.cross(b).norm().atan2(a.dot(b))
}

/// The vessel is on the orbit asked for.
pub fn orbit((body, now): (u32, &OrbitalElements), asked: &Asked) -> (bool, String) {
    let (pe, ap) = (kepler::periapsis(now), kepler::apoapsis(now));
    let off = |x: f64, y: f64| (x - y).abs() <= asked.within;
    let mut ok = body == asked.body && off(pe, asked.periapsis) && off(ap, asked.apoapsis);
    let mut what = format!(
        "the orbit is {:.1} by {:.1} km from the centre of body {body}, asked {:.1} by {:.1} km of body {} within {:.1} km",
        pe / 1e3, ap / 1e3, asked.periapsis / 1e3, asked.apoapsis / 1e3, asked.body, asked.within / 1e3
    );
    if let Some((other, within)) = asked.plane {
        let angle = between_planes(now, other);
        ok &= angle <= within;
        what += &format!("; it is {:.2} degrees out of the plane asked for, at most {:.2}", angle.to_degrees(), within.to_degrees());
    }
    (ok, what)
}

/// A burn in vacuum: one stretch of thrust, nothing dropped in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Burn {
    pub from: f64,
    pub to: f64,
    /// kg.
    pub before: f64,
    pub after: f64,
    /// The change of velocity its engines made, gravity's left out, m/s.
    pub change: f64,
    /// Its engines', m/s.
    pub exhaust_velocity: f64,
}

/// A burn took the propellant the rocket equation says its change of
/// velocity takes.
pub fn propellant(b: &Burn) -> (bool, String) {
    let took = b.before - b.after;
    let due = b.before * (1.0 - (-b.change / b.exhaust_velocity).exp());
    let ok = due > 0.0 && (took - due).abs() <= PROPELLANT * due;
    (ok, format!("the burn from {:.1} to {:.1} s took {took:.1} kg for {:.1} m/s, the rocket equation {due:.1} kg, within {:.0} %", b.from, b.to, b.change, PROPELLANT * 100.0))
}

/// A phase that is flown by burning had a burn to judge: `held` of them were
/// held to the rocket equation.
pub fn burnt(held: usize) -> (bool, String) {
    (held > 0, format!("{held} of its burns were long enough, and in vacuum, to be held to the rocket equation: at least one"))
}

/// The stretch at `body` of a path of the server's that comes there before
/// anything else, by the `end` of where it is now: an encounter with a moon,
/// or an escape from one.
pub fn passes(path: &[tp::OrbitPatch], end: tp::PatchEnd, body: u32) -> Option<&tp::OrbitPatch> {
    let [now, next, ..] = path else { return None };
    (now.end() == end && now.next_body == body && next.body == body).then_some(next)
}

/// The server's path comes to `body`, with the periapsis `planned` there, m
/// over the body's radius.
pub fn passage(path: &[tp::OrbitPatch], end: tp::PatchEnd, body: u32, planned: Option<f64>, within: f64) -> (bool, String) {
    match (passes(path, end, body), planned) {
        (Some(p), Some(planned)) => (
            (p.periapsis - planned).abs() <= within,
            format!("the server's path comes to body {body} {:.3} km up, the plan's of the same path {:.3} km, within {:.1} km", p.periapsis / 1e3, planned / 1e3, within / 1e3),
        ),
        (Some(p), None) => (false, format!("the server's path comes to body {body} {:.3} km up, and the plan's passes it by", p.periapsis / 1e3)),
        (None, _) => (false, format!("the server's path does not come to body {body}: it goes by bodies {:?}", path.iter().map(|p| p.body).collect::<Vec<_>>())),
    }
}

/// A vessel's batteries at a moment, together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Charge {
    pub ut: f64,
    /// J.
    pub held: f64,
    pub capacity: f64,
    /// Its solar panels have sunlight.
    pub lit: bool,
}

impl Charge {
    /// Of a vessel's `parts` at `ut`. `None` for one with no battery.
    pub fn of<'a>(parts: impl Iterator<Item = &'a tp::PartPower>, ut: f64) -> Option<Charge> {
        let mut all = Charge { ut, held: 0.0, capacity: 0.0, lit: false };
        for p in parts {
            if let Some((b, r)) = p.battery.as_ref().and_then(|b| Some((b, b.charge.as_ref()?))) {
                all.held += (r.value + r.rate * (ut - r.ut).max(0.0)).clamp(0.0, b.capacity);
                all.capacity += b.capacity;
            }
            all.lit |= p.devices.iter().any(|d| d.kind() == tp::PowerDeviceKind::SolarPanel && d.available_power > 0.0);
        }
        (all.capacity > 0.0).then_some(all)
    }
}

/// The batteries lasted through what was `seen` of a phase: its beginning
/// and end, and every tick of its coasts.
pub fn battery(seen: &[Charge]) -> (bool, String) {
    let share = |c: &Charge| c.held / c.capacity;
    let Some(low) = seen.iter().min_by(|a, b| share(a).total_cmp(&share(b))) else {
        return (false, "no battery was seen".to_string());
    };
    // What is flown between two coasts was not seen: it counts by the light
    // it began in.
    let dark: f64 = seen.windows(2).filter(|w| !w[0].lit).map(|w| w[1].ut - w[0].ut).fold(0.0, |all, s| all + s);
    (share(low) >= CHARGE, format!("the batteries never held less than {:.1} % (at {:.0} s), at least {:.0} %, with {dark:.0} s in shadow", share(low) * 100.0, low.ut, CHARGE * 100.0))
}

/// What a vessel is made of and who flies it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aboard {
    pub parts: BTreeSet<u32>,
    /// The living pilots aboard, by name.
    pub pilots: BTreeSet<String>,
}

/// The vessel lost no part but what was `staged` away, and every pilot of
/// `before` is still aboard.
pub fn whole(before: &Aboard, staged: &BTreeSet<u32>, now: &Aboard) -> (bool, String) {
    let lost: Vec<u32> = before.parts.difference(&now.parts).filter(|p| !staged.contains(p)).copied().collect();
    let gone: Vec<&str> = before.pilots.difference(&now.pilots).map(String::as_str).collect();
    let parts = if lost.is_empty() { format!("no part was lost but the {} staged away", staged.len()) } else { format!("parts {lost:?} were lost, and not by staging") };
    let pilots = match (before.pilots.is_empty(), gone.is_empty()) {
        (true, _) => "no pilot was aboard to begin with".to_string(),
        (_, true) => "the pilot is aboard".to_string(),
        _ => format!("{} is not aboard any more", gone.join(", ")),
    };
    (lost.is_empty() && gone.is_empty(), format!("{parts}; {pilots}"))
}

/// The ticks of `took` (each one's UT, and how long it was waited for, s)
/// that a player would have seen.
pub fn slow(took: &[(f64, f64)]) -> Vec<f64> {
    took.iter().filter(|(_, s)| *s > STALL_S).map(|(ut, _)| *ut).collect()
}

/// No tick, with the commands given after it, took the server long enough to
/// be seen. The machine may be slow for reasons of its own, and then at
/// another tick each time; what the server's core does is the same each time.
/// So a slow tick of `took` is a stall if it is slow in `again` too, the same
/// inputs run through a core once more, or if it was not run again: `None`
/// for a flight that was not, a tick that is missing for one whose journal
/// ends before it. One that is quick there was held up outside the core: by
/// the machine, or by the server's own sockets and files, which this does not
/// judge. The one judge of wall time: its words differ from run to run.
pub fn ticks(took: &[(f64, f64)], again: Option<&[(f64, f64)]>) -> (bool, String) {
    let Some((ut, s)) = took.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return (false, "no tick was timed".to_string());
    };
    let seen = slow(took);
    let mut what = format!("{} of {} ticks took over {:.0} ms; the longest {:.0} ms, at {ut:.1} s", seen.len(), took.len(), STALL_S * 1e3, s * 1e3);
    let mut stalls = 0;
    for ut in seen {
        let at = |of: &[(f64, f64)]| of.iter().find(|(at, _)| (at - ut).abs() < SAME_UT_S).map(|(_, s)| *s);
        let then = again.and_then(at);
        stalls += usize::from(then.is_none_or(|s| s > STALL_S));
        what += &format!("; {:.0} ms at {ut:.2} s, {}", at(took).unwrap_or(f64::NAN) * 1e3, then.map_or("not run again".to_string(), |s| format!("run again {:.0} ms", s * 1e3)));
    }
    (stalls == 0, what)
}

/// A vessel left alone is at `ut` where its orbit `path` has it, and goes as
/// that has it go: its place `within` m of it, its velocity `astray` m/s.
pub fn followed(mu: f64, path: &OrbitalElements, ut: f64, (at, velocity): (Vec3d, Vec3d), (within, astray): (f64, f64)) -> (bool, String) {
    let Some((r, v)) = kepler::state_at(mu, path, ut) else { return (false, format!("its path has no place at {ut:.1} s")) };
    let vector = |a: [f64; 3]| Vec3d::new(a[0], a[1], a[2]);
    let (off, other) = ((at - vector(r)).norm(), (velocity - vector(v)).norm());
    (
        off <= within && other <= astray,
        format!(
            "at {ut:.1} s it is where its path has it and as fast: {off:.0} m off, at most {within:.0}, and {other:.2} m/s, at most {astray:.2}, at {:.0} m/s for {:.0}",
            velocity.norm(),
            vector(v).norm()
        ),
    )
}

/// An orbit begun over `latitude` goes round in the inclination `chosen`, to
/// `within`: in the flattest there is from there, where that is steeper. All
/// in rad.
pub fn went_round(flown: &OrbitalElements, chosen: f64, latitude: f64, within: f64) -> (bool, String) {
    let flattest = latitude.abs();
    let chosen = chosen.clamp(flattest, std::f64::consts::PI - flattest);
    let ok = (flown.inclination - chosen).abs() <= within;
    (ok, format!("the orbit is inclined {:.2} degrees, chosen {:.2}, within {:.1}", flown.inclination.to_degrees(), chosen.to_degrees(), within.to_degrees()))
}

/// Two vessels of `masses` kg, parted `seconds` ago by a push of `impulse`
/// N s on each, are as far apart as that must have put them by now; `off` is
/// how far, m, where both are seen. The body they fall round draws two near
/// each other together by no more than `turning`² (rad/s, its μ over their
/// distance cubed, the greatest on the way) for each metre between them: at
/// the least they are the sine of the angle that makes apart, not the angle.
pub fn parted(off: Option<f64>, impulse: f64, masses: (f64, f64), seconds: f64, turning: f64) -> (bool, String) {
    let speed = impulse / masses.0 + impulse / masses.1;
    let angle = (turning * seconds).min(std::f64::consts::FRAC_PI_2);
    let least = speed * if angle > 0.0 { angle.sin() / turning } else { seconds };
    let what = off.map_or("the other is not to be seen".to_string(), |d| format!("the other is {d:.0} m off"));
    (off.is_some_and(|d| d >= least), format!("{what}, {seconds:.0} s after they were pushed apart at {speed:.2} m/s: at least {least:.0} m"))
}

/// The pilot can bear what was felt: `most` g at most, under `bears`. In
/// air something is always felt.
pub fn borne(most: f64, bears: f64) -> (bool, String) {
    (most > 0.0 && most < bears, format!("the pilot felt {most:.1} g at most, to be under {bears:.0}"))
}

/// A parachute as it began to open so far: when, how high over the ground, m,
/// and how fast it fell, m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub ut: f64,
    pub height: f64,
    pub speed: f64,
}

impl Opening {
    /// One that began at `since` and is seen at `now`, `height` up then and
    /// falling at `speed`: the server tells of it some ticks later.
    pub fn since(since: f64, now: f64, height: f64, speed: f64) -> Opening {
        Opening { ut: since, height: height + speed * (now - since), speed }
    }
}

/// The server looks at the height once a tick, and so finds it passed by a
/// tick's fall at most; and what it looks at is where the vessel was a tick
/// before the time it gives. Together, s.
const PASSED_BY_S: f64 = 0.04;

/// A parachute opened reefed first, and fully `at` m over the ground.
pub fn opened(reefed: Option<Opening>, full: Option<Opening>, at: f64) -> (bool, String) {
    let (Some(r), Some(f)) = (reefed, full) else {
        let told = |o: Option<Opening>| o.map_or("never".to_string(), |o| format!("{:.0} m up", o.height));
        return (false, format!("the parachute opens reefed first, then fully: reefed {}, fully {}", told(reefed), told(full)));
    };
    let near = f.speed * PASSED_BY_S;
    let ok = r.ut < f.ut && (f.height - at).abs() <= near;
    (ok, format!("the parachute opens reefed first, {:.0} m up, and fully {:.1} s later, {:.1} m up, asked {at:.0} within {near:.1}", r.height, f.ut - r.ut, f.height))
}

/// The journal of a flight that ended with the snapshot `flown` ends, run
/// `again`, with the same one, to the bit.
pub fn replayed(flown: &rp::Snapshot, again: Option<&rp::Snapshot>) -> (bool, String) {
    let Some(again) = again else { return (false, "the flight's journal replays to no snapshot at all".to_string()) };
    let at = format!("the flight ended at tick {}, {} s", flown.tick, flown.ut);
    if again == flown {
        return (true, format!("{at}, and its journal replays to the same last snapshot"));
    }
    let place = |s: &rp::Snapshot| s.vessels.iter().map(|m| (m.vessel, m.position)).collect::<Vec<_>>();
    (false, format!("{at}, and its journal replays to another last snapshot, tick {}, {} s: {:?}, not {:?}", again.tick, again.ut, place(again), place(flown)))
}

/// A world by the server's own account, as far as a flight goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub ut: f64,
    pub vessel: u32,
    pub aboard: Aboard,
    pub mass: f64,
    pub body: u32,
    /// The centre of mass, inertial, m.
    pub position: Vec3d,
    /// Its orbit, if it is on one: `None` standing on the ground.
    pub orbit: Option<OrbitalElements>,
}

/// The world `loaded` from a save is the one that was `saved`, both at one
/// moment.
pub fn reloaded(saved: &Account, loaded: &Account) -> (bool, String) {
    let mut wrong = Vec::new();
    let mut must = |ok: bool, what: String| if !ok { wrong.push(what) };
    must((saved.ut - loaded.ut).abs() <= SAME_UT_S, format!("it is at {} s, not {} s", loaded.ut, saved.ut));
    must(saved.vessel == loaded.vessel, format!("vessel {} is flown, not {}", loaded.vessel, saved.vessel));
    must(saved.aboard == loaded.aboard, format!("it has {:?}, not {:?}", loaded.aboard, saved.aboard));
    must((saved.mass - loaded.mass).abs() <= SAME_MASS_KG, format!("it is {} kg, not {} kg", loaded.mass, saved.mass));
    must(saved.body == loaded.body, format!("it is at body {}, not {}", loaded.body, saved.body));
    let apart = (saved.position - loaded.position).norm();
    must(apart <= SAME_PLACE_M, format!("it is {apart} m from where it was"));
    match (&saved.orbit, &loaded.orbit) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            let off = |f: fn(&OrbitalElements) -> f64| if f(a) == f(b) { 0.0 } else { (f(a) - f(b)).abs() };
            let (pe, ap) = (off(kepler::periapsis), off(kepler::apoapsis));
            must(pe <= SAME_PLACE_M && ap <= SAME_PLACE_M, format!("its periapsis is {pe} m off and its apoapsis {ap} m"));
        }
        _ => must(false, "one is on an orbit and the other on the ground".to_string()),
    }
    let ok = wrong.is_empty();
    (ok, if ok { format!("the save made at {:.1} s loads to the same world", saved.ut) } else { format!("the save made at {:.1} s loads to another world: {}", saved.ut, wrong.join("; ")) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(periapsis: f64, apoapsis: f64, inclination: f64, lan: f64) -> OrbitalElements {
        let a = (periapsis + apoapsis) / 2.0;
        OrbitalElements { semi_major_axis: a, eccentricity: (apoapsis - periapsis) / (apoapsis + periapsis), inclination, lan, arg_periapsis: 0.3, mean_anomaly_at_epoch: 0.0, epoch: 0.0 }
    }

    #[test]
    fn an_orbit_is_judged_by_its_body_and_both_ends() {
        let asked = Asked { body: 1, periapsis: 700e3, apoapsis: 700e3, within: 2e3, plane: None };
        assert!(orbit((1, &round(698.5e3, 701.5e3, 0.0, 0.0)), &asked).0);
        assert!(!orbit((2, &round(700e3, 700e3, 0.0, 0.0)), &asked).0, "another body");
        assert!(!orbit((1, &round(697e3, 701e3, 0.0, 0.0)), &asked).0, "too low");
        assert!(!orbit((1, &round(699e3, 703e3, 0.0, 0.0)), &asked).0, "too high");
        // Leaving for good: an apoapsis there is none of.
        let away = OrbitalElements { semi_major_axis: -700e3, eccentricity: 2.0, ..round(700e3, 700e3, 0.0, 0.0) };
        assert!(!orbit((1, &away), &asked).0, "it does not come back");
    }

    #[test]
    fn an_orbit_is_judged_by_its_plane_too_when_one_is_asked() {
        let half = 0.5f64.to_radians();
        let mun = round(12_000e3, 12_000e3, 0.0, 0.0);
        let asked = Asked { body: 1, periapsis: 700e3, apoapsis: 700e3, within: 2e3, plane: Some((&mun, half)) };
        // Which way its node lies says nothing of a plane this flat.
        for lan in [0.0, 1.0, 4.0] {
            assert!(orbit((1, &round(700e3, 700e3, 0.8 * half, lan)), &asked).0);
            assert!(!orbit((1, &round(700e3, 700e3, 1.2 * half, lan)), &asked).0);
        }
        assert!(!orbit((1, &round(700e3, 700e3, std::f64::consts::PI, 0.0)), &asked).0, "the other way round");
    }

    #[test]
    fn planes_are_as_far_apart_as_their_nodes_and_tilts_make_them() {
        let tilted = |lan| round(700e3, 700e3, 0.1, lan);
        assert!(between_planes(&tilted(1.0), &tilted(1.0)) < 1e-12);
        // Nodes on opposite sides: they tilt opposite ways.
        assert!((between_planes(&tilted(1.0), &tilted(1.0 + std::f64::consts::PI)) - 0.2).abs() < 1e-12);
        // As the elements' own velocities have it.
        let el = round(700e3, 900e3, 0.7, 2.0);
        let (r, v) = kepler::state_at(3.5316e12, &el, 100.0).unwrap();
        let h = Vec3d::new(r[0], r[1], r[2]).cross(Vec3d::new(v[0], v[1], v[2])).normalize();
        assert!((h - normal(&el)).norm() < 1e-9);
    }

    #[test]
    fn a_vessel_left_alone_is_where_its_path_has_it_and_as_fast() {
        let mu = 3.5316e12;
        let el = round(630e3, 12_000e3, 0.1, 2.0);
        let of = |ut: f64| {
            let (r, v) = kepler::state_at(mu, &el, ut).unwrap();
            (Vec3d::new(r[0], r[1], r[2]), Vec3d::new(v[0], v[1], v[2]))
        };
        let ((from, _), (at, v)) = (of(1_000.0), of(1_400.0));
        let judged = |at, v| followed(mu, &el, 1_400.0, (at, v), (1e3, 3.0)).0;
        assert!(judged(at, v));
        assert!(judged(at + v.normalize() * 0.9e3, v * (1.0 + 2.0 / v.norm())));
        assert!(!judged(at + v.normalize() * 1.1e3, v), "ahead of it");
        // The right place, and not the speed or not the way.
        assert!(!judged(at, v * (1.0 - 4.0 / v.norm())), "slower");
        assert!(!judged(at, round_pole(v, 0.01)), "turned aside");
        // Held over one place of a body that turns once in six hours.
        let turning = std::f64::consts::TAU / 21_549.0;
        let held = round_pole(from, 400.0 * turning);
        assert!(!judged(held, v), "it hung where it was");
        assert!(!judged(at, Vec3d::new(-turning * at.y, turning * at.x, 0.0)), "let go at the right place, with the ground's speed");
    }

    fn round_pole(v: Vec3d, angle: f64) -> Vec3d {
        let (s, c) = angle.sin_cos();
        Vec3d::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
    }

    #[test]
    fn an_orbit_goes_round_as_steeply_as_chosen_or_as_flat_as_its_start_lets_it() {
        let d = f64::to_radians;
        let judged = |flown: f64, chosen: f64, latitude: f64| went_round(&round(700e3, 700e3, d(flown), 1.0), d(chosen), d(latitude), d(7.5)).0;
        assert!(judged(47.0, 45.0, 1.0));
        assert!(!judged(60.0, 45.0, 1.0), "nearer the next way");
        assert!(!judged(180.0, 0.0, 0.0), "the other way round");
        // From 20 degrees north or south nothing goes round flatter.
        for latitude in [20.0, -20.0] {
            assert!(judged(20.0, 0.0, latitude) && judged(160.0, 180.0, latitude));
            assert!(!judged(5.0, 0.0, latitude));
        }
    }

    #[test]
    fn two_pushed_apart_are_as_far_apart_as_the_push_makes_them() {
        // 1000 N s on a tonne and on two: 1.5 m/s, 150 m in 100 s.
        let judged = |off: Option<f64>, turning: f64| parted(off, 1_000.0, (1_000.0, 2_000.0), 100.0, turning).0;
        assert!(judged(Some(151.0), 0.0) && !judged(Some(149.0), 0.0));
        assert!(!judged(Some(1.0), 0.0), "they hung together");
        assert!(!judged(None, 0.0), "nobody saw the other");
        // Pulled together for a radian: sin 1 of it is left.
        assert!(judged(Some(127.0), 0.01) && !judged(Some(125.0), 0.01));
    }

    #[test]
    fn a_load_is_borne_under_the_most_and_not_at_it() {
        assert!(borne(9.9, 10.0).0 && !borne(10.0, 10.0).0 && !borne(21.0, 10.0).0 && !borne(f64::NAN, 10.0).0);
        assert!(!borne(0.0, 10.0).0, "nothing was felt on the whole way down: nothing was measured");
    }

    #[test]
    fn an_opening_told_of_late_is_as_high_as_when_it_began() {
        let told = Opening::since(200.0, 200.12, 995.2, 40.0);
        assert!(told.ut == 200.0 && (told.height - 1e3).abs() < 1e-9, "{told:?}");
    }

    #[test]
    fn a_canopy_opens_reefed_first_and_fully_at_its_height() {
        let at = |ut: f64, height: f64| Some(Opening { ut, height, speed: 40.0 });
        assert!(opened(at(10.0, 8e3), at(200.0, 999.0), 1e3).0);
        assert!(!opened(None, at(200.0, 999.0), 1e3).0, "never reefed");
        assert!(!opened(at(200.0, 999.0), at(200.0, 999.0), 1e3).0, "both at once");
        assert!(!opened(at(10.0, 8e3), None, 1e3).0, "never whole");
        assert!(!opened(at(10.0, 8e3), at(200.0, 900.0), 1e3).0, "too low");
        assert!(!opened(at(10.0, 8e3), at(200.0, 1_100.0), 1e3).0, "too high");
    }

    #[test]
    fn a_burn_is_held_to_the_rocket_equation() {
        let ve = 3089.0;
        let burn = |change: f64, share: f64| {
            let due = 4000.0 * (1.0 - (-change / ve).exp());
            Burn { from: 0.0, to: 10.0, before: 4000.0, after: 4000.0 - share * due, change, exhaust_velocity: ve }
        };
        for change in [5.0, 100.0, 2500.0] {
            assert!(propellant(&burn(change, 1.0)).0);
            assert!(propellant(&burn(change, 1.015)).0 && propellant(&burn(change, 0.985)).0);
            assert!(!propellant(&burn(change, 1.03)).0, "it took too much");
            assert!(!propellant(&burn(change, 0.97)).0, "it took too little");
        }
        assert!(!propellant(&Burn { change: 0.0, ..burn(100.0, 1.0) }).0, "propellant gone for no change");
        assert!(!propellant(&Burn { exhaust_velocity: f64::NAN, ..burn(100.0, 1.0) }).0);
    }

    #[test]
    fn a_phase_flown_by_burning_with_no_burn_judged_does_not_hold() {
        assert!(!burnt(0).0 && burnt(1).0);
    }

    fn path(end: tp::PatchEnd, bodies: &[(u32, f64)]) -> Vec<tp::OrbitPatch> {
        let next = |i: usize| bodies.get(i + 1).map_or(0, |b| b.0);
        bodies.iter().enumerate().map(|(i, (body, periapsis))| tp::OrbitPatch { body: *body, periapsis: *periapsis, end: end as i32, next_body: next(i), ..Default::default() }).collect()
    }

    #[test]
    fn a_path_is_judged_by_where_it_comes_first_and_how_low() {
        use tp::PatchEnd::{Encounter, Escape, Horizon};
        let to_mun = path(Encounter, &[(1, 100e3), (2, 30.4e3), (1, 9e6)]);
        assert!(passage(&to_mun, Encounter, 2, Some(30e3), 1e3).0);
        assert!(!passage(&to_mun, Encounter, 2, Some(29e3), 1e3).0, "1.4 km off");
        assert!(!passage(&to_mun, Encounter, 2, None, 1e3).0, "the plan does not come there");
        assert!(!passage(&to_mun, Encounter, 3, Some(30e3), 1e3).0, "another body");
        for other in [path(Encounter, &[(1, 100e3), (3, 30e3), (2, 30e3)]), path(Escape, &[(1, 100e3), (2, 30e3)]), path(Horizon, &[(1, 100e3)]), vec![]] {
            let (ok, what) = passage(&other, Encounter, 2, Some(30e3), 1e3);
            assert!(!ok && what.contains("does not come to body 2"), "{what}");
        }
        let home = path(Escape, &[(2, 20e3), (1, 30e3)]);
        assert!(passage(&home, Escape, 1, Some(30e3), 1e3).0);
        assert!(!passage(&home, Encounter, 1, Some(30e3), 1e3).0, "nothing is met on the way out");
    }

    #[test]
    fn a_charge_is_every_battery_s_and_goes_on_from_the_last_word() {
        let battery = |value, rate| tp::PartPower {
            battery: Some(tp::BatteryCharge { charge: Some(tp::Ramp { ut: 100.0, value, rate, ..Default::default() }), capacity: 1000.0, ..Default::default() }),
            ..Default::default()
        };
        let panel = |available_power| tp::PartPower { devices: vec![tp::PowerDevice { kind: tp::PowerDeviceKind::SolarPanel as i32, available_power, ..Default::default() }], ..Default::default() };
        let of = |parts: &[tp::PartPower]| Charge::of(parts.iter(), 110.0);
        assert_eq!(of(&[battery(500.0, -10.0), battery(990.0, 5.0), panel(0.0)]), Some(Charge { ut: 110.0, held: 1400.0, capacity: 2000.0, lit: false }));
        assert!(of(&[battery(500.0, 0.0), panel(0.0), panel(20.0)]).unwrap().lit);
        assert_eq!(of(&[panel(20.0)]), None);
    }

    #[test]
    fn batteries_are_judged_at_their_lowest() {
        let at = |ut, held, lit| Charge { ut, held, capacity: 1000.0, lit };
        let (ok, what) = battery(&[at(0.0, 1000.0, true), at(10.0, 990.0, false), at(40.0, 310.0, true), at(50.0, 800.0, true)]);
        assert!(ok && what.contains("31.0 % (at 40 s)") && what.contains("30 s in shadow"), "{what}");
        assert!(!battery(&[at(0.0, 1000.0, true), at(10.0, 290.0, false), at(20.0, 1000.0, true)]).0);
        assert!(!battery(&[]).0, "nothing seen proves nothing");
    }

    fn aboard(parts: &[u32], pilots: &[&str]) -> Aboard {
        Aboard { parts: parts.iter().copied().collect(), pilots: pilots.iter().map(|p| p.to_string()).collect() }
    }

    #[test]
    fn only_staging_takes_parts_and_nothing_takes_the_pilot() {
        let before = aboard(&[1, 2, 3, 4], &["Jeb"]);
        let staged = BTreeSet::from([3, 4]);
        assert!(whole(&before, &staged, &aboard(&[1, 2], &["Jeb"])).0);
        let (ok, what) = whole(&before, &staged, &aboard(&[1], &["Jeb"]));
        assert!(!ok && what.contains("[2]"), "{what}");
        let (ok, what) = whole(&before, &staged, &aboard(&[1, 2], &[]));
        assert!(!ok && what.contains("Jeb"), "{what}");
    }

    #[test]
    fn a_tick_that_is_slow_each_time_is_a_stall() {
        assert!(ticks(&[(1.0, 0.002), (1.02, 0.099)], None).0);
        let took = [(1.0, 0.002), (1.02, 0.15), (1.04, 0.002)];
        let (ok, what) = ticks(&took, Some(&[(1.0, 0.002), (1.02, 0.12), (1.04, 0.002)]));
        assert!(!ok && what.contains("1 of 3") && what.contains("150 ms at 1.02 s, run again 120 ms"), "{what}");
        // The machine's doing: another tick is slow the next time.
        let (ok, what) = ticks(&took, Some(&[(1.0, 0.15), (1.02, 0.002), (1.04, 0.002)]));
        assert!(ok && what.contains("150 ms at 1.02 s, run again 2 ms"), "{what}");
        // With nothing to compare it with it is one, and is said not to have
        // been slow again: the journal ends before it, or was not run.
        for again in [Some(&[(1.0, 0.002)][..]), None] {
            let (ok, what) = ticks(&took, again);
            assert!(!ok && what.contains("150 ms at 1.02 s, not run again"), "{what}");
        }
        assert!(!ticks(&[], None).0, "nothing timed proves nothing");
    }

    #[test]
    fn a_replay_ends_with_the_very_snapshot_or_another() {
        let at = |x| rp::Snapshot { tick: 9, ut: 0.18, vessels: vec![rp::VesselMotion { vessel: 1, position: Some(rp::Vec3d { x, y: 0.0, z: 0.0 }), ..Default::default() }], ..Default::default() };
        assert!(replayed(&at(600e3), Some(&at(600e3))).0);
        assert!(!replayed(&at(600e3), Some(&at(600e3 + 1e-9))).0, "a bit is another");
        assert!(!replayed(&at(600e3), Some(&rp::Snapshot { tick: 8, ..at(600e3) })).0, "it stops short");
        assert!(!replayed(&at(600e3), None).0);
    }

    #[test]
    fn a_reloaded_world_is_the_same_in_every_part_of_the_account() {
        let saved = Account { ut: 100.0, vessel: 1, aboard: aboard(&[1, 2], &["Jeb"]), mass: 2000.0, body: 1, position: Vec3d::new(700e3, 0.0, 0.0), orbit: Some(round(700e3, 800e3, 0.1, 0.2)) };
        assert!(reloaded(&saved, &saved).0);
        let near = Account { mass: 2000.0005, position: Vec3d::new(700e3, 0.5, 0.0), ..saved.clone() };
        assert!(reloaded(&saved, &near).0);
        for other in [
            Account { ut: 100.02, ..saved.clone() },
            Account { vessel: 2, ..saved.clone() },
            Account { aboard: aboard(&[1], &["Jeb"]), ..saved.clone() },
            Account { aboard: aboard(&[1, 2], &["Bob"]), ..saved.clone() },
            Account { mass: 2000.002, ..saved.clone() },
            Account { mass: f64::NAN, ..saved.clone() },
            Account { body: 2, ..saved.clone() },
            Account { position: Vec3d::new(700e3, 1.5, 0.0), ..saved.clone() },
            Account { orbit: Some(round(700e3, 800e3 + 2.0, 0.1, 0.2)), ..saved.clone() },
            Account { orbit: None, ..saved.clone() },
        ] {
            assert!(!reloaded(&saved, &other).0, "{other:?}");
        }
        // Leaving for good, neither has an apoapsis to compare.
        let away = OrbitalElements { semi_major_axis: -700e3, eccentricity: 2.0, ..round(700e3, 700e3, 0.0, 0.0) };
        let leaving = Account { orbit: Some(away), ..saved };
        assert!(reloaded(&leaving, &leaving).0);
    }
}
