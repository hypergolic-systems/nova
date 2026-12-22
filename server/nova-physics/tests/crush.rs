//! What a part destroyed in a crash is worth to the rest (architecture
//! §5.9 *Crash*, VES-3): it takes out of the vessel's motion no more than the
//! energy its own mass has at its crash tolerance, and the parts left keep
//! the rest and meet the ground with it, each judged by its own.
//!
//! The parts destroyed are taken out after each step, as the server does.

mod common;
use common::*;
use nova_physics::*;

const G: f64 = 9.81;

/// A part as the tests lay it out: its hull in the craft's axes (+Y up the
/// stack), mass and tolerance.
#[derive(Clone)]
struct Piece {
    hull: Vec<V3>,
    kg: f64,
    tolerance: f64,
}

/// A Mk1 pod on an FL-T400 on a Swivel, its foot at the origin: the pod
/// first, each on the next.
fn lander() -> Vec<Piece> {
    let cone = |mut p: Vec<V3>| {
        for v in p.iter_mut().filter(|v| v.y > 4.0) {
            (v.x, v.z) = (v.x / 2.0, v.z / 2.0);
        }
        p
    };
    vec![
        Piece { hull: cone(prism(24, 3.4, 4.5, 0.625)), kg: 840.0, tolerance: 14.0 },
        Piece { hull: prism(24, 1.5, 3.4, 0.625), kg: 1240.0, tolerance: 6.0 },
        Piece { hull: prism(24, 0.0, 1.5, 0.45), kg: 1500.0, tolerance: 7.0 },
    ]
}

/// The lander on two boosters beside its tank, whose feet are level with
/// the engine's: three parts to strike at once.
fn wide() -> Vec<Piece> {
    let mut v = lander();
    for side in [-1.2, 1.2] {
        v.push(Piece { hull: prism(12, 0.0, 3.0, 0.3).into_iter().map(|p| p + V3::X * side).collect(), kg: 400.0, tolerance: 7.0 });
    }
    v
}

/// A body of a crash: the vessel, and which pieces are still in it.
struct Craft {
    handle: VesselHandle,
    left: Vec<usize>,
}

fn specs(pieces: &[Piece], left: &[usize]) -> Vec<PartSpec> {
    let joint = |i: usize| JointSpec { at: V3::Y * pieces[i].hull.iter().map(|p| p.y).fold(f64::MIN, f64::max), axis: V3::Y, node_size: 1, breaking_force_kn: 1e9, breaking_torque_knm: 1e9, surface: false };
    left.iter()
        .enumerate()
        .map(|(k, &i)| PartSpec {
            id: i as u32 + 1,
            parent: (k > 0).then_some(0),
            pose: (V3::ZERO, Q::IDENTITY),
            hulls: vec![pieces[i].hull.clone()],
            mass_kg: pieces[i].kg,
            joint: (k > 0).then(|| joint(i)),
            crash_tolerance_m_s: pieces[i].tolerance,
        })
        .collect()
}

/// One loss: the step, the piece, what it struck at, and the energy of
/// everything before the step (with what gravity gave in it) and after it,
/// about the ground, J.
#[derive(Clone, Debug, PartialEq)]
struct Loss {
    step: usize,
    pieces: Vec<usize>,
    struck: Vec<f64>,
    before: f64,
    after: f64,
    /// The pod's speed after it, m/s.
    left_at: f64,
}

fn energy(w: &World, v: VesselHandle, spin: V3) -> f64 {
    let s = w.state(v);
    let com = w.centre_of_mass(v);
    let u = w.centre_of_mass_velocity(v) - spin.cross(com);
    let rate = s.angular_velocity - spin;
    let about = w.angular_momentum(v) - spin_momentum(w, v, spin);
    0.5 * (w.mass(v) * u.length_squared() + rate.dot(about))
}

/// The angular momentum it would have turning with the ground.
fn spin_momentum(w: &World, v: VesselHandle, spin: V3) -> V3 {
    let kg: Vec<f64> = Vec::new();
    let p = w.mass_properties_at(v, &kg);
    let q = w.state(v).rotation * p.principal_frame;
    q * (p.principal * (q.inverse() * spin))
}

#[derive(Clone, Copy)]
struct Fall {
    down: f64,
    along: f64,
    /// Off the vertical, rad: 0 on its foot, π/2 on its side, π on its nose.
    lean: f64,
    turning: bool,
}

