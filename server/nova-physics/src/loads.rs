//! Joint loads (design §5.2 "Joint loads and breakage"; the rapier spike's
//! `rigid.rs`): a vessel is one rigid body, and each step every joint's load
//! is worked out by inverse dynamics over the part tree (Featherstone ch. 5
//! on a rigid tree: each part's acceleration is the body's, so the backward
//! pass is all there is): the wrench the parent puts on the child's subtree
//! at the joint, from each part's inertia, gravity, the loads applied to it
//! and the contact force on it. Moments are taken about the vessel's centre
//! of mass (world positions at planetary distances would make them
//! differences of huge numbers).
//!
//! The contact total is not read from the solver: on one rigid body it is
//! exactly what the motion needs beyond gravity and the known loads. How it
//! is shared among the touching parts is `compliance::split`.

use crate::compliance::{self, Joint, Patch};
use crate::vessel::Part;
use crate::{JointLoad, JointSpec, PartLoad, PartSpec, Q, V3};
use rapier3d_f64::math::Matrix;

/// A joint's strength and its stiffness for the split, in the root's frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct JointModel {
    pub at: V3,
    /// From the child toward the parent, unit.
    pub axis: V3,
    /// N, and N·m.
    pub f_break: f64,
    pub t_break: f64,
    /// Axial and shear, N/m; bending and torsion, N·m/rad.
    pub k: [f64; 4],
}

/// A stack node's radius, m, by its size (stock's 0.625 m for size 0, then
/// 1.25 m of diameter per size).
pub(crate) fn node_radius(size: u8) -> f64 {
    if size == 0 {
        0.3125
    } else {
        0.625 * size as f64
    }
}

/// KJR's strength for a joint, (force N, torque N·m), from its section's
/// area and moment (KJR's `KJRManager.cs`): `breakStrengthPerArea` 1500
/// times the area to the 1.5, `breakTorquePerMOI` 6000 times the moment to
/// the 1.5 (`useVolumeNotArea`), or the stock `breakingForce` and
/// `breakingTorque` when larger, times stock's `JointBreak*Factor` (50); kN
/// to N.
pub(crate) fn kjr_strength(j: &JointSpec, (area, moi): (f64, f64)) -> (f64, f64) {
    let f = (1500.0 * area.powf(1.5)).max(j.breaking_force_kn) * 50.0 * 1000.0;
    let t = (6000.0 * moi.powf(1.5)).max(j.breaking_torque_knm) * 50.0 * 1000.0;
    (f, t)
}

/// A stack node's section, (area m², moment m⁴): its disc.
fn disc(size: u8) -> (f64, f64) {
    let r = node_radius(size);
    let a = std::f64::consts::PI * r * r;
    (a, a * r * r / 4.0)
}

/// A part's extents in the root frame along `x`, `y` and `z` (unit,
/// orthogonal), from its hulls at its pose; zero without hulls.
fn extents(spec: &PartSpec, axes: [V3; 3]) -> [f64; 3] {
    let (at, rot) = spec.pose;
    let mut out = [0.0; 3];
    for (k, axis) in axes.iter().enumerate() {
        let (lo, hi) = spec
            .hulls
            .iter()
            .flatten()
            .map(|&p| (at + rot * p).dot(*axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            });
        if lo.is_finite() && hi.is_finite() {
            out[k] = hi - lo;
        }
    }
    out
}

