//! The damping of rocking and rolling on the ground (`ROCKING_DAMPING`): what
//! the ground and a foot take out by giving under it. It is a moment that the
//! foot's patch on the ground can bear, against the motion and nothing
//! without it, so it never holds a craft up, holds it down or pushes it. (That
//! a craft tips where its weight leaves its base with it as without it is
//! `contacts.rs`'s, as is all that must hold with no damping at all.)

mod common;
use common::*;
use nova_physics::*;

fn flat(world: &mut World) {
    world.add_terrain(1, vec![V3::new(R, -80.0, -60.0), V3::new(R, 80.0, -60.0), V3::new(R, 0.0, 90.0)], vec![[0, 1, 2]]);
}

fn world(damping: f64) -> World {
    let mut w = World::new(Params { rocking_damping: damping, ..params() });
    flat(&mut w);
    w
}

fn part(id: u32, hulls: Vec<Vec<V3>>, mass_kg: f64) -> PartSpec {
    PartSpec { id, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls, mass_kg, joint: None, crash_tolerance_m_s: f64::INFINITY }
}

fn cuboid(lo: V3, hi: V3) -> Vec<V3> {
    (0..8).map(|i| V3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z })).collect()
}

/// The craft leaning by `lean` rad toward `heading` (from east to north), its
/// lowest point on the ground.
fn leaning(parts: &[PartSpec], lean: f64, heading: f64) -> RigidState {
    let way = V3::Y * heading.cos() + V3::Z * heading.sin();
    let rotation = Q::from_scaled_axis(V3::X.cross(way) * lean) * Q::from_rotation_arc(V3::Y, V3::X);
    let low = parts.iter().flat_map(|p| p.hulls.iter().flatten()).map(|&q| (rotation * q).x).fold(f64::INFINITY, f64::min);
    RigidState { position: V3::X * (R - low), velocity: V3::ZERO, rotation, angular_velocity: V3::ZERO }
}

fn step(world: &mut World, v: VesselHandle, g: f64) -> VesselReport {
    world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: -V3::X * g }]).vessels.remove(0)
}

/// Its energy, J/kg, from the ground up.
fn energy(world: &World, v: VesselHandle, g: f64) -> f64 {
    0.5 * world.centre_of_mass_velocity(v).length_squared() + 0.5 * world.angular_momentum(v).dot(world.state(v).angular_velocity) / world.mass(v) + g * (world.centre_of_mass(v).x - R)
}

/// The leans it swings to, degrees, and when it is last seen to turn, s.
fn swings(world: &mut World, v: VesselHandle, g: f64, seconds: f64) -> (Vec<f64>, f64) {
    let (mut leans, mut rest) = (Vec::new(), 0.0);
    for k in 0..(seconds / 0.02) as usize {
        step(world, v, g);
        let s = world.state(v);
        leans.push((s.rotation * V3::Y).cross(V3::X).length().asin().to_degrees());
        if s.angular_velocity.length() > 1e-3 {
            rest = (k + 1) as f64 * 0.02;
        }
    }
    let peaks = (1..leans.len() - 1).filter(|&i| leans[i] > leans[i - 1] && leans[i] >= leans[i + 1] && leans[i] > 0.02).map(|i| leans[i]).collect();
    (peaks, rest)
}

/// The more damping the sooner it is at rest, from every lean, and the
/// swings die from the first on.
#[test]
fn it_brings_a_rocking_craft_to_rest_sooner() {
    for lean in [0.5f64, 1.0, 2.0, 4.0, 8.0] {
        let parts = vec![part(1, vec![prism(24, 0.0, 4.0, 0.45)], 3600.0)];
        let runs = [0.0, ROCKING_DAMPING / 2.0, ROCKING_DAMPING, ROCKING_DAMPING * 2.0].map(|damping| {
            let mut w = world(damping);
            let v = w.add_vessel(parts.clone(), leaning(&parts, lean.to_radians(), 0.4), false);
            swings(&mut w, v, G0, 30.0)
        });
        println!("from {lean} degrees: at rest after {:?} s, first swings {:.2?}", runs.each_ref().map(|r| r.1), runs.each_ref().map(|r| r.0[0]));
        for (less, more) in runs.iter().zip(&runs[1..]) {
            assert!(more.1 < less.1 && more.0[0] < less.0[0], "from {lean} degrees");
            assert!(more.0.windows(2).all(|p| p[1] < p[0]), "a swing grew: {:?}", more.0);
        }
    }
}

