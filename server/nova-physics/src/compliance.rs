//! How a rigid vessel's contact force is shared among its touching parts:
//! rigid for motion, elastic for loads (the rapier spike's `compliance.rs`,
//! with its energy assembled per group of joints).
//!
//! The vessel's motion fixes the total contact wrench exactly; how it splits
//! between redundant supports is statically indeterminate, and rigid-body
//! mechanics has no answer (the solver's split moved 4x with its settings).
//! The split is the one the structure's stiffness gives: among all contact
//! wrenches that sum to the total and only push, the one that minimises the
//! elastic energy of the joints and the ground (minimum complementary
//! energy). A small quadratic program.
//!
//! Each touching part has one contact patch, carried as a wrench (force and
//! moment) at the patch's centroid: a rigid part on an elastic foundation
//! (Winkler) has a pressure linear over the patch, so six numbers say all
//! of it. The patch's stiffness is the foundation's over the patch: k·A for
//! force, k·I for rocking, k·J for twist. Joints have a stiffness only for
//! this, never for motion.

use crate::V3;
use rapier3d_f64::na::{self, DMatrix, DVector};
use std::collections::BTreeMap;

type M6 = na::Matrix6<f64>;
type M3 = [[f64; 3]; 3];

/// The ground's stiffness per square metre of contact patch, N/m per m².
pub const K_GROUND: f64 = 1e10;

/// One joint as the split sees it: where it is, its axis (child toward
/// parent), its stiffnesses, and its wrench with no contact force. All
/// positions relative to one origin (the vessel's centre of mass).
pub struct Joint {
    pub at: V3,
    pub axis: V3,
    /// Axial and shear, N/m; bending and torsion, N·m/rad.
    pub k: [f64; 4],
    /// Joint wrench (force, torque about `at`) with no contact force.
    pub w0: (V3, V3),
}

/// A contact patch on one part: its centroid, the normal into the part,
/// the in-plane axes and the patch's stiffness.
pub struct Patch {
    pub x: V3,
    pub n: V3,
    pub e1: V3,
    pub e2: V3,
    /// Normal and tangential force stiffness, N/m.
    pub k_force: f64,
    /// Rocking about e1 and e2, and twist about n, N·m/rad.
    pub k_rock: [f64; 2],
    pub k_twist: f64,
}

/// The 6x6 that carries a wrench (f, m about p) to one about the origin:
/// m' = m + p × f.
fn transfer(p: V3) -> M6 {
    let mut t = M6::identity();
    let r = cross_mat(p);
    for a in 0..3 {
        for c in 0..3 {
            t[(3 + a, c)] = r[a][c];
        }
    }
    t
}

fn cross_mat(r: V3) -> M3 {
    [[0.0, -r.z, r.y], [r.z, 0.0, -r.x], [-r.y, r.x, 0.0]]
}

fn outer(a: V3, b: V3) -> M3 {
    let (a, b) = ([a.x, a.y, a.z], [b.x, b.y, b.z]);
    let mut m = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = a[i] * b[j];
        }
    }
    m
}

fn add_scaled(m: &mut M3, a: &M3, s: f64) {
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] += a[i][j] * s;
        }
    }
}

/// Compliance along/about `axis` (`k_par`) and across it (`k_perp`).
fn axial_compliance(axis: V3, k_par: f64, k_perp: f64) -> M3 {
    let mut c = [[0.0; 3]; 3];
    add_scaled(&mut c, &outer(axis, axis), 1.0 / k_par);
    let mut perp = [[0.0; 3]; 3];
    for (i, row) in perp.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    add_scaled(&mut perp, &outer(axis, axis), -1.0);
    add_scaled(&mut c, &perp, 1.0 / k_perp);
    c
}