/// A joint's section, (area m², moment): a stack node's disc; a surface
/// attachment's as KJR has it (KSP-RO/Kerbal-Joint-Reinforcement-Continued
/// `KJRManager.cs` at 7353bf9, lines 659-693; the same in ferram4's
/// original, lines 455-469): in the frame of the node's normal (y) and the
/// attached part's main axis made square to it (z), each part's extent
/// along the normal times the mean of its other two is a side area, the
/// larger of the two parts' is the section, and its moment is that area
/// times the larger of its two lengths over 12, KJR's
/// `momentOfInertia = area * radius / 12` ("a rectangle bending along the
/// longer length", m³ as KJR has it, not a rectangle's m⁴). A surface node
/// along the main axis (within 0.9) is a stack's.
fn joint_section(child: &PartSpec, parent: &PartSpec, j: &JointSpec, axis: V3) -> (f64, f64) {
    if !j.surface {
        return disc(j.node_size);
    }
    let up = child.pose.1 * V3::Y;
    if up.dot(axis).abs() > 0.9 {
        return disc(j.node_size);
    }
    let z = (up - axis * up.dot(axis)).normalize();
    let axes = [axis.cross(z), axis, z];
    let side = |p: &PartSpec| {
        let e = extents(p, axes);
        let width = (e[0] + e[2]) / 2.0;
        (e[1] * width, e[1].max(width))
    };
    let (a1, r1) = side(child);
    let (a2, r2) = side(parent);
    let (area, r) = if a1 > a2 { (a1, r1) } else { (a2, r2) };
    (area, area * r / 12.0)
}

/// Part `i`'s joint to its parent: none for the root, for a parent that
/// does not come before it, or for a joint that is not finite.
pub(crate) fn joint_model(parts: &[PartSpec], i: usize) -> Option<JointModel> {
    let spec = &parts[i];
    let parent = spec.parent.filter(|&p| p < i)?;
    let j = spec.joint?;
    if !(j.at.is_finite() && j.axis.is_finite()) || j.axis == V3::ZERO {
        return None;
    }
    let axis = j.axis.normalize();
    let (f_break, t_break) = kjr_strength(&j, joint_section(spec, &parts[parent], &j, axis));
    // Stiffness, only for sharing redundant support: a thin aluminium shell
    // of the joint's diameter (wall 4 mm at 1.25 m, scaling with radius),
    // one diameter long; a surface attachment as a 0.3 m one.
    let r = if j.surface {
        0.3
    } else {
        node_radius(j.node_size)
    };
    let (e, g) = (70e9, 70e9 / 2.6);
    let t = 0.004 * r / 0.625;
    let l = 2.0 * r;
    let pi = std::f64::consts::PI;
    let k = [
        e * 2.0 * pi * r * t / l,
        g * pi * r * t / l,
        e * pi * r.powi(3) * t / l,
        g * 2.0 * pi * r.powi(3) * t / l,
    ];
    Some(JointModel {
        at: j.at,
        axis,
        f_break,
        t_break,
        k,
    })
}

/// A part's mass, centre of mass (root frame) and inertia about it (root
/// axes).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inertial {
    pub mass: f64,
    pub com: V3,
    pub inertia: Matrix,
}

/// Where a part touches something outside its vessel: a world point and
/// the normal into the part.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    pub point: V3,
    pub normal: V3,
}

/// One vessel's step, as the load pass reads it.
pub(crate) struct Motion {
    /// The body's rotation (root frame to world) and centre of mass, world
    /// and root frame, after the step.
    pub rotation: Q,
    pub com: V3,
    pub local_com: V3,
    /// The centre of mass's acceleration and the body's angular
    /// acceleration over the step, and its rate after it.
    pub accel: V3,
    pub alpha: V3,
    pub omega: V3,
    /// Every acceleration applied to all mass alike: gravity and any
    /// velocity correction of the integrator.
    pub field: V3,
}

