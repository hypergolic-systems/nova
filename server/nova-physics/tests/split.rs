//! Pieces of a split (design §5.5): two bodies made from one rigid vessel
//! start where its parts were, colliders overlapping where the parts'
//! hulls did. They were one body: that overlap was never a collision, and
//! is not one after the split either. They collide again once they have
//! come apart.

mod common;
use common::*;
use nova_physics::*;

fn cube(half: f64) -> Vec<V3> {
    let mut pts = Vec::new();
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                pts.push(V3::new(sx, sy, sz) * half);
            }
        }
    }
    pts
}

fn block(at: V3) -> (Vec<PartSpec>, RigidState) {
    let part = PartSpec {
        id: 1,
        parent: None,
        pose: (V3::ZERO, Q::IDENTITY),
        hulls: vec![cube(0.5)],
        mass_kg: 1000.0,
        joint: None,
        crash_tolerance_m_s: 6.0,
    };
    let state = RigidState {
        position: at,
        velocity: V3::ZERO,
        rotation: Q::IDENTITY,
        angular_velocity: V3::ZERO,
    };
    (vec![part], state)
}

/// Two blocks overlapping by 0.4 m: kept apart (pieces of one split) they
/// pass through each other untouched; not, they are pushed apart.
fn overlap(keep_apart: bool) -> (V3, V3, bool) {
    let mut world = World::new(params());
    let (pa, sa) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let (pb, sb) = block(V3::new(R + 100_000.0, 0.6, 0.0));
    let a = world.add_vessel(pa, sa, false);
    let b = world.add_vessel(pb, sb, false);
    if keep_apart {
        world.keep_apart(a, b);
    }
    let mut touched = false;
    for _ in 0..10 {
        let r = world.step(&[]);
        touched |= r
            .vessels
            .iter()
            .any(|v| !v.touching.is_empty() || !v.crashed.is_empty());
    }
    (world.state(a).velocity, world.state(b).velocity, touched)
}

#[test]
fn pieces_of_a_split_do_not_collide_while_they_overlap() {
    let (va, vb, touched) = overlap(true);
    assert_eq!(
        (va, vb, touched),
        (V3::ZERO, V3::ZERO, false),
        "kept apart: nothing between them"
    );
    let (va, vb, _) = overlap(false);
    assert!(
        vb.y - va.y > 0.0,
        "not kept apart, the overlap pushes them apart: {va:?} {vb:?}"
    );
}

/// Once their colliders' bounds no longer overlap, they are two vessels
/// like any others: driven back together, they touch.
#[test]
fn pieces_collide_again_once_apart() {
    let mut world = World::new(params());
    let (pa, sa) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let (pb, mut sb) = block(V3::new(R + 100_000.0, 0.6, 0.0));
    sb.velocity = V3::new(0.0, 1.0, 0.0);
    let a = world.add_vessel(pa, sa, false);
    let b = world.add_vessel(pb, sb, false);
    world.keep_apart(a, b);
    // Away, until clear.
    for _ in 0..100 {
        world.step(&[]);
    }
    assert!(
        world.kept_apart_from(a).is_empty(),
        "apart: no longer kept apart"
    );
    // And back.
    let back = V3::new(0.0, -2.0, 0.0);
    let mut touched = false;
    for _ in 0..200 {
        let s = world.state(b);
        let r = world.step(&[VesselInput {
            handle: b,
            loads: vec![PartLoad {
                part: 0,
                force: back * 1000.0,
                at: s.position,
                torque: V3::ZERO,
            }],
            gravity: V3::ZERO,
        }]);
        touched |= r.vessels.iter().any(|v| !v.touching.is_empty());
    }
    assert!(touched, "they collide again");
}

/// Only colliders whose shapes intersect are kept apart: two pieces that
/// do not overlap collide at once.
#[test]
fn only_overlapping_shapes_are_kept_apart() {
    let mut world = World::new(params());
    let (pa, sa) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let (pb, sb) = block(V3::new(R + 100_000.0, 1.2, 0.0));
    let a = world.add_vessel(pa, sa, false);
    let b = world.add_vessel(pb, sb, false);
    world.keep_apart(a, b);
    assert_eq!(world.kept_apart_pairs(), 0);
}

/// However they overlap, a pair is kept apart for `KEEP_APART_S` at most.
#[test]
fn a_pair_is_kept_apart_for_two_seconds_at_most() {
    let mut world = World::new(params());
    let (pa, sa) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let (pb, sb) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let a = world.add_vessel(pa, sa, false);
    let b = world.add_vessel(pb, sb, false);
    world.keep_apart(a, b);
    assert_eq!(world.kept_apart_pairs(), 1);
    let steps = (KEEP_APART_S / params().dt).round() as usize;
    for _ in 0..steps - 1 {
        world.step(&[]);
    }
    assert_eq!(world.kept_apart_pairs(), 1, "coincident, still kept apart before the end");
    world.step(&[]);
    assert_eq!(world.kept_apart_pairs(), 0, "and let go at {KEEP_APART_S} s");
}

/// A pair kept apart that moves deeper into each other is colliding: it
/// is let go, and stops.
#[test]
fn a_pair_moving_into_each_other_collides() {
    let mut world = World::new(params());
    let (pa, sa) = block(V3::new(R + 100_000.0, 0.0, 0.0));
    let (pb, mut sb) = block(V3::new(R + 100_000.0, 0.9, 0.0));
    sb.velocity = V3::new(0.0, -1.0, 0.0);
    let a = world.add_vessel(pa, sa, false);
    let b = world.add_vessel(pb, sb, false);
    world.keep_apart(a, b);
    assert_eq!(world.kept_apart_pairs(), 1);
    for _ in 0..25 {
        world.step(&[]);
    }
    assert_eq!(world.kept_apart_pairs(), 0);
    let gap = world.state(b).position.y - world.state(a).position.y;
    assert!(gap > 0.8, "b was stopped on a, not passed through it: {gap} m apart");
}
