//! A vessel's aerodynamic model: what the server builds from its parts'
//! shapes and definitions, and every client evaluates (design Decisions 4,
//! 8, 11; AERO-3). [`build`] voxelises the vessel, cuts it into slices and
//! gives each part its share of the body model ([`crate::body`]); wings and
//! canopies are terms of their own.

use crate::body::body_coeffs;
use crate::curve::MachCurve;
use crate::geometry::{PartShape, Pose, MAX_TRIANGLES_PER_VESSEL, V3};
use crate::sections::{longest_axis, sections};
use crate::voxel::{exposure, voxelise, Exposure, Grid, VoxelPart};
use crate::wing::wing_coeffs;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The voxel budget of a vessel with a command part (Decision 3).
pub const BUDGET_CONTROLLED: u32 = 250_000;
/// The voxel budget of a vessel without one, and of each part alone.
pub const BUDGET_DEBRIS: u32 = 20_000;

/// A wing panel's planform, from its definition's `[wing]` (Decision 9).
#[derive(Clone, Debug, PartialEq)]
pub struct WingPlanform {
    pub span_m: f64,
    pub root_chord_m: f64,
    pub tip_chord_m: f64,
    pub sweep_deg: f64,
    pub incidence_deg: f64,
    pub root_offset_m: V3,
    /// The prefab's surface node points along −X.
    pub mirrored: bool,
}

/// A parachute's canopy, a term of the model (Decision 14).
#[derive(Clone, Debug, PartialEq)]
pub struct Canopy {
    pub area_m2: f64,
    pub drag_coefficient: f64,
    pub point: V3,
}

/// One part as the build sees it.
#[derive(Clone, Debug)]
pub struct AeroPart {
    pub id: u32,
    /// The parent's id, 0 for the root.
    pub parent: u32,
    /// The rest pose relative to the root.
    pub pose: Pose,
    pub shape: Option<Arc<PartShape>>,
    pub wing: Option<WingPlanform>,
    pub canopy: Option<Canopy>,
}

/// A vessel's parts, and whether it has a command part (its voxel budget).
#[derive(Clone, Debug)]
pub struct VesselShape {
    pub parts: Vec<AeroPart>,
    pub controlled: bool,
}

/// A part's share of the body model (AERO-6, AERO-7, AERO-9; study §3,
/// §4), in the part's own axes. Areas are drag areas `D/q` (m²); the
/// evaluator multiplies `skin_m2` by the skin-friction coefficient.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyCoeffs {
    /// The vessel's main axis, toward its nose.
    pub axis: V3,
    /// The direction the part's slices are thinnest in, across `axis`.
    pub flat_normal: V3,
    /// FAR's flatness, `(λ_max/λ_min)^¼`, 1 for a round body.
    pub flatness: f64,
    /// The length the Reynolds number is taken on.
    pub reference_length_m: f64,
    /// Exposed wetted area times FAR's body skin-friction shape in Mach.
    pub skin_m2: MachCurve,
    /// Axial pressure and wave drag with the flow from the nose, and from
    /// the tail; never negative.
    pub axial_forward_m2: MachCurve,
    pub axial_backward_m2: MachCurve,
    /// Base drag with the flow from the nose (AERO-7), apart so that a
    /// firing engine can take it off.
    pub base_m2: MachCurve,
    pub axial_point: V3,
    /// Potential (slender-body) normal force, each way (AERO-9).
    pub potential_forward_m2: f64,
    pub potential_forward_point: V3,
    pub potential_backward_m2: f64,
    pub potential_backward_point: V3,
    /// Planform area for viscous crossflow.
    pub crossflow_m2: f64,
    pub crossflow_point: V3,
    /// The crossflow-weighted mean diameter, for the crossflow Reynolds
    /// number.
    pub crossflow_diameter_m: f64,
    /// FAR's pitching moment coefficients each way (negative, as FAR's).
    pub moment_forward_m3: MachCurve,
    pub moment_backward_m3: MachCurve,
    /// The roll damping arm: the evaluator's roll coefficient is
    /// `Cf·skin_m2(M)·roll_damping_m` ([`crate::body::body_coeffs`]).
    pub roll_damping_m: f64,
}

impl BodyCoeffs {
    /// The coefficients of a part with no share of the body.
    pub fn none() -> BodyCoeffs {
        BodyCoeffs {
            axis: [0.0, 1.0, 0.0],
            flat_normal: [1.0, 0.0, 0.0],
            flatness: 1.0,
            reference_length_m: 0.0,
            skin_m2: MachCurve::zero(),
            axial_forward_m2: MachCurve::zero(),
            axial_backward_m2: MachCurve::zero(),
            base_m2: MachCurve::zero(),
            axial_point: [0.0; 3],
            potential_forward_m2: 0.0,
            potential_forward_point: [0.0; 3],
            potential_backward_m2: 0.0,
            potential_backward_point: [0.0; 3],
            crossflow_m2: 0.0,
            crossflow_point: [0.0; 3],
            crossflow_diameter_m: 0.0,
            moment_forward_m3: MachCurve::zero(),
            moment_backward_m3: MachCurve::zero(),
            roll_damping_m: 0.0,
        }
    }

    /// These coefficients, given in the frame `pose` places the part in,
    /// in the part's own axes. [`BodyCoeffs::none`] stays as it is.
    fn into_part(self, pose: &Pose) -> BodyCoeffs {
        if self == BodyCoeffs::none() {
            return self;
        }
        let inv = pose.inverse();
        let (dir, at) = (|d: V3| inv.rotate(d), |p: V3| inv.apply(p));
        BodyCoeffs {
            axis: dir(self.axis),
            flat_normal: dir(self.flat_normal),
            axial_point: at(self.axial_point),
            potential_forward_point: at(self.potential_forward_point),
            potential_backward_point: at(self.potential_backward_point),
            crossflow_point: at(self.crossflow_point),
            ..self
        }
    }
}