/// Every joint's load (one per part with a joint, in part order), from
/// each part's inertia, contacts and joint, and the loads applied.
pub(crate) fn joint_loads(
    m: &Motion,
    parts: &[Part],
    applied: &[PartLoad],
    k_ground: f64,
) -> Vec<JointLoad> {
    let parents: Vec<Option<usize>> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| p.spec.parent.filter(|&q| q < i))
        .collect();
    let n = parts.len();
    let rot = m.rotation;
    let to_world = |u: V3| rot * u;
    // Each part's net (inertial minus known external) force, and its moment
    // about the centre of mass.
    let mut f = vec![V3::ZERO; n];
    let mut tq = vec![V3::ZERO; n];
    for (i, p) in parts.iter().map(|p| &p.inertial).enumerate() {
        let r = to_world(p.com - m.local_com);
        let a = m.accel + m.alpha.cross(r) + m.omega.cross(m.omega.cross(r));
        let iw = |u: V3| rot * (p.inertia * (rot.inverse() * u));
        let net = (a - m.field) * p.mass;
        f[i] = net;
        tq[i] = r.cross(net) + iw(m.alpha) + m.omega.cross(iw(m.omega));
    }
    for l in applied.iter().filter(|l| l.part < n) {
        f[l.part] -= l.force;
        tq[l.part] -= (l.at - m.com).cross(l.force) + l.torque;
    }
    // What is left over is the world pushing on the parts it touches, or
    // that the solver stopped short of touching.
    if parts.iter().any(|p| !p.support().is_empty()) {
        let fc: V3 = f.iter().copied().sum();
        let mc: V3 = tq.iter().copied().sum();
        let shared = split(m, &f, &tq, &parents, parts, k_ground, (fc, mc))
            .unwrap_or_else(|| by_count(m, parts, fc, mc));
        for (i, (fp, mp)) in shared.into_iter().enumerate() {
            f[i] -= fp;
            tq[i] -= mp;
        }
    }
    let (f, tq) = subtree_sums(&parents, f, tq);
    (0..n)
        .filter_map(|i| {
            let j = parts[i].joint.as_ref()?;
            let at = to_world(j.at - m.local_com);
            let axis = to_world(j.axis);
            let force = f[i];
            let torque = tq[i] - at.cross(force);
            let axial = force.dot(axis);
            let torsion = torque.dot(axis);
            Some(JointLoad {
                part: i,
                axial_n: axial,
                shear_n: (force - axis * axial).length(),
                bending_n_m: (torque - axis * torsion).length(),
                torsion_n_m: torsion,
            })
        })
        .collect()
}

/// The two shares a joint's gauge shows, of its strength: force (tension
/// or shear; compression does not break a joint) and torque (bending or
/// torsion).
pub(crate) fn gauge(l: &JointLoad, j: &JointModel) -> (f64, f64) {
    let force = l.axial_n.max(0.0).max(l.shear_n) / j.f_break;
    let torque = l.bending_n_m.max(l.torsion_n_m.abs()) / j.t_break;
    (force, torque)
}

/// Subtree sums, leaves first (parents come before their children).
fn subtree_sums(parents: &[Option<usize>], mut f: Vec<V3>, mut tq: Vec<V3>) -> (Vec<V3>, Vec<V3>) {
    for i in (1..f.len()).rev() {
        if let Some(p) = parents[i] {
            let (fi, ti) = (f[i], tq[i]);
            f[p] += fi;
            tq[p] += ti;
        }
    }
    (f, tq)
}

/// No split found: the total shared by the parts' numbers of contact
/// points, each at its points' centroid, the moment left over in the same
/// shares.
fn by_count(m: &Motion, parts: &[Part], fc: V3, mc: V3) -> Vec<(V3, V3)> {
    let points: usize = parts.iter().map(|p| p.support().len()).sum();
    let mut out = vec![(V3::ZERO, V3::ZERO); parts.len()];
    let mut placed = V3::ZERO;
    for (i, c) in parts.iter().map(Part::support).enumerate() {
        if c.is_empty() {
            continue;
        }
        let k = c.len() as f64 / points as f64;
        let x = c.iter().map(|p| p.point - m.com).sum::<V3>() / c.len() as f64;
        out[i] = (fc * k, x.cross(fc * k));
        placed += x.cross(fc * k);
    }
    let rest = mc - placed;
    for (i, c) in parts.iter().map(Part::support).enumerate() {
        if !c.is_empty() {
            out[i].1 += rest * (c.len() as f64 / points as f64);
        }
    }
    out
}