/// `pieces` dropped on flat ground: its losses, and what is left and how
/// fast the last of it moves over the ground after 6 s.
fn fall(pieces: &[Piece], f: Fall) -> (Vec<Loss>, Vec<usize>, f64) {
    let spin = if f.turning { omega() } else { V3::ZERO };
    let mut w = World::new(params());
    let at = |e: f64, n: f64| V3::new(R, e, n);
    w.add_terrain(1, vec![at(-300.0, -300.0), at(300.0, -300.0), at(0.0, 500.0)], vec![[0, 1, 2]]);
    let rotation = Q::from_scaled_axis(V3::Z * f.lean) * Q::from_rotation_arc(V3::Y, V3::X);
    let low = pieces.iter().flat_map(|p| &p.hull).map(|&p| (rotation * p).x).fold(f64::INFINITY, f64::min);
    let position = V3::X * (R - low + 0.013 + f.down * 0.013);
    let state = RigidState { position, velocity: spin.cross(position) - V3::X * f.down + V3::Y * f.along, rotation, angular_velocity: spin };
    let left: Vec<usize> = (0..pieces.len()).collect();
    let mut crafts = vec![Craft { handle: w.add_vessel(specs(pieces, &left), state, false), left }];
    let mut losses = Vec::new();
    for k in 0..300 {
        w.set_planet_rotation(Q::from_scaled_axis(spin * (k as f64 * 0.02)), spin);
        let (h, g) = (crafts[0].handle, -V3::X * G);
        let (e, m, u) = (energy(&w, h, spin), w.mass(h), w.centre_of_mass_velocity(h) - spin.cross(w.centre_of_mass(h)));
        let inputs = [VesselInput { handle: h, loads: Vec::new(), gravity: g }];
        let r = w.step(&inputs);
        let v = &r.vessels[0];
        if v.crashed.is_empty() {
            continue;
        }
        let after = energy(&w, h, spin);
        let free = e + m * (u.dot(g) * 0.02 + 0.5 * G * G * 0.02 * 0.02);
        let c = &mut crafts[0];
        let gone: Vec<usize> = v.crashed.iter().map(|&i| c.left[i]).collect();
        let s = w.state(h);
        w.remove_vessel(h);
        c.left.retain(|i| !gone.contains(i));
        let left_at = (s.velocity - spin.cross(s.position)).length();
        losses.push(Loss { step: k, pieces: gone, struck: v.impact_speeds.clone(), before: free, after, left_at });
        if c.left.is_empty() {
            return (losses, Vec::new(), 0.0);
        }
        c.handle = w.add_vessel(specs(pieces, &c.left), s, false);
    }
    let h = crafts[0].handle;
    let speed = (w.centre_of_mass_velocity(h) - spin.cross(w.centre_of_mass(h))).length();
    (losses, crafts.remove(0).left, speed)
}

fn worth(pieces: &[Piece], gone: &[usize]) -> f64 {
    gone.iter().map(|&i| 0.5 * pieces[i].kg * pieces[i].tolerance.powi(2)).sum()
}

const UPRIGHT: Fall = Fall { down: 0.0, along: 0.0, lean: 0.0, turning: false };

/// However it strikes, and whatever it loses: no crash adds energy, and the
/// parts destroyed have taken out no more than they are worth.
#[test]
fn a_destroyed_part_takes_no_more_than_it_is_worth() {
    let mut crashes = 0;
    for (name, pieces) in [("lander", lander()), ("wide", wide())] {
        for down in [5.0, 7.5, 9.0, 13.0, 20.0, 50.0, 90.0, 200.0] {
            for along in [0.0, 3.0, 40.0] {
                for lean in [0.0f64, 0.4, 3.0, 20.0, 60.0, 89.0, 90.0, 91.0, 120.0, 180.0] {
                    for turning in [false, true] {
                        let what = format!("{name}, {down} down, {along} along, {lean}° off, turning {turning}");
                        let (losses, left, speed) = fall(&pieces, Fall { down, along, lean: lean.to_radians(), turning });
                        for l in &losses {
                            crashes += 1;
                            let (took, worth) = (l.before - l.after, worth(&pieces, &l.pieces));
                            assert!(l.after <= l.before * (1.0 + 1e-9), "{what}: energy added: {l:?}");
                            assert!(took <= worth + 1e-3 * l.before.max(worth), "{what}: {took} J taken by parts worth {worth}: {l:?}");
                            for (&i, &s) in l.pieces.iter().zip(&l.struck) {
                                assert!(s > pieces[i].tolerance, "{what}: {l:?}");
                            }
                        }
                        assert!(left.is_empty() || speed < down.hypot(along) + 1.0, "{what}: {speed} m/s in the end");
                    }
                }
            }
        }
    }
    println!("{crashes} losses");
}