/// A wing panel's coefficients (AERO-10..AERO-12; study §5.A–§5.E, built by
/// [`crate::wing::wing_coeffs`]). Vectors and points are in the part's own
/// axes. Every curve is a coefficient on the panel's area: the evaluator
/// takes lift as `CL·q·area_m2` and drag as `CD·q·area_m2`.
#[derive(Clone, Debug, PartialEq)]
pub struct WingCoeffs {
    /// The panel's normal (its lifting direction at positive α).
    pub normal: V3,
    /// Along the chord, toward the leading edge.
    pub chord: V3,
    /// Along the span, root to tip.
    pub span: V3,
    pub area_m2: f64,
    /// The mean aerodynamic chord, the length the profile drag's Reynolds
    /// number is taken on.
    pub mac_m: f64,
    /// The half-wing's aspect ratio, reflected across the body (Decision 9).
    pub aspect_ratio: f64,
    /// The share of the angle of attack the wings ahead leave (Decision 10).
    pub downwash_factor: f64,
    /// The share of the panel the air reaches (Decision 10).
    pub exposure: f64,
    /// The subsonic lift slope `CLα`, per radian.
    pub lift_slope_per_rad: MachCurve,
    /// The angle of attack the panel stalls past, radians.
    pub stall_angle_rad: MachCurve,
    /// The zero-lift wave drag coefficient.
    pub wave_drag: MachCurve,
    /// The induced drag factor: `CDi = induced_factor·CL²`.
    pub induced_factor: MachCurve,
    /// FAR's supersonic leading-edge factor on the shock-expansion normal
    /// force.
    pub k_le: MachCurve,
    /// The aerodynamic centre below the transonic blend (quarter MAC) and
    /// above it (half MAC).
    pub ac_subsonic: V3,
    pub ac_supersonic: V3,
}

/// One part's model.
#[derive(Clone, Debug, PartialEq)]
pub struct PartModel {
    pub id: u32,
    /// Its share of the vessel's body.
    pub body: BodyCoeffs,
    /// Its body by itself, for when it flies apart from the vessel the
    /// model is of (Decision 11).
    pub alone: BodyCoeffs,
    pub wing: Option<WingCoeffs>,
    pub canopy: Option<Canopy>,
    /// Exposed area projected on each direction it faces, in the part's
    /// axes: +x, −x, +y, −y, +z, −z.
    pub exposed_faces_m2: [f64; 6],
    pub wetted_m2: f64,
    /// It has a shape and the air touches none of it.
    pub shielded: bool,
}

/// A vessel's model.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The vessel's length along its main axis.
    pub reference_length_m: f64,
    /// The main axis toward the nose, in the vessel's (the root's) axes.
    pub axis: V3,
    /// In the order of [`VesselShape::parts`].
    pub parts: Vec<PartModel>,
    /// Each part's rest pose relative to the root, in the order of
    /// `parts`: where [`crate::eval::evaluate`] places it in the vessel.
    pub poses: Vec<Pose>,
    /// (distance from the nose, smoothed area) of each slice.
    pub area: Vec<(f64, f64)>,
    /// The ids of the parts with no shape, in part order: none given, none
    /// that could be voxelised, or beyond the vessel's triangle limit.
    pub unshaped: Vec<u32>,
}

/// The body as one voxelisation of `parts` (each `Some` at its pose) gives
/// it: the grid, each part's coefficients in the vessel's axes, the
/// exposed surface, and the sections' length, axis and area.
struct Body {
    grid: Grid,
    coeffs: Vec<BodyCoeffs>,
    exposures: Vec<Exposure>,
    length_m: f64,
    axis: V3,
    area: Vec<(f64, f64)>,
}

/// The body as [`Body`] says, its main axis the grid axis `axis` gives, or
/// the solid's longest extent with none.
fn body_of(parts: &[Option<(&PartShape, Pose)>], budget: u32, axis: Option<usize>) -> Body {
    let voxel_parts: Vec<VoxelPart> = parts
        .iter()
        .enumerate()
        .filter_map(|(index, p)| p.map(|(shape, pose)| VoxelPart { index, pose, shape }))
        .collect();
    let grid = voxelise(&voxel_parts, budget);
    let exposures = exposure(&grid, parts.len());
    let axis = axis.unwrap_or_else(|| longest_axis(&grid));
    let s = sections(&grid, &exposures, axis);
    let coeffs = body_coeffs(&grid, &s, &exposures);
    let mut axis = [0.0; 3];
    axis[s.axis] = 1.0;
    let area = s
        .smoothed
        .iter()
        .enumerate()
        .map(|(i, a)| ((i as f64 + 0.5) * s.dx, *a))
        .collect();
    Body {
        grid,
        coeffs,
        exposures,
        length_m: s.length_m,
        axis,
        area,
    }
}

/// The vessel's main axis (FAR's, study §2.1.1, `VehicleAerodynamics.cs`
/// 468–582): a vote of the shaped parts that are not wings, each giving
/// its +Y in the vessel's axes, componentwise in magnitude, times the
/// volume of its shape's bounding box; the grid axis with the most wins,
/// ties to Y, then X, then Z. `None` (the solid's longest extent) where no
/// part votes. A wider than long craft (a flying wing, a glider) so keeps
/// its fuselage's axis.
///
/// FAR takes a surface-attached part's vote from its attach node's
/// orientation; here every part votes by its own +Y, a radially attached
/// part (a side tank, a pod on a pylon) included. A known departure, for
/// the comparison with FAR (Task 13a).
fn main_axis(vessel: &VesselShape, taken: &[Option<(&PartShape, Pose)>]) -> Option<usize> {
    let mut votes = [0.0f64; 3];
    for (part, t) in vessel.parts.iter().zip(taken) {
        let Some((shape, pose)) = t else { continue };
        if part.wing.is_some() {
            continue;
        }
        let Some((lo, hi)) = shape.bounds() else {
            continue;
        };
        let volume = (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]);
        let up = pose.rotate([0.0, 1.0, 0.0]);
        for (v, u) in votes.iter_mut().zip(up) {
            let w = u.abs() * volume;
            if w.is_finite() {
                *v += w;
            }
        }
    }
    let mut axis = 1;
    for a in [0, 2] {
        if votes[a] > votes[axis] {
            axis = a;
        }
    }
    (votes[axis] > 0.0).then_some(axis)
}