/// Contact points within this height of the ground make a patch, m.
const PATCH_DEPTH_M: f64 = 0.02;
/// A patch is at least this wide each way, m.
const PATCH_MIN_M: f64 = 0.05;

/// The contact wrench on each part, (force, moment about the centre of
/// mass), from `compliance::split` of the total `(force, moment)`.
fn split(
    m: &Motion,
    f: &[V3],
    tq: &[V3],
    parents: &[Option<usize>],
    parts: &[Part],
    k_ground: f64,
    (fc, mc): (V3, V3),
) -> Option<Vec<(V3, V3)>> {
    let n = f.len();
    let mut patches = Vec::new();
    let mut patch_part = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let pts = part.support();
        if pts.is_empty() {
            continue;
        }
        let verts: Vec<V3> = part
            .hull_root
            .iter()
            .map(|&p| m.rotation * (p - m.local_com))
            .collect();
        let rel: Vec<Contact> = pts
            .iter()
            .map(|c| Contact {
                point: c.point - m.com,
                normal: c.normal,
            })
            .collect();
        if let Some(p) = patch(&rel, &verts, k_ground) {
            patches.push(p);
            patch_part.push(i);
        }
    }
    if patches.is_empty() {
        return None;
    }
    // Which patches are below each joint, and the joints' loads with no
    // contact at all.
    let (f0, t0) = subtree_sums(parents, f.to_vec(), tq.to_vec());
    let mut model = Vec::new();
    let mut below = Vec::new();
    for i in 0..n {
        let Some(j) = &parts[i].joint else { continue };
        let at = m.rotation * (j.at - m.local_com);
        model.push(Joint {
            at,
            axis: m.rotation * j.axis,
            k: j.k,
            w0: (f0[i], t0[i] - at.cross(f0[i])),
        });
        below.push(
            patch_part
                .iter()
                .enumerate()
                .filter(|&(_, &p)| {
                    let mut k = Some(p);
                    while let Some(kk) = k {
                        if kk == i {
                            return true;
                        }
                        k = parents[kk];
                    }
                    false
                })
                .map(|(k, _)| k)
                .collect(),
        );
    }
    let wrenches = compliance::split(&model, &below, &patches, fc, mc)?;
    let mut out = vec![(V3::ZERO, V3::ZERO); n];
    for (k, p) in patches.iter().enumerate() {
        let (fk, mk) = wrenches[k];
        let i = patch_part[k];
        out[i].0 += fk;
        out[i].1 += p.x.cross(fk) + mk;
    }
    Some(out)
}