/// Dropped on its foot: which parts are left at each speed. The faster it
/// comes down the fewer, what is destroyed first is no faster for it, and
/// at 90 and 200 m/s nothing is left. The speed the rest have after each
/// loss never falls as the speed rises.
#[test]
fn the_faster_it_strikes_the_less_is_left_and_the_faster() {
    let pieces = lander();
    let mut last: Option<(usize, Vec<f64>)> = None;
    let mut best = 0.0f64;
    let mut table = Vec::new();
    for k in 0..=780 {
        let down = 5.0 + k as f64 * 0.25;
        let (losses, left, _) = fall(&pieces, Fall { down, ..UPRIGHT });
        // Its speed at the ground, with what it fell to it.
        let speeds: Vec<f64> = losses.iter().map(|l| l.left_at).collect();
        if left.contains(&0) {
            best = losses.first().map_or(best, |l| best.max(l.struck[0]));
        }
        if [8.0, 13.0, 20.0, 50.0, 90.0, 200.0].contains(&down) {
            table.push(format!("{down:5} m/s: left {left:?}; {:?}", losses.iter().map(|l| (l.pieces.clone(), l.struck[0], l.left_at)).collect::<Vec<_>>()));
        }
        if let Some((n, before)) = &last {
            assert!(left.len() <= *n, "more left at {down} m/s ({left:?}) than slower ({n})");
            for (now, then) in speeds.iter().zip(before) {
                assert!(now >= &(then - 0.02), "slower after a faster strike: {speeds:?} at {down} m/s, {before:?} before");
            }
        }
        if down >= 90.0 {
            assert!(left.is_empty(), "{left:?} left at {down} m/s");
        }
        last = Some((left.len(), speeds));
    }
    println!("{}\nthe pod is left up to {best:.2} m/s at the ground", table.join("\n"));
}

/// Below every tolerance nothing gives way.
#[test]
fn nothing_gives_way_below_its_tolerance() {
    for lean in [0.0f64, 2.0, 90.0, 180.0] {
        let (losses, left, _) = fall(&lander(), Fall { down: 5.0, lean: lean.to_radians(), ..UPRIGHT });
        assert!(losses.is_empty() && left.len() == 3, "{lean}°: {losses:?}");
    }
}

/// A part that is worth more than the whole's energy stops it, as one that
/// holds would.
#[test]
fn a_part_worth_more_than_the_blow_stops_it() {
    let mut w = World::new(params());
    let at = |e: f64, n: f64| V3::new(R, e, n);
    w.add_terrain(1, vec![at(-300.0, -300.0), at(300.0, -300.0), at(0.0, 500.0)], vec![[0, 1, 2]]);
    let pieces = [
        Piece { hull: prism(8, 0.0, 1.0, 1.0), kg: 500.0, tolerance: 1e9 },
        // A long beam that strikes with the tip of its far end: what the
        // blow has to stop there is a fraction of the beam's mass.
        Piece { hull: prism(4, -0.1, 0.0, 0.2).into_iter().flat_map(|p| [p, p + V3::X * 29.0]).chain([V3::new(30.0, -1.0, 0.0)]).collect(), kg: 4000.0, tolerance: 9.9 },
    ];
    let rotation = Q::from_rotation_arc(V3::Y, V3::X);
    let state = RigidState { position: V3::X * (R + 1.01), velocity: -V3::X * 10.0, rotation, angular_velocity: V3::ZERO };
    let v = w.add_vessel(specs(&pieces, &[0, 1]), state, false);
    let r = w.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: V3::ZERO }]);
    assert_eq!(r.vessels[0].crashed, [1]);
    let s = w.state(v);
    let foot = s.velocity + s.angular_velocity.cross(s.rotation * V3::new(30.0, -1.0, 0.0));
    assert!(foot.x > -1e-3, "its foot goes on at {} m/s", foot.x);
}