/// A part by itself (Decision 11): what [`alone`] gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Alone {
    /// Its body by itself, [`PartModel::alone`].
    pub body: BodyCoeffs,
    /// Its wetted area by itself, the measure of a wing's exposure in a
    /// vessel (Decision 10).
    pub wetted_m2: f64,
}

/// A part by itself (Decision 11): voxelised alone at [`BUDGET_DEBRIS`] in
/// its own axes, along its own longest extent. It depends on the shape
/// only, so a server may keep it for each part and shape state across
/// rebuilds and hand it to [`build_with`].
pub fn alone(shape: &PartShape) -> Alone {
    let body = body_of(&[Some((shape, Pose::IDENTITY))], BUDGET_DEBRIS, None);
    let wetted_m2 = body.exposures.first().map_or(0.0, |e| e.wetted_m2);
    let coeffs = body
        .coeffs
        .into_iter()
        .next()
        .unwrap_or_else(BodyCoeffs::none);
    Alone {
        body: coeffs,
        wetted_m2,
    }
}

/// The vessel's model (Decisions 3, 8, 11, 19): its parts voxelised
/// together on the budget `controlled` gives, cut into slices, and each
/// part's share of the body model in its own axes.
///
/// Parts are taken in order while their triangles fit in
/// [`MAX_TRIANGLES_PER_VESSEL`]; the first that does not, and every part
/// after it, is left out. A part left out, one with no shape (or an empty
/// one), and one the voxeliser leaves out ([`Grid::left_out`]) is named in
/// [`Model::unshaped`] and has no body (`body` and `alone` are
/// [`BodyCoeffs::none`]; it keeps its canopy and its wing, whole).
/// Each shaped part's `alone` is [`alone`] of its shape, worked out once
/// for each distinct shape (parts sharing one `Arc`, as symmetric copies
/// do, share it).
///
/// A part with a `[wing]` is voxelised as any part, and has its wing's
/// coefficients besides ([`crate::wing::wing_coeffs`]): they depend on the
/// vessel (half-wings, downwash, exposure), so they are built every time,
/// from the part's wetted area in the vessel and in [`Alone`].
pub fn build(vessel: &VesselShape) -> Model {
    build_with(vessel, &|_| None)
}

