//! Mass properties of a vessel (specs/design/control.md CTL-21). A vessel
//! the server's physics holds is controlled with its body's own
//! ([`crate::physics::Physics::attitude_mass`], [`from_principal`]): the
//! centre of mass the physics turns it about, its parts' masses at their
//! colliders. Otherwise (no body: off the physics, a scratch copy) they are
//! worked out here from its parts' poses: each part's current mass at its
//! origin, with the inertia of a uniform box the size of its bounding box,
//! each part where the rigid vessel's rest layout puts it. Root axes,
//! protocol axes (a part's stack axis +Z).

use super::Pose;
use crate::world::{quat_rotate, relative_pose, PartId, Vessel};

/// What a part with no bounding box is taken to be: a 1.25 m cube.
const DEFAULT_SIZE: f64 = 1.25;

/// Total mass, centre of mass and inertia tensor about it, in the root's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassProps {
    pub mass: f64,
    pub com: [f64; 3],
    pub inertia: [[f64; 3]; 3],
}

impl MassProps {
    pub const ZERO: MassProps = MassProps { mass: 0.0, com: [0.0; 3], inertia: [[0.0; 3]; 3] };
}

/// A part's pose in the rigid vessel: its rest pose relative to the root.
pub fn pose_of(vessel: &Vessel, part: PartId) -> Option<Pose> {
    relative_pose(vessel, part).map(|r| Pose { position: r.offset, rotation: r.rotation })
}

/// The rotation matrix of a unit quaternion `[x, y, z, w]`, columns the
/// rotated axes.
fn matrix(q: [f64; 4]) -> [[f64; 3]; 3] {
    let x = quat_rotate(q, [1.0, 0.0, 0.0]);
    let y = quat_rotate(q, [0.0, 1.0, 0.0]);
    let z = quat_rotate(q, [0.0, 0.0, 1.0]);
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
}

/// A part's box in its own protocol axes: full edge lengths. The
/// catalogue's bounds are `(min, max)` in KSP's part axes, whose Y and Z the
/// protocol swaps.
fn part_box(bounds: Option<([f64; 3], [f64; 3])>) -> [f64; 3] {
    match bounds {
        Some((min, max)) => [max[0] - min[0], max[2] - min[2], max[1] - min[1]],
        None => [DEFAULT_SIZE; 3],
    }
}

/// Mass properties given as principal moments about the centre of mass,
/// with the rotation taking the principal axes into the root's (as the
/// server's physics holds a body's): the tensor in the root's axes.
pub fn from_principal(mass: f64, com: [f64; 3], principal: [f64; 3], frame: [f64; 4]) -> MassProps {
    let r = matrix(frame);
    let mut inertia = [[0.0; 3]; 3];
    for (i, row) in inertia.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| r[i][k] * principal[k] * r[j][k]).sum();
        }
    }
    MassProps { mass, com, inertia }
}