/// A part's contact patch, from geometry: the contact plane (the contact
/// normals' mean, through the lowest contact point along it) and the
/// part's own hulls, whose section within `PATCH_DEPTH_M` of the plane is
/// the patch (the narrowphase's points alone do not span it: a cylinder on
/// a triangle mesh gets them at one end). Its area and second moments are
/// the section polygon's, exactly. Positions relative to the centre of
/// mass; `verts` every hull vertex of the part.
fn patch(contacts: &[Contact], verts: &[V3], k_ground: f64) -> Option<Patch> {
    let nn = contacts
        .iter()
        .map(|c| c.normal)
        .sum::<V3>()
        .normalize_or_zero();
    if nn == V3::ZERO || verts.is_empty() {
        return None;
    }
    let plane = contacts
        .iter()
        .map(|c| c.point.dot(nn))
        .fold(f64::INFINITY, f64::min);
    let top = plane + PATCH_DEPTH_M;
    // The hulls clipped to the slab, projected on the plane: the vertices
    // inside it and where the segments between vertices cross its top.
    let mut pts = Vec::new();
    for (a, &p) in verts.iter().enumerate() {
        let hp = p.dot(nn) - top;
        if hp <= 0.0 {
            pts.push(p);
        }
        for &q in &verts[a + 1..] {
            let hq = q.dot(nn) - top;
            if (hp < 0.0 && hq > 0.0) || (hp > 0.0 && hq < 0.0) {
                pts.push(p + (q - p) * (hp / (hp - hq)));
            }
        }
    }
    if pts.is_empty() {
        // The hulls do not reach the plane: the contact points themselves.
        pts.extend(contacts.iter().map(|c| c.point));
    }
    let origin = pts[0] - nn * (pts[0].dot(nn) - plane);
    let a0 = nn.any_orthonormal_vector();
    let b0 = nn.cross(a0);
    let flat: Vec<(f64, f64)> = pts
        .iter()
        .map(|p| {
            let d = *p - origin;
            (d.dot(a0), d.dot(b0))
        })
        .collect();
    let s = section(&flat);
    let cen = origin + a0 * s.cx + b0 * s.cy;
    // Principal axes of the section in the plane.
    let th = 0.5 * (2.0 * s.vxy).atan2(s.vxx - s.vyy);
    let e1 = a0 * th.cos() + b0 * th.sin();
    let e2 = nn.cross(e1);
    let (c, sn) = (th.cos(), th.sin());
    let v1 = c * c * s.vxx + 2.0 * c * sn * s.vxy + sn * sn * s.vyy;
    let v2 = sn * sn * s.vxx - 2.0 * c * sn * s.vxy + c * c * s.vyy;
    let vmin = PATCH_MIN_M * PATCH_MIN_M / 12.0;
    let (v1, v2) = (v1.max(vmin), v2.max(vmin));
    let area = s.area.max(PATCH_MIN_M * PATCH_MIN_M);
    let k = k_ground * area;
    Some(Patch {
        x: cen,
        n: nn,
        e1,
        e2,
        k_force: k,
        // Rocking about e1 tilts along e2, and the other way.
        k_rock: [k * v2, k * v1],
        k_twist: k * (v1 + v2),
    })
}

/// Where a part stands on the ground (`patch`): the middle of its patch, and
/// half its width the narrower way, m, how far from there the ground can
/// push. (Of a rectangle; of a disc 0.87 of its radius.)
pub(crate) fn footprint(contacts: &[Contact], verts: &[V3]) -> Option<(V3, f64)> {
    patch(contacts, verts, 1.0).map(|p| (p.x, (3.0 * p.k_rock[0].min(p.k_rock[1]) / p.k_force).sqrt()))
}

/// A plane section's area, centroid and second moments about the centroid
/// per unit area.
#[derive(Debug, Default, PartialEq)]
struct Section {
    area: f64,
    cx: f64,
    cy: f64,
    vxx: f64,
    vyy: f64,
    vxy: f64,
}