/// [`build`], with each part `known` gives (by index in
/// [`VesselShape::parts`]) by itself taken as given: it must be [`alone`]
/// of that part's shape. Those it does not give are worked out as
/// [`build`] works them out; with every part given, nothing is voxelised
/// but the vessel.
pub fn build_with(vessel: &VesselShape, known: &dyn Fn(usize) -> Option<Alone>) -> Model {
    let mut triangles = 0usize;
    let mut over = false;
    let taken: Vec<Option<(&PartShape, Pose)>> = vessel
        .parts
        .iter()
        .map(|p| {
            let shape = p.shape.as_deref().filter(|s| !s.is_empty())?;
            if !over {
                triangles = triangles.saturating_add(shape.triangles.len());
                over = triangles > MAX_TRIANGLES_PER_VESSEL;
            }
            (!over).then_some((shape, p.pose))
        })
        .collect();
    let budget = if vessel.controlled {
        BUDGET_CONTROLLED
    } else {
        BUDGET_DEBRIS
    };
    let body = body_of(&taken, budget, main_axis(vessel, &taken));

    let mut shaped: Vec<bool> = taken.iter().map(Option::is_some).collect();
    for &i in &body.grid.left_out {
        if let Some(s) = shaped.get_mut(i as usize) {
            *s = false;
        }
    }
    // Each part's exposed surface, in its own axes.
    let mut faces = vec![([0.0f64; 6], 0.0f64); vessel.parts.len()];
    for c in &body.grid.surface {
        let p = c.part as usize;
        let (Some(part), Some(f)) = (vessel.parts.get(p), faces.get_mut(p)) else {
            continue;
        };
        let n = part.pose.inverse().rotate(c.normal);
        f.1 += c.area_m2;
        for (a, na) in n.iter().enumerate() {
            f.0[2 * a] += c.area_m2 * na.max(0.0);
            f.0[2 * a + 1] += c.area_m2 * (-na).max(0.0);
        }
    }

    // A vessel with no slices (no solid at all) has no body: its parts are
    // unshaped, not shielded.
    if body.area.is_empty() {
        shaped.iter_mut().for_each(|s| *s = false);
    }

    // Each distinct shape's `alone`, once; looked up by the `Arc`'s address
    // only, so the order of the map plays no part in the result.
    let mut alone_of: BTreeMap<*const PartShape, Alone> = BTreeMap::new();
    let mut alone_wetted = vec![0.0; vessel.parts.len()];
    let mut parts = Vec::with_capacity(vessel.parts.len());
    let mut unshaped = Vec::new();
    for (i, (part, coeffs)) in vessel.parts.iter().zip(body.coeffs).enumerate() {
        let (exposed_faces_m2, wetted_m2) = faces[i];
        let (body, alone_coeffs) = if shaped[i] {
            let by_itself = match (known(i), &part.shape) {
                (Some(a), _) => a,
                (None, Some(shape)) => alone_of
                    .entry(Arc::as_ptr(shape))
                    .or_insert_with(|| alone(shape))
                    .clone(),
                (None, None) => Alone {
                    body: BodyCoeffs::none(),
                    wetted_m2: 0.0,
                },
            };
            alone_wetted[i] = by_itself.wetted_m2;
            (coeffs.into_part(&part.pose), by_itself.body)
        } else {
            unshaped.push(part.id);
            (BodyCoeffs::none(), BodyCoeffs::none())
        };
        parts.push(PartModel {
            id: part.id,
            body,
            alone: alone_coeffs,
            wing: None,
            canopy: part.canopy.clone(),
            exposed_faces_m2,
            wetted_m2,
            shielded: shaped[i] && wetted_m2 <= 0.0,
        });
    }
    let wings = wing_coeffs(vessel, body.axis, &body.exposures, &alone_wetted);
    for (p, w) in parts.iter_mut().zip(wings) {
        p.wing = w;
    }
    Model {
        reference_length_m: body.length_m,
        axis: body.axis,
        parts,
        poses: vessel.parts.iter().map(|p| p.pose).collect(),
        area: body.area,
        unshaped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::MACH_KNOTS;
    use crate::flow::skin_friction;
    use crate::geometry::test_shapes::*;
    use crate::geometry::{add, scale};

    fn at(y: f64) -> Pose {
        Pose {
            position: [0.0, y, 0.0],
            ..Pose::IDENTITY
        }
    }

    fn part(id: u32, shape: Option<PartShape>, pose: Pose) -> AeroPart {
        AeroPart {
            id,
            parent: if id == 1 { 0 } else { 1 },
            pose,
            shape: shape.map(Arc::new),
            wing: None,
            canopy: None,
        }
    }

    fn vessel(parts: Vec<AeroPart>) -> VesselShape {
        VesselShape {
            parts,
            controlled: true,
        }
    }

    fn close(got: f64, want: f64, rel: f64) -> bool {
        ((got - want) / want).abs() <= rel
    }

    /// The vessel's axial drag area at `mach` without its base: the parts'
    /// axial pressure and their skin at FAR's skin friction at Re 10⁷.
    fn eval_axial(model: &Model, mach: f64) -> f64 {
        let cf = skin_friction(1e7, mach);
        model
            .parts
            .iter()
            .map(|p| p.body.axial_forward_m2.at(mach) + p.body.skin_m2.at(mach) * cf)
            .sum()
    }

    fn sum(model: &Model, f: impl Fn(&BodyCoeffs) -> f64) -> f64 {
        model.parts.iter().map(|p| f(&p.body)).sum()
    }

    /// A point of part `i`'s, in the vessel's axes.
    fn in_vessel(vessel: &VesselShape, i: usize, p: V3) -> V3 {
        vessel.parts[i].pose.apply(p)
    }

    /// AERO-3: three tanks stacked have the drag, skin and crossflow of one
    /// tank as long as the three.
    #[test]
    fn three_tanks_have_the_drag_of_one_long_tank() {
        let r = 0.625;
        let h = 1.875;
        let three = build(&vessel(vec![
            part(1, Some(cylinder(r, h, 64)), at(h)),
            part(2, Some(cylinder(r, h, 64)), at(0.0)),
            part(3, Some(cylinder(r, h, 64)), at(-h)),
        ]));
        let one = build(&vessel(vec![part(
            1,
            Some(cylinder(r, 3.0 * h, 64)),
            at(0.0),
        )]));
        for m in [0.5, 1.0, 2.0] {
            let (a, b) = (eval_axial(&three, m), eval_axial(&one, m));
            eprintln!("Mach {m}: three {a}, one {b}");
            assert!(close(a, b, 0.02), "axial at Mach {m}: three {a}, one {b}");
            let skin = |model: &Model| sum(model, |c| c.skin_m2.at(m));
            assert!(
                close(skin(&three), skin(&one), 0.02),
                "skin at Mach {m}: three {}, one {}",
                skin(&three),
                skin(&one)
            );
        }
        let cross = |model: &Model| sum(model, |c| c.crossflow_m2);
        assert!(
            close(cross(&three), cross(&one), 0.02),
            "crossflow: three {}, one {}",
            cross(&three),
            cross(&one)
        );
    }

    /// AERO-3: a part inside a fairing changes nothing, and is shielded.
    #[test]
    fn a_part_inside_a_fairing_changes_nothing() {
        let outer = || Some(cylinder(1.0, 6.0, 64));
        let with = build(&vessel(vec![
            part(1, outer(), at(0.0)),
            part(2, Some(cylinder(0.4, 1.5, 32)), at(0.5)),
        ]));
        let without = build(&vessel(vec![part(1, outer(), at(0.0))]));
        assert_eq!(with.parts[0].body, without.parts[0].body);
        assert_eq!(with.parts[0].alone, without.parts[0].alone);
        assert_eq!(with.parts[1].body, BodyCoeffs::none());
        assert!(with.parts[1].shielded);
        assert!(!with.parts[0].shielded);
        assert_eq!(with.parts[1].wetted_m2, 0.0);
    }

    /// A rotation of `deg` about +Y.
    fn about_y(deg: f64, position: V3) -> Pose {
        let (s, c) = (deg.to_radians() / 2.0).sin_cos();
        Pose {
            position,
            rotation: [0.0, s, 0.0, c],
        }
    }

    /// A cylinder with four box fins at 90°: the body's normal-force
    /// points lie on its axis, its planes of symmetry.
    #[test]
    fn a_symmetric_vessel_has_its_normal_force_points_on_its_plane_of_symmetry() {
        let r = 0.625;
        let mut parts = vec![
            part(1, Some(cylinder(r, 4.0, 64)), at(0.0)),
            part(6, Some(frustum(r, 0.0, 2.0, 3.5, 64)), at(0.0)),
        ];
        for k in 0..4 {
            let angle = 90.0 * k as f64;
            let pose = about_y(angle, [0.0; 3]);
            let position = pose.rotate([r + 0.3, -1.5, 0.0]);
            parts.push(part(
                2 + k,
                Some(cuboid([0.3, 0.4, 0.02])),
                about_y(angle, position),
            ));
        }
        let v = vessel(parts);
        let model = build(&v);
        let weighted = |amount: &dyn Fn(&BodyCoeffs) -> f64, point: &dyn Fn(&BodyCoeffs) -> V3| {
            let mut total = 0.0;
            let mut p = [0.0; 3];
            for (i, pm) in model.parts.iter().enumerate() {
                let w = amount(&pm.body);
                total += w;
                p = add(p, scale(in_vessel(&v, i, point(&pm.body)), w));
            }
            (total, scale(p, 1.0 / total))
        };
        let (c, cp) = weighted(&|b| b.crossflow_m2, &|b| b.crossflow_point);
        assert!(c > 0.0);
        let (pf, pfp) = weighted(&|b| b.potential_forward_m2, &|b| b.potential_forward_point);
        let (pb, pbp) = weighted(&|b| b.potential_backward_m2, &|b| {
            b.potential_backward_point
        });
        assert!(pf > 0.0, "the nose makes potential normal force");
        for (name, total, p) in [
            ("crossflow", c, cp),
            ("forward", pf, pfp),
            ("backward", pb, pbp),
        ] {
            if total == 0.0 {
                continue;
            }
            assert!(p[0].abs() < 1e-9 && p[2].abs() < 1e-9, "{name} at {p:?}");
        }
        // Each fin carries crossflow at its own place across the axis.
        for (i, pm) in model.parts.iter().enumerate().skip(2) {
            let p = in_vessel(&v, i, pm.body.crossflow_point);
            assert!(p[0].hypot(p[2]) > r, "fin {i} at {p:?}");
        }
    }

    /// AERO-9: a slender body has more normal force for its frontal area
    /// than a stubby one.
    #[test]
    fn a_slender_body_has_more_normal_force_per_frontal_area_than_a_stubby_one() {
        let r = 0.5;
        let body = |length: f64| {
            let nose = frustum(0.0, r, length / 2.0, length / 2.0 + 1.0, 48);
            let model = build(&vessel(vec![
                part(1, Some(cylinder(r, length, 48)), at(0.0)),
                part(2, Some(nose), at(0.0)),
            ]));
            let a_max = std::f64::consts::PI * r * r;
            sum(&model, |c| c.potential_forward_m2 + c.crossflow_m2) / a_max
        };
        let (slender, stubby) = (body(10.0 * 2.0 * r), body(2.0 * 2.0 * r));
        assert!(slender > stubby, "slender {slender}, stubby {stubby}");
    }

    /// Review Focus 1: a part with no shape makes no body force, is named,
    /// and changes nothing for the others.
    #[test]
    fn a_part_with_no_shape_makes_no_body_force() {
        let cyl = || Some(cylinder(0.625, 3.0, 48));
        let mut v = vessel(vec![part(1, cyl(), at(0.0)), part(2, None, at(2.0))]);
        v.parts[1].canopy = Some(Canopy {
            area_m2: 10.0,
            drag_coefficient: 1.0,
            point: [0.0; 3],
        });
        let with = build(&v);
        let alone = build(&vessel(vec![part(1, cyl(), at(0.0))]));
        assert_eq!(with.parts[1].body, BodyCoeffs::none());
        assert_eq!(with.parts[1].alone, BodyCoeffs::none());
        assert_eq!(with.parts[1].canopy, v.parts[1].canopy);
        assert!(!with.parts[1].shielded);
        assert_eq!(with.unshaped, vec![2]);
        assert_eq!(with.parts[0], alone.parts[0]);
        // An empty shape is no shape.
        let empty = build(&vessel(vec![
            part(1, cyl(), at(0.0)),
            part(2, Some(PartShape::default()), at(2.0)),
        ]));
        assert_eq!(empty.unshaped, vec![2]);
        assert_eq!(empty.parts[1].body, BodyCoeffs::none());
        // So is one the voxeliser leaves out (a pose at no finite point).
        let nowhere = build(&vessel(vec![
            part(1, cyl(), at(0.0)),
            part(2, cyl(), at(f64::NAN)),
        ]));
        assert_eq!(nowhere.unshaped, vec![2]);
        assert_eq!(nowhere.parts[1].body, BodyCoeffs::none());
        assert_eq!(nowhere.parts[1].alone, BodyCoeffs::none());
        assert_eq!(nowhere.parts[0], alone.parts[0]);
    }

    /// Decision 0 (no result depends on evaluation order) and AERO-15 (the
    /// editor and flight build the same model): the same vessel builds to
    /// the same model.
    #[test]
    fn the_build_is_deterministic() {
        let v = vessel(vec![
            part(1, Some(frustum(0.0, 0.625, 1.0, 2.5, 48)), at(0.0)),
            part(2, Some(cylinder(0.625, 2.0, 48)), at(0.0)),
            part(3, Some(cuboid([0.3, 0.4, 0.02])), at(-0.5)),
        ]);
        assert_eq!(build(&v), build(&v));
    }

    /// Decision 11: a part's `alone` is its body in a vessel of it alone.
    #[test]
    fn alone_is_the_part_by_itself() {
        let r = 0.625;
        let second = || Some(frustum(r, 0.3, -1.0, 1.0, 48));
        let stack = build(&vessel(vec![
            part(1, Some(cylinder(r, 2.0, 48)), at(0.0)),
            part(2, second(), at(2.0)),
        ]));
        let by_itself = build(&VesselShape {
            parts: vec![part(2, second(), Pose::IDENTITY)],
            controlled: false,
        });
        assert_eq!(stack.parts[1].alone, by_itself.parts[0].body);
        assert_ne!(stack.parts[1].alone, BodyCoeffs::none());
    }

    /// The vessel's axial pressure, given out among the parts, never makes
    /// a part pull forward, and keeps the vessel's total (AERO-7, AERO-8:
    /// a slice's share of the wave drag can be negative).
    #[test]
    fn no_part_is_given_thrust_and_the_total_is_kept() {
        use crate::sections::pressure_curves;
        let r = 0.625;
        // A cone, a tank of eight short parts and a boat-tail: the eighth
        // tank part's own shares of the wave drag sum to less than nothing
        // at Mach 5.
        let mut parts = vec![part(1, Some(frustum(r, 0.0, 2.0, 3.0, 48)), at(0.0))];
        for k in 0..8 {
            parts.push(part(
                2 + k,
                Some(cylinder(r, 0.5, 48)),
                at(1.75 - 0.5 * k as f64),
            ));
        }
        parts.push(part(10, Some(frustum(0.3, r, -3.0, -2.0, 48)), at(0.0)));
        let shapes: Vec<PartShape> = parts
            .iter()
            .map(|p| (**p.shape.as_ref().unwrap()).clone())
            .collect();
        let model = build(&vessel(parts.clone()));
        // The vessel's own totals.
        let voxel_parts: Vec<VoxelPart> = shapes
            .iter()
            .enumerate()
            .map(|(index, shape)| VoxelPart {
                index,
                pose: parts[index].pose,
                shape,
            })
            .collect();
        let grid = voxelise(&voxel_parts, BUDGET_CONTROLLED);
        let s = sections(
            &grid,
            &exposure(&grid, parts.len()),
            crate::sections::longest_axis(&grid),
        );
        let mut pulled = false;
        for forward in [true, false] {
            let (pressure, _) = pressure_curves(&grid, &s, forward);
            for (k, &m) in MACH_KNOTS.iter().enumerate() {
                let mut raw = vec![0.0; parts.len()];
                for (i, share) in s.share.iter().enumerate() {
                    for &(p, w) in share {
                        raw[p as usize] += w * pressure[i].0[k];
                    }
                }
                pulled |= raw.iter().any(|x| *x < 0.0);
                let total: f64 = pressure.iter().map(|c| c.0[k]).sum();
                let shared: f64 = model
                    .parts
                    .iter()
                    .map(|p| {
                        let c = if forward {
                            &p.body.axial_forward_m2
                        } else {
                            &p.body.axial_backward_m2
                        };
                        assert!(c.0[k] >= 0.0, "part {} pulls at Mach {m}: {}", p.id, c.0[k]);
                        c.0[k]
                    })
                    .sum();
                assert!(total >= 0.0, "Mach {m}: vessel total {total}");
                assert!(
                    (shared - total).abs() <= 1e-9 * total.abs().max(1e-12),
                    "Mach {m}, forward {forward}: shared {shared}, total {total}"
                );
            }
        }
        assert!(pulled, "no part's own shares pull: the case tests nothing");
    }

    /// Audit row 1: the subsonic skin area of a cylinder is the same on a
    /// budget of 20,000 cells and of 250,000.
    #[test]
    fn skin_drag_does_not_depend_on_the_budget() {
        let skin = |controlled: bool| {
            let model = build(&VesselShape {
                parts: vec![part(1, Some(cylinder(0.625, 5.0, 64)), at(0.0))],
                controlled,
            });
            sum(&model, |c| c.skin_m2.at(0.5))
        };
        let (debris, vessel) = (skin(false), skin(true));
        assert!(
            close(debris, vessel, 0.03),
            "20,000: {debris}, 250,000: {vessel}"
        );
    }

    /// Decision 0: the body's normal force, potential and crossflow, and
    /// its moments are the same on a budget of 20,000 cells and of 250,000.
    #[test]
    fn body_lift_does_not_depend_on_the_budget() {
        let r = 0.625;
        let figures = |controlled: bool| {
            let model = build(&VesselShape {
                parts: vec![
                    part(1, Some(frustum(r, 0.0, 2.0, 4.0, 64)), at(0.0)),
                    part(2, Some(cylinder(r, 4.0, 64)), at(0.0)),
                ],
                controlled,
            });
            [
                sum(&model, |c| c.potential_forward_m2),
                sum(&model, |c| c.crossflow_m2),
                sum(&model, |c| c.moment_forward_m3.at(0.3)),
                sum(&model, |c| c.moment_forward_m3.at(10.0)),
                sum(&model, |c| c.roll_damping_m * c.skin_m2.at(0.5)),
            ]
        };
        let (debris, vessel) = (figures(false), figures(true));
        eprintln!("20,000: {debris:?}\n250,000: {vessel:?}");
        for (k, (a, b)) in debris.iter().zip(&vessel).enumerate() {
            assert!(close(*a, *b, 0.03), "figure {k}: 20,000 {a}, 250,000 {b}");
        }
    }

    /// Decision 11: `alone` depends on the shape only, so the coefficients
    /// a server keeps and hands to `build_with` give the model `build`
    /// gives, and parts sharing a shape share its `alone`.
    #[test]
    fn alone_given_or_shared_gives_the_same_model() {
        let r = 0.625;
        let tank = Arc::new(cylinder(r, 1.0, 48));
        let fin = Arc::new(cuboid([0.3, 0.4, 0.02]));
        let mut parts = vec![
            part(1, Some(frustum(r, 0.0, 1.5, 3.0, 48)), at(0.0)),
            part(2, None, at(1.0)),
            part(3, None, at(0.0)),
        ];
        parts[1].shape = Some(tank.clone());
        parts[2].shape = Some(tank.clone());
        for k in 0..2 {
            let side = if k == 0 { 1.0 } else { -1.0 };
            let mut p = part(
                4 + k,
                None,
                about_y(90.0 + 180.0 * k as f64, [side * (r + 0.3), 0.0, 0.0]),
            );
            p.shape = Some(fin.clone());
            p.wing = Some(fin_wing());
            parts.push(p);
        }
        let v = vessel(parts);
        let built = build(&v);
        // The wings' exposure comes from the parts given.
        let w = built.parts[3].wing.as_ref().expect("a wing");
        assert!(w.exposure > 0.5 && w.exposure <= 1.0, "{}", w.exposure);
        let given: Vec<Alone> = v
            .parts
            .iter()
            .map(|p| alone(p.shape.as_deref().unwrap()))
            .collect();
        assert_eq!(build_with(&v, &|i| Some(given[i].clone())), built);
        // Only some given.
        assert_eq!(
            build_with(&v, &|i| (i % 2 == 0).then(|| given[i].clone())),
            built
        );
        assert_eq!(built.parts[1].alone, built.parts[2].alone);
        assert_eq!(built.parts[3].alone, built.parts[4].alone);
        assert_ne!(built.parts[1].alone, BodyCoeffs::none());
    }

    /// The planform of the box fin `cuboid([0.3, 0.4, 0.02])`: its root at
    /// +X, spanning −X.
    fn fin_wing() -> WingPlanform {
        WingPlanform {
            span_m: 0.6,
            root_chord_m: 0.8,
            tip_chord_m: 0.8,
            sweep_deg: 0.0,
            incidence_deg: 0.0,
            root_offset_m: [0.3, 0.0, 0.0],
            mirrored: false,
        }
    }

    /// A part under a rotated pose has its axis and flat normal in its own
    /// axes: a plate thin along its X and long along its Y.
    #[test]
    fn a_rotated_part_has_its_directions_in_its_own_axes() {
        let plate = || Some(cuboid([0.05, 2.0, 0.5]));
        let quarter = |axis: usize| {
            let (s, c) = (45f64.to_radians().sin(), 45f64.to_radians().cos());
            let mut rotation = [0.0, 0.0, 0.0, c];
            rotation[axis] = s;
            Pose {
                position: [0.0; 3],
                rotation,
            }
        };
        let x = [1.0, 0.0, 0.0];
        let y = [0.0, 1.0, 0.0];
        let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        // About Y: still long along the vessel's Y, thin along its Z.
        // About Z: long along the vessel's X, thin along its Y.
        for (axis, vessel_axis, vessel_normal) in [(1, y, [0.0, 0.0, 1.0]), (2, x, y)] {
            let model = build(&VesselShape {
                parts: vec![part(1, plate(), quarter(axis))],
                controlled: false,
            });
            assert!((dot(model.axis, vessel_axis).abs() - 1.0).abs() < 1e-12);
            let b = &model.parts[0].body;
            assert!(b.flatness > 1.5, "flatness {}", b.flatness);
            assert!(
                (dot(b.axis, y).abs() - 1.0).abs() < 1e-9,
                "axis {:?}",
                b.axis
            );
            assert!(
                (dot(b.flat_normal, x).abs() - 1.0).abs() < 1e-9,
                "about {axis}: flat normal {:?}, the vessel's {vessel_normal:?}",
                b.flat_normal
            );
            // The same as the plate unturned, in its own axes.
            assert_eq!(model.parts[0].alone, alone(&cuboid([0.05, 2.0, 0.5])).body);
        }
    }

    /// A shape with no solid in it gives no slices: its part is unshaped,
    /// not shielded.
    #[test]
    fn a_vessel_with_no_slices_has_its_parts_unshaped() {
        let model = build(&VesselShape {
            parts: vec![part(1, Some(sheet(1.0, 1.0)), at(0.0))],
            controlled: false,
        });
        assert!(model.area.is_empty(), "{} slices", model.area.len());
        assert_eq!(model.unshaped, vec![1]);
        assert!(!model.parts[0].shielded);
        assert_eq!(model.parts[0].body, BodyCoeffs::none());
        assert_eq!(model.parts[0].alone, BodyCoeffs::none());
    }

    /// AERO-3 with AERO-10: a wing inside a fairing has no exposure, and
    /// keeps the rest of its coefficients; one on the outside of the same
    /// body has nearly all of its own.
    #[test]
    fn a_wing_inside_a_fairing_has_no_exposure() {
        let fin = WingPlanform {
            span_m: 0.6,
            root_chord_m: 0.5,
            tip_chord_m: 0.5,
            sweep_deg: 0.0,
            incidence_deg: 0.0,
            root_offset_m: [0.0; 3],
            mirrored: false,
        };
        let wing_at = |x: f64| AeroPart {
            wing: Some(fin.clone()),
            ..part(
                2,
                Some(plate(0.6, 0.5, 0.04)),
                at(0.0).then(&Pose {
                    position: [x, 0.0, 0.0],
                    ..Pose::IDENTITY
                }),
            )
        };
        let inside = build(&vessel(vec![
            part(1, Some(cylinder(1.0, 6.0, 64)), at(0.0)),
            wing_at(0.3),
        ]));
        let w = inside.parts[1].wing.as_ref().expect("a wing");
        assert_eq!(w.exposure, 0.0);
        assert!(w.lift_slope_per_rad.at(0.0) > 0.0);
        assert!(inside.parts[1].shielded);
        let outside = build(&vessel(vec![
            part(1, Some(cylinder(1.0, 6.0, 64)), at(0.0)),
            wing_at(-1.0),
        ]));
        let w = outside.parts[1].wing.as_ref().expect("a wing");
        assert!(w.exposure > 0.8 && w.exposure <= 1.0, "{}", w.exposure);
        // A wing with no shape keeps its lift whole (Review Focus 1).
        let unshaped = build(&vessel(vec![
            part(1, Some(cylinder(1.0, 6.0, 64)), at(0.0)),
            AeroPart {
                shape: None,
                ..wing_at(-1.0)
            },
        ]));
        assert_eq!(unshaped.unshaped, vec![2]);
        assert_eq!(unshaped.parts[1].wing.as_ref().unwrap().exposure, 1.0);
    }

    /// A rotation of `deg` about +Z.
    fn about_z(deg: f64, position: V3) -> Pose {
        let (s, c) = (deg.to_radians() / 2.0).sin_cos();
        Pose {
            position,
            rotation: [0.0, 0.0, s, c],
        }
    }

    /// A wing panel whose shape is `plate(span, chord, thickness)`.
    fn panel_part(id: u32, span: f64, chord: f64, pose: Pose) -> AeroPart {
        AeroPart {
            wing: Some(WingPlanform {
                span_m: span,
                root_chord_m: chord,
                tip_chord_m: chord,
                sweep_deg: 0.0,
                incidence_deg: 0.0,
                root_offset_m: [0.0; 3],
                mirrored: false,
            }),
            ..part(id, Some(plate(span, chord, 0.1)), pose)
        }
    }

    /// Study §2.1.1 (FAR's vote of the parts that are not wings): a flying
    /// wing, wider than it is long, keeps its fuselage's axis, and its
    /// halves stay half-wings; a rocket is along Y; a fuselage turned along
    /// X, under wings spanning ±Y beyond its length, is along X.
    #[test]
    fn the_main_axis_is_the_fuselage_s_not_the_longest_extent() {
        let y = [0.0, 1.0, 0.0];
        // A 2 m fuselage along Y with 4 m wings each side.
        let flying_wing = build(&vessel(vec![
            part(1, Some(cylinder(0.5, 2.0, 32)), at(0.0)),
            panel_part(2, 4.0, 1.5, about_z(0.0, [-0.5, 0.0, 0.0])),
            panel_part(3, 4.0, 1.5, about_y(180.0, [0.5, 0.0, 0.0])),
        ]));
        assert_eq!(flying_wing.axis, y);
        for p in &flying_wing.parts[1..] {
            let w = p.wing.as_ref().unwrap();
            assert!(
                (w.aspect_ratio - 2.0 * 16.0 / 6.0).abs() < 1e-12,
                "AR {}",
                w.aspect_ratio
            );
        }
        // A rocket.
        let rocket = build(&vessel(vec![
            part(1, Some(frustum(0.625, 0.0, 2.0, 3.5, 32)), at(0.0)),
            part(2, Some(cylinder(0.625, 4.0, 32)), at(0.0)),
        ]));
        assert_eq!(rocket.axis, y);
        // A fuselage turned along X, 2 m, under 3 m wings spanning ±Y.
        let turned = build(&vessel(vec![
            part(1, Some(cylinder(0.5, 2.0, 32)), about_z(90.0, [0.0; 3])),
            panel_part(2, 3.0, 1.0, about_z(90.0, [0.0, -0.5, 0.0])),
            panel_part(3, 3.0, 1.0, about_z(-90.0, [0.0, 0.5, 0.0])),
        ]));
        assert_eq!(turned.axis, [1.0, 0.0, 0.0]);
        // Both are sliced along the fuselage, not across the span (9 m and
        // 7 m), which the longest extent would have chosen.
        for m in [&flying_wing, &turned] {
            assert!(
                m.reference_length_m < 2.5,
                "length {}",
                m.reference_length_m
            );
        }
    }

    /// A 50-part vessel of 4 distinct shapes (`cargo test --release -p
    /// nova-aero fifty_parts -- --ignored --nocapture`): its build with
    /// every part's shape its own, as before `alone` was shared, with the
    /// shapes shared, and with every `alone` given. Its 24 fins are wings.
    #[test]
    #[ignore]
    fn the_build_of_fifty_parts_is_timed() {
        use std::time::Instant;
        let r = 0.625;
        let nose = Arc::new(frustum(r, 0.0, 0.0, 1.5, 48));
        let tank = Arc::new(cylinder(r, 1.0, 48));
        let fin = Arc::new(cuboid([0.3, 0.4, 0.02]));
        let bell = Arc::new(frustum(0.4, 0.15, -0.6, 0.0, 32));
        let mut shapes: Vec<(Arc<PartShape>, Pose)> = vec![(nose, at(10.0))];
        for k in 0..20 {
            shapes.push((tank.clone(), at(9.5 - k as f64)));
        }
        for ring in 0..6 {
            for k in 0..4 {
                let angle = 90.0 * k as f64;
                let pose = about_y(angle, [0.0; 3]);
                let position = add(
                    pose.rotate([r + 0.3, 0.0, 0.0]),
                    [0.0, 8.0 - 3.0 * ring as f64, 0.0],
                );
                shapes.push((fin.clone(), about_y(angle, position)));
            }
        }
        for k in 0..5 {
            let offset = if k == 0 {
                [0.0; 3]
            } else {
                about_y(90.0 * k as f64, [0.0; 3]).rotate([0.4, 0.0, 0.0])
            };
            shapes.push((
                bell.clone(),
                Pose {
                    position: add(offset, [0.0, -10.5, 0.0]),
                    ..Pose::IDENTITY
                },
            ));
        }
        assert_eq!(shapes.len(), 50);
        let shared = vessel(
            shapes
                .iter()
                .enumerate()
                .map(|(i, (s, pose))| AeroPart {
                    shape: Some(s.clone()),
                    wing: Arc::ptr_eq(s, &fin).then(fin_wing),
                    ..part(i as u32 + 1, None, *pose)
                })
                .collect(),
        );
        let mut own = shared.clone();
        for p in &mut own.parts {
            p.shape = p.shape.as_deref().map(|s| Arc::new(s.clone()));
        }
        let t = Instant::now();
        let a = build(&own);
        let before = t.elapsed();
        let t = Instant::now();
        let b = build(&shared);
        let after = t.elapsed();
        let mut by_shape: BTreeMap<*const PartShape, Alone> = BTreeMap::new();
        let given: Vec<Alone> = shared
            .parts
            .iter()
            .map(|p| {
                let s = p.shape.as_ref().unwrap();
                by_shape
                    .entry(Arc::as_ptr(s))
                    .or_insert_with(|| alone(s))
                    .clone()
            })
            .collect();
        assert_eq!(b.parts.iter().filter(|p| p.wing.is_some()).count(), 24);
        let t = Instant::now();
        let c = build_with(&shared, &|i| Some(given[i].clone()));
        let cached = t.elapsed();
        eprintln!("50 parts: every shape its own {before:?}, shapes shared {after:?}, every alone given {cached:?}");
        assert_eq!(a, b);
        assert_eq!(b, c);
    }
}