/// However strong it is made, all the ground does is push, and only where the
/// foot is; and in no step does the craft's energy rise, whatever begins or
/// ends in it. Dropped on an edge, rocking, rolling round its rim, sliding.
#[test]
fn the_ground_only_pushes_and_only_under_the_foot() {
    for damping in [0.0, ROCKING_DAMPING, 2.0, 100.0] {
        for (lean, down, along, roll) in [(0.05, 0.0, 0.0, 0.0), (0.1, 3.0, 0.0, 0.0), (0.2, 1.0, 0.0, 0.5), (0.03, 2.0, 3.0, 0.0), (0.0, 0.0, 0.0, 0.4)] {
            let radius = 0.9;
            let parts = vec![part(1, vec![prism(16, 0.0, 3.0, radius)], 3000.0)];
            let mut w = world(damping);
            let mut s = leaning(&parts, lean, 0.4);
            s.position += V3::X * 0.013;
            s.velocity = -V3::X * down + V3::Y * along;
            s.angular_velocity = V3::Z.cross(V3::Y * 0.6 + V3::Z * 0.8) * roll + V3::Y * roll;
            let v = w.add_vessel(parts, s, false);
            let mut last = energy(&w, v, G0);
            let (mut gain, mut outside) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for _ in 0..500 {
                let before = (w.centre_of_mass(v), w.state(v).position);
                let r = step(&mut w, v, G0);
                let now = energy(&w, v, G0);
                gain = gain.max(now - last);
                last = now;
                let f = r.contact_force;
                assert!(f.x >= -1e-6, "it pulls: {f:?}");
                // (Not once it has fallen over and lies on its side.)
                let s = w.state(v);
                if f.x > 1.0 && (s.rotation * V3::Y).x > 0.5 {
                    // Where the push goes through the ground, but for how
                    // far the craft moved in the step.
                    let com = w.centre_of_mass(v);
                    let moved = (com - before.0).length() + (s.position - before.1).length();
                    let through = com + f.cross(r.contact_torque) / f.length_squared();
                    let through = through - f * ((through.x - R) / f.x);
                    let off = through - s.position;
                    outside = outside.max((off - V3::X * off.x).length() - radius - moved);
                }
            }
            println!("damping {damping}, lean {lean}, {down} m/s down, {along} along, roll {roll}: energy up by at most {gain:.1e} J/kg in a step, the push at most {outside:.4} m outside the foot");
// (With damping what the push may move over is taken as round,
            // and a patch on an edge is not quite: a few millimetres at the
            // damping it has, and however much it has, a few hundredths.)
            let most = if damping == 0.0 { 0.0 } else { radius * if damping <= ROCKING_DAMPING { 0.005 } else { 0.04 } };
            assert!(outside < most, "pushed from {outside} m outside the foot");
            assert!(gain < 1e-6, "gained {gain} J/kg in a step");
        }
    }
}

/// It has no direction of its own: a round craft swings the same whichever
/// way it leans. Nor does it matter what the foot is made of: one slab, or
/// pads at its corners that carry the same load in the same places.
#[test]
fn it_is_the_same_every_way_and_on_several_feet() {
    let first = |parts: &[PartSpec], lean: f64, heading: f64| {
        let mut w = world(ROCKING_DAMPING);
        let v = w.add_vessel(parts.to_vec(), leaning(parts, lean, heading), false);
        swings(&mut w, v, G0, 3.0).0[0]
    };
    let round = [part(1, vec![prism(32, 0.0, 4.0, 0.8)], 3000.0)];
    let turn = std::f64::consts::TAU / 32.0;
    let ways: Vec<f64> = (0..8).map(|k| first(&round, 0.05, (4 * k) as f64 * turn)).collect();
    println!("every way: {ways:.5?}");
    assert!(ways.iter().all(|s| (s / ways[0] - 1.0).abs() < 1e-3), "{ways:?}");

    // A body on a slab; and on four pads of a slab's height at its corners.
    let body = cuboid(V3::new(-1.0, 0.5, -1.0), V3::new(1.0, 3.0, 1.0));
    let slab = cuboid(V3::new(-1.0, 0.0, -1.0), V3::new(1.0, 0.5, 1.0));
    let pads: Vec<Vec<V3>> = [(-1.0, -1.0), (-1.0, 0.6), (0.6, -1.0), (0.6, 0.6)].iter().map(|&(x, z)| cuboid(V3::new(x, 0.0, z), V3::new(x + 0.4, 0.5, z + 0.4))).collect();
    let craft = |feet: Vec<Vec<Vec<V3>>>| -> Vec<PartSpec> {
        let n = feet.len() as f64;
        let mut out = vec![part(1, vec![body.clone()], 4000.0)];
        for (i, hulls) in feet.into_iter().enumerate() {
            let joint = JointSpec { at: V3::Y * 0.5, axis: V3::Y, node_size: 1, breaking_force_kn: 1e9, breaking_torque_knm: 1e9, surface: false };
            out.push(PartSpec { parent: Some(0), joint: Some(joint), ..part(i as u32 + 2, hulls, 4.0 / n) });
        }
        out
    };
    let one = first(&craft(vec![vec![slab]]), 0.05, 0.0);
    let together = first(&craft(vec![pads.clone()]), 0.05, 0.0);
    let apart = first(&craft(pads.into_iter().map(|p| vec![p]).collect()), 0.05, 0.0);
    println!("on a slab {one:.4}, on four pads of one part {together:.4}, of four {apart:.4} degrees");
    assert!((one / apart - 1.0).abs() < 0.02 && (one / together - 1.0).abs() < 0.02);
}