/// The vessel's mass properties at `ut`; `kerbal_kg` is a kerbal's mass
/// ([`crate::world::Part::mass`]). A vessel with no mass gives zeros.
pub fn mass_props(vessel: &Vessel, ut: f64, kerbal_kg: f64) -> MassProps {
    // Each part: (mass, its origin in root axes, its own box inertia in root
    // axes). Not the box's centre: an engine's box hangs well below its
    // origin, and KSP turns the vessel about where its rigid bodies' masses
    // are; a centre of mass off by the difference turns a vessel the
    // allocator meant only to translate.
    let mut items = Vec::with_capacity(vessel.parts.len());
    for part in &vessel.parts {
        let m = part.mass(ut, kerbal_kg).value;
        if !(m.is_finite() && m > 0.0) {
            continue;
        }
        let Some(pose) = pose_of(vessel, part.id) else { continue };
        let s = part_box(part.def().and_then(|d| d.bounds));
        let r = matrix(crate::world::quat_unit(pose.rotation));
        let centre = pose.position;
        let d = [
            m / 12.0 * (s[1] * s[1] + s[2] * s[2]),
            m / 12.0 * (s[0] * s[0] + s[2] * s[2]),
            m / 12.0 * (s[0] * s[0] + s[1] * s[1]),
        ];
        // R diag(d) R^T
        let mut i = [[0.0; 3]; 3];
        for a in 0..3 {
            for b in 0..3 {
                i[a][b] = (0..3).map(|k| r[a][k] * d[k] * r[b][k]).sum();
            }
        }
        items.push((m, centre, i));
    }
    let mass: f64 = items.iter().map(|i| i.0).sum();
    if !(mass > 0.0) || !mass.is_finite() {
        return MassProps::ZERO;
    }
    let mut com = [0.0; 3];
    for (m, c, _) in &items {
        for a in 0..3 {
            com[a] += m * c[a] / mass;
        }
    }
    let mut inertia = [[0.0; 3]; 3];
    for (m, c, i) in &items {
        let d = [c[0] - com[0], c[1] - com[1], c[2] - com[2]];
        let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        for a in 0..3 {
            for b in 0..3 {
                let delta = if a == b { d2 } else { 0.0 };
                inertia[a][b] += i[a][b] + m * (delta - d[a] * d[b]);
            }
        }
    }
    MassProps { mass, com, inertia }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Catalog, CraftDef, CraftPart, PartDef, Placement};
    use crate::world::{Kinematics, Situation, VesselId, World};
    use nova_proto::save as pb;
    use std::sync::Arc;

    const BOX: f64 = 1.25;

    /// Parts of `kg` each with no bounds, at KSP org_pos `[x, y, z]` (KSP's
    /// Y is the protocol's Z).
    fn craft(masses_at: &[(f64, [f32; 3])], bounds: Option<([f64; 3], [f64; 3])>) -> (World, VesselId) {
        let mut c = Catalog::builtin().clone();
        for (i, (kg, _)) in masses_at.iter().enumerate() {
            c.insert_part_for_test(Arc::new(PartDef { name: format!("m{i}"), title: "M".into(), dry_mass: *kg, bounds, ..Default::default() }));
        }
        let parts = masses_at
            .iter()
            .enumerate()
            .map(|(i, (_, p))| CraftPart {
                part: format!("m{i}"),
                parent: if i == 0 { None } else { Some(0) },
                stage: None,
                feeds: vec![],
                placement: Placement { org_pos: Some(pb::Vec3 { x: p[0], y: p[1], z: p[2] }), ..Default::default() },
                tanks: None,
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(),
                source: (0, 0),
            })
            .collect();
        let def = CraftDef { name: "t".into(), title: "T".into(), root_height: 0.0, parts };
        let mut w = World::new("t");
        let kin = Kinematics { body: 1, position: [601_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Flying };
        let v = w.launch_craft(&c, &def, kin).unwrap();
        (w, v)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * (1.0 + b.abs())
    }

    #[test]
    fn ctl_21_one_part_is_a_box_about_its_pose() {
        let (w, v) = craft(&[(120.0, [0.0; 3])], None);
        let p = mass_props(&w.vessels[&v], 0.0, 0.0);
        assert!(close(p.mass, 120.0));
        assert_eq!(p.com, [0.0; 3]);
        let i = 120.0 / 12.0 * 2.0 * BOX * BOX;
        for a in 0..3 {
            for b in 0..3 {
                assert!(close(p.inertia[a][b], if a == b { i } else { 0.0 }), "{:?}", p.inertia);
            }
        }
    }

    #[test]
    fn ctl_21_two_equal_parts_along_the_stack_axis() {
        // 2 m apart along KSP's Y, the protocol's Z.
        let (w, v) = craft(&[(100.0, [0.0; 3]), (100.0, [0.0, 2.0, 0.0])], None);
        let p = mass_props(&w.vessels[&v], 0.0, 0.0);
        assert!(close(p.mass, 200.0));
        assert!(close(p.com[2], 1.0) && close(p.com[0], 0.0) && close(p.com[1], 0.0), "{:?}", p.com);
        let own = 100.0 / 12.0 * 2.0 * BOX * BOX;
        assert!(close(p.inertia[0][0], 2.0 * own + 2.0 * 100.0 * 1.0), "{:?}", p.inertia);
        assert!(close(p.inertia[1][1], p.inertia[0][0]));
        assert!(close(p.inertia[2][2], 2.0 * own));
    }

    #[test]
    fn ctl_21_bounds_are_ksp_axes_swapped_to_protocol() {
        // A tall box in KSP's Y (2 m), 1 m in X and Z, centred 0.5 m up.
        // Its mass is at its origin, as KSP's rigid body has it, not at the
        // box's centre.
        let (w, v) = craft(&[(12.0, [0.0; 3])], Some(([-0.5, -0.5, -0.5], [0.5, 1.5, 0.5])));
        let p = mass_props(&w.vessels[&v], 0.0, 0.0);
        assert_eq!(p.com, [0.0; 3]);
        // Long axis is protocol Z: Izz = 1*(1+1), Ixx = Iyy = 1*(1+4).
        assert!(close(p.inertia[2][2], 2.0) && close(p.inertia[0][0], 5.0) && close(p.inertia[1][1], 5.0), "{:?}", p.inertia);
    }

    #[test]
    fn ctl_21_inertia_is_symmetric_and_positive_definite() {
        let (w, v) = craft(&[(300.0, [0.0; 3]), (80.0, [1.1, 0.7, -0.4]), (45.0, [-0.6, 2.9, 1.3]), (10.0, [0.3, -1.5, 0.9])], None);
        let p = mass_props(&w.vessels[&v], 0.0, 0.0);
        for a in 0..3 {
            for b in 0..3 {
                assert!(close(p.inertia[a][b], p.inertia[b][a]));
            }
        }
        let i = p.inertia;
        let m2 = i[0][0] * i[1][1] - i[0][1] * i[1][0];
        let det = i[0][0] * (i[1][1] * i[2][2] - i[1][2] * i[2][1]) - i[0][1] * (i[1][0] * i[2][2] - i[1][2] * i[2][0]) + i[0][2] * (i[1][0] * i[2][1] - i[1][1] * i[2][0]);
        assert!(i[0][0] > 0.0 && m2 > 0.0 && det > 0.0, "{i:?}");
    }

    #[test]
    fn ctl_21_a_massless_vessel_has_no_mass_and_no_nan() {
        let (w, v) = craft(&[(0.0, [0.0; 3]), (0.0, [0.0, 2.0, 0.0])], None);
        let p = mass_props(&w.vessels[&v], 0.0, 0.0);
        assert_eq!(p, MassProps::ZERO);
    }
}