/// Two vessels meet: what one gives the other is what it gets, whatever is
/// destroyed, and the energy lost in each crash is no more than the parts
/// destroyed are worth. The faster, the more is destroyed, as far as Rapier
/// sees them meet: it looks once a step, and has parts of a metre or two
/// pass at much over their length a step.
#[test]
fn vessels_that_crash_keep_their_momentum() {
    for (tilt, offset) in [(0.0f64, 0.0), (0.3, 0.2), (1.57, 0.4)] {
        let mut most = 0;
        for closing in [4.0, 9.0, 16.0, 25.0, 40.0, 60.0, 80.0, 120.0] {
            let pieces = lander();
            let mut w = World::new(params());
            let all = vec![0, 1, 2];
            // The first goes up to the second, its nose to the other's foot.
            let a = RigidState { position: V3::X * R, velocity: V3::Y * closing, rotation: Q::IDENTITY, angular_velocity: V3::ZERO };
            let b = RigidState { position: V3::X * R + V3::new(offset, 4.6 + 2.0 * tilt, 0.0), rotation: Q::from_scaled_axis(V3::Z * tilt), velocity: V3::ZERO, ..a };
            let mut crafts = vec![
                Craft { handle: w.add_vessel(specs(&pieces, &all), a, false), left: all.clone() },
                Craft { handle: w.add_vessel(specs(&pieces, &all), b, false), left: all.clone() },
            ];
            let sums = |w: &World, crafts: &[Craft]| {
                crafts.iter().fold((V3::ZERO, V3::ZERO, 0.0), |(p, l, e), c| {
                    let (m, u, x) = (w.mass(c.handle), w.centre_of_mass_velocity(c.handle), w.centre_of_mass(c.handle) - V3::X * R);
                    (p + u * m, l + x.cross(u * m) + w.angular_momentum(c.handle), e + energy(w, c.handle, V3::ZERO))
                })
            };
            let (mut lost, mut arms) = (0, 0.0f64);
            for _ in 0..200 {
                let before = sums(&w, &crafts);
                let inputs: Vec<VesselInput> = crafts.iter().map(|c| VesselInput { handle: c.handle, loads: Vec::new(), gravity: V3::ZERO }).collect();
                let r = w.step(&inputs);
                let after = sums(&w, &crafts);
                assert!((after.0 - before.0).length() < 1e-6 * (1.0 + before.0.length()), "{closing} m/s: momentum {before:?} to {after:?}");
                arms = arms.max((after.1 - before.1).length() / before.0.length().max(1.0));
                // (Rapier's own contacts add up to 0.05 % at 60 m/s and over,
                // with nothing destroyed.)
                assert!(after.2 <= before.2 * (1.0 + 1e-3) + 1e-6, "{closing} m/s: energy {} to {}", before.2, after.2);
                let mut worth_j = 0.0;
                for c in crafts.iter_mut() {
                    let v = r.vessels.iter().find(|v| v.handle == c.handle).unwrap();
                    if v.crashed.is_empty() {
                        continue;
                    }
                    let gone: Vec<usize> = v.crashed.iter().map(|&i| c.left[i]).collect();
                    lost += gone.len();
                    worth_j += worth(&pieces, &gone);
                    let s = w.state(c.handle);
                    w.remove_vessel(c.handle);
                    c.left.retain(|i| !gone.contains(i));
                    if !c.left.is_empty() {
                        c.handle = w.add_vessel(specs(&pieces, &c.left), s, false);
                    }
                }
                if worth_j > 0.0 {
                    assert!(before.2 - after.2 <= worth_j * (1.0 + 1e-3) + 1e-3 * before.2, "{closing} m/s: {} J lost, {worth_j} worth", before.2 - after.2);
                }
                crafts.retain(|c| !c.left.is_empty());
            }
            println!("tilt {tilt}, {closing} m/s: {lost} parts destroyed, momentum's line off by {arms:.4} m, left {:?}", crafts.iter().map(|c| &c.left).collect::<Vec<_>>());
            // Where they are is where the step that stopped them whole has
            // them: a small part of the way they had to go in it.
            assert!(arms < 0.01 + 0.15 * closing * 0.02, "{closing} m/s: their momentum's line has moved {arms} m");
            if closing <= 40.0 {
                assert!(lost >= most, "fewer destroyed at {closing} m/s");
                most = lost;
            }
        }
        assert!(most > 0, "nothing was destroyed");
    }
}

/// The same crash gives the same bits.
#[test]
fn a_crash_repeats() {
    let f = Fall { down: 13.0, along: 4.0, lean: 0.7, turning: true };
    assert_eq!(fall(&wide(), f), fall(&wide(), f));
}