/// It changes smoothly with how far a craft leans and with what it weighs.
#[test]
fn it_is_smooth_in_lean_and_load() {
    let parts = vec![part(1, vec![cuboid(V3::new(-0.5, 0.0, -0.5), V3::new(0.5, 4.0, 0.5))], 3000.0)];
    // What one step of falling back at 0.1 rad/s loses to it, J/kg.
    let lost = |lean: f64, g: f64| {
        let run = |damping: f64| {
            let mut w = world(damping);
            let mut s = leaning(&parts, lean, 0.0);
            let edge = s.position + s.rotation * V3::new(-0.5, 0.0, 0.0);
            let edge = if (edge.x - R).abs() < 1e-6 { edge } else { s.position + s.rotation * V3::new(0.5, 0.0, 0.0) };
            s.angular_velocity = -V3::X.cross(V3::Y) * 0.1;
            s.velocity = s.angular_velocity.cross(s.position - edge);
            let v = w.add_vessel(parts.clone(), s, false);
            step(&mut w, v, g);
            energy(&w, v, g)
        };
        run(0.0) - run(ROCKING_DAMPING)
    };
    let leans: Vec<f64> = (0..60).map(|i| lost(0.02 + 0.002 * i as f64, G0)).collect();
    let loads: Vec<f64> = (0..60).map(|i| lost(0.05, 0.2 * i as f64)).collect();
    for (name, l) in [("lean", &leans), ("load", &loads)] {
        let most = l.iter().copied().fold(0.0, f64::max);
        let jump = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        println!("{name}: {:.3e} to {:.3e} J/kg, at most {jump:.1e} from one to the next", l[0], l[l.len() - 1]);
        assert!(l.iter().all(|&x| x >= -1e-9), "it gives: {l:?}");
        // (It goes as the load's root: the first of sixty steps of load is
        // the largest, an eighth of all.)
        assert!(most > 1e-5 && jump < 0.15 * most, "it jumps by {jump} of {most} with {name}");
    }
    assert!(loads[0].abs() < 1e-12, "no load, no moment: {}", loads[0]);
}

/// A craft that slides, or turns on the spot, does so as without it: only
/// friction acts on it.
#[test]
fn sliding_and_turning_on_the_spot_are_frictions() {
    for (along, turning) in [(6.0, 0.0), (0.0, 2.0), (3.0, 1.0)] {
        let run = |damping: f64| {
            let parts = vec![part(1, vec![prism(16, 0.0, 0.5, 1.5)], 2000.0)];
            let mut w = world(damping);
            let v = w.add_vessel(parts, RigidState { position: V3::X * R, velocity: V3::Y * along, rotation: Q::from_rotation_arc(V3::Y, V3::X), angular_velocity: V3::X * turning }, false);
            (0..20).for_each(|_| drop(step(&mut w, v, G0)));
            (w.centre_of_mass_velocity(v), w.state(v).angular_velocity)
        };
        let (with, without) = (run(ROCKING_DAMPING), run(0.0));
        println!("{along} m/s, {turning} rad/s: {without:.5?}");
        assert!((with.0 - without.0).length() < 1e-6 && (with.1 - without.1).length() < 1e-6, "{with:?}, not {without:?}");
    }
}

/// The moment is borne by the craft: the joint above the foot bends by as
/// much less or more as the moment of the ground on the foot differs.
#[test]
fn a_foots_joint_bears_it() {
    let foot = cuboid(V3::new(-0.6, 0.0, -0.6), V3::new(0.6, 0.4, 0.6));
    let top = cuboid(V3::new(-0.6, 0.4, -0.6), V3::new(0.6, 4.0, 0.6));
    let joint = JointSpec { at: V3::Y * 0.4, axis: V3::Y, node_size: 1, breaking_force_kn: 1e9, breaking_torque_knm: 1e9, surface: false };
    let parts = vec![part(1, vec![top], 3000.0), PartSpec { parent: Some(0), joint: Some(joint), ..part(2, vec![foot], 1.0) }];
    // The same motion, and then one step with it and one without.
    let mut without = world(0.0);
    let v = without.add_vessel(parts.clone(), leaning(&parts, 0.06, 0.0), false);
    (0..12).for_each(|_| drop(step(&mut without, v, G0)));
    let s = without.state(v);
    let mut with = world(1.0);
    let u = with.add_vessel(parts.clone(), s, false);
    let (a, b) = (step(&mut without, v, G0), step(&mut with, u, G0));
    let about_joint = |w: &World, h: VesselHandle, r: &VesselReport| {
        let s = w.state(h);
        r.contact_torque - (s.position + s.rotation * (V3::Y * 0.4) - w.centre_of_mass(h)).cross(r.contact_force)
    };
    let ground = (about_joint(&with, u, &b) - about_joint(&without, v, &a)).length();
    let bent = (with.joint_loads(u)[0].bending_n_m - without.joint_loads(v)[0].bending_n_m).abs();
    println!("the ground's moment about the joint differs by {ground:.1} N m, its bending by {bent:.1}");
    assert!(ground > 500.0 && (bent / ground - 1.0).abs() < 0.02);
}