/// The contact wrench (force, moment about the patch's centroid), one per
/// patch, that carries `(f_total, m_total)` (moment about the origin every
/// position is given from), pushes only, and minimises the joints' and the
/// ground's elastic energy. `below[j]`: the patches on joint j's child
/// side. `None` when no set of pushing patches carries the total.
pub fn split(
    joints: &[Joint],
    below: &[Vec<usize>],
    patches: &[Patch],
    f_total: V3,
    m_total: V3,
) -> Option<Vec<(V3, V3)>> {
    let np = patches.len();
    // The energy over every patch, built once. Joint j's wrench from patch
    // k's (f, m about x_k) is A_k u_k with A_k = -T_j B_k: B_k carries the
    // wrench to the origin, T_j from the origin to the joint. So joint j
    // adds B_a^T D_j B_b to the (a, b) block, D_j = T_j^T C_j T_j, and
    // -B_a^T T_j^T C_j w0_j to g_a. Joints with the same patches below them
    // are summed first; an active set is then a slice of the full matrix.
    let mut groups: BTreeMap<Vec<usize>, (M6, na::Vector6<f64>)> = BTreeMap::new();
    for (j, jt) in joints.iter().enumerate() {
        if below[j].is_empty() {
            continue;
        }
        let mut key = below[j].clone();
        key.sort_unstable();
        let cf = axial_compliance(jt.axis, jt.k[0], jt.k[1]);
        let ct = axial_compliance(jt.axis, jt.k[3], jt.k[2]);
        let mut c = M6::zeros();
        for p in 0..3 {
            for q in 0..3 {
                c[(p, q)] = cf[p][q];
                c[(3 + p, 3 + q)] = ct[p][q];
            }
        }
        let t = transfer(-jt.at);
        let d = t.transpose() * c * t;
        let w0 = na::Vector6::new(
            jt.w0.0.x, jt.w0.0.y, jt.w0.0.z, jt.w0.1.x, jt.w0.1.y, jt.w0.1.z,
        );
        let e = t.transpose() * (c * w0);
        let entry = groups
            .entry(key)
            .or_insert((M6::zeros(), na::Vector6::zeros()));
        entry.0 += d;
        entry.1 += e;
    }
    let b: Vec<M6> = patches.iter().map(|p| transfer(p.x)).collect();
    let mut h_full = DMatrix::<f64>::zeros(6 * np, 6 * np);
    let mut g_full = DVector::<f64>::zeros(6 * np);
    for (key, (d, e)) in &groups {
        let db: Vec<M6> = key.iter().map(|&k| d * b[k]).collect();
        for &ka in key {
            let bat = b[ka].transpose();
            let ga = -(bat * e);
            for r in 0..6 {
                g_full[6 * ka + r] += ga[r];
            }
            for (ib, &kb) in key.iter().enumerate() {
                let blk = bat * db[ib];
                for r in 0..6 {
                    for c in 0..6 {
                        h_full[(6 * ka + r, 6 * kb + c)] += blk[(r, c)];
                    }
                }
            }
        }
    }
    // The ground under each patch.
    for (k, p) in patches.iter().enumerate() {
        let mut cm = [[0.0; 3]; 3];
        add_scaled(&mut cm, &outer(p.e1, p.e1), 1.0 / p.k_rock[0]);
        add_scaled(&mut cm, &outer(p.e2, p.e2), 1.0 / p.k_rock[1]);
        add_scaled(&mut cm, &outer(p.n, p.n), 1.0 / p.k_twist);
        for r in 0..3 {
            h_full[(6 * k + r, 6 * k + r)] += 1.0 / p.k_force;
            for c in 0..3 {
                h_full[(6 * k + 3 + r, 6 * k + 3 + c)] += cm[r][c];
            }
        }
    }
    let target = [
        f_total.x, f_total.y, f_total.z, m_total.x, m_total.y, m_total.z,
    ];
    let mut active: Vec<usize> = (0..np).collect();
    loop {
        if active.is_empty() {
            return None;
        }
        let m = active.len();
        let nv = 6 * m;
        // Scale the energy so the KKT system is well conditioned.
        let scale = active
            .iter()
            .flat_map(|&k| (0..6).map(move |r| 6 * k + r))
            .map(|i| h_full[(i, i)])
            .fold(0.0, f64::max)
            .max(1e-300);
        let mut kkt = DMatrix::<f64>::zeros(nv + 6, nv + 6);
        let mut rhs = DVector::<f64>::zeros(nv + 6);
        for (ia, &ka) in active.iter().enumerate() {
            for r in 0..6 {
                rhs[6 * ia + r] = -g_full[6 * ka + r] / scale;
                for (ib, &kb) in active.iter().enumerate() {
                    for c in 0..6 {
                        kkt[(6 * ia + r, 6 * ib + c)] = h_full[(6 * ka + r, 6 * kb + c)] / scale;
                    }
                }
            }
        }
        for (i, &k) in active.iter().enumerate() {
            let xc = cross_mat(patches[k].x);
            for a in 0..3 {
                // Sum of forces.
                kkt[(nv + a, 6 * i + a)] = 1.0;
                kkt[(6 * i + a, nv + a)] = 1.0;
                // Sum of moments: x × f + m.
                for c in 0..3 {
                    kkt[(nv + 3 + a, 6 * i + c)] = xc[a][c];
                    kkt[(6 * i + c, nv + 3 + a)] = xc[a][c];
                }
                kkt[(nv + 3 + a, 6 * i + 3 + a)] = 1.0;
                kkt[(6 * i + 3 + a, nv + 3 + a)] = 1.0;
            }
        }
        for a in 0..6 {
            rhs[nv + a] = target[a];
        }
        let sol = kkt.lu().solve(&rhs)?;
        if sol.iter().any(|x| !x.is_finite()) {
            return None;
        }
        let u: Vec<(V3, V3)> = (0..m)
            .map(|i| {
                (
                    V3::new(sol[6 * i], sol[6 * i + 1], sol[6 * i + 2]),
                    V3::new(sol[6 * i + 3], sol[6 * i + 4], sol[6 * i + 5]),
                )
            })
            .collect();
        // Patches only push: drop the one pulling hardest and solve again.
        let tol = 1e-6 * (f_total.length() + 1.0);
        let worst = active
            .iter()
            .enumerate()
            .map(|(i, &k)| (i, u[i].0.dot(patches[k].n)))
            .filter(|(_, pn)| *pn < -tol)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match worst {
            Some((i, _)) => {
                active.remove(i);
            }
            None => {
                let mut out = vec![(V3::ZERO, V3::ZERO); np];
                for (i, &k) in active.iter().enumerate() {
                    out[k] = u[i];
                }
                return Some(out);
            }
        }
    }
}