/// The convex hull of `pts` as a polygon: its area, centroid and second
/// moments. Fewer than three points, or none spanning an area: their mean
/// and spread, of no area.
fn section(pts: &[(f64, f64)]) -> Section {
    let hull = convex_hull_2d(pts);
    let mut a2 = 0.0;
    let (mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..hull.len() {
        let (x0, y0) = hull[k];
        let (x1, y1) = hull[(k + 1) % hull.len()];
        let cr = x0 * y1 - x1 * y0;
        a2 += cr;
        sx += (x0 + x1) * cr;
        sy += (y0 + y1) * cr;
        sxx += (x0 * x0 + x0 * x1 + x1 * x1) * cr;
        syy += (y0 * y0 + y0 * y1 + y1 * y1) * cr;
        sxy += (x0 * y1 + 2.0 * x0 * y0 + 2.0 * x1 * y1 + x1 * y0) * cr;
    }
    let area = a2 / 2.0;
    if hull.len() >= 3 && area > 1e-12 {
        let (cx, cy) = (sx / (6.0 * area), sy / (6.0 * area));
        return Section {
            area,
            cx,
            cy,
            vxx: sxx / 12.0 / area - cx * cx,
            vyy: syy / 12.0 / area - cy * cy,
            vxy: sxy / 24.0 / area - cx * cy,
        };
    }
    let n = pts.len().max(1) as f64;
    let cx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let cy = pts.iter().map(|p| p.1).sum::<f64>() / n;
    Section {
        area: 0.0,
        cx,
        cy,
        vxx: pts.iter().map(|p| (p.0 - cx).powi(2)).sum::<f64>() / n,
        vyy: pts.iter().map(|p| (p.1 - cy).powi(2)).sum::<f64>() / n,
        vxy: pts.iter().map(|p| (p.0 - cx) * (p.1 - cy)).sum::<f64>() / n,
    }
}

/// Andrew's monotone chain, counter-clockwise, no collinear points.
fn convex_hull_2d(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut p: Vec<(f64, f64)> = pts
        .iter()
        .copied()
        .filter(|q| q.0.is_finite() && q.1.is_finite())
        .collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut h: Vec<(f64, f64)> = Vec::with_capacity(2 * p.len());
    for pass in 0..2 {
        let start = h.len();
        let iter: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 {
            Box::new(p.iter())
        } else {
            Box::new(p.iter().rev())
        };
        for &q in iter {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(id: u32, at: V3, half: V3) -> PartSpec {
        let mut pts = Vec::new();
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    pts.push(half * V3::new(sx, sy, sz));
                }
            }
        }
        PartSpec {
            id,
            parent: None,
            pose: (at, Q::IDENTITY),
            hulls: vec![pts],
            mass_kg: 100.0,
            joint: None,
            crash_tolerance_m_s: 6.0,
        }
    }

    /// KJR's surface section: in the node normal's frame, each part's
    /// extent along the normal times the mean of its other two; the larger
    /// part's, with its moment the area times the longer length over 12.
    #[test]
    fn surface_section_is_kjr_s() {
        // A 2 m tall, 1 m wide, 0.4 m deep box on the +X side of a 3 m
        // cube; the joint's axis from the box toward the cube, -X.
        let parent = boxed(1, V3::ZERO, V3::splat(1.5));
        let child = boxed(2, V3::new(1.7, 0.0, 0.0), V3::new(0.2, 1.0, 0.5));
        let j = JointSpec {
            at: V3::new(1.5, 0.0, 0.0),
            axis: -V3::X,
            node_size: 1,
            breaking_force_kn: 0.0,
            breaking_torque_knm: 0.0,
            surface: true,
        };
        let (area, moi) = joint_section(&child, &parent, &j, -V3::X);
        // The cube's side is the larger: 3 m deep by (3 + 3)/2 wide.
        assert!((area - 9.0).abs() < 1e-12);
        assert!((moi - 9.0 * 3.0 / 12.0).abs() < 1e-12);
        // Alone against a smaller parent, the box's own: 0.4 by (1 + 2)/2.
        let small = boxed(1, V3::ZERO, V3::splat(0.1));
        let (area, moi) = joint_section(&child, &small, &j, -V3::X);
        assert!((area - 0.4 * 1.5).abs() < 1e-12);
        assert!((moi - 0.6 * 1.5 / 12.0).abs() < 1e-12);
    }

    /// A rectangle's section: area, centroid and second moments in closed
    /// form, from its corners and points inside it.
    #[test]
    fn section_of_a_rectangle() {
        let (w, h) = (3.0, 0.5);
        let mut pts = vec![
            (1.0, 2.0),
            (1.0 + w, 2.0),
            (1.0 + w, 2.0 + h),
            (1.0, 2.0 + h),
        ];
        pts.push((1.5, 2.1));
        pts.push((1.0 + w / 2.0, 2.0));
        let s = section(&pts);
        assert!((s.area - w * h).abs() < 1e-12);
        assert!((s.cx - (1.0 + w / 2.0)).abs() < 1e-12);
        assert!((s.cy - (2.0 + h / 2.0)).abs() < 1e-12);
        assert!((s.vxx - w * w / 12.0).abs() < 1e-12);
        assert!((s.vyy - h * h / 12.0).abs() < 1e-12);
        assert!(s.vxy.abs() < 1e-12);
    }
}
