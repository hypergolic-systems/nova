//! A vessel's aerodynamic model: what the server builds from its parts'
//! shapes and definitions ([`crate::build`]), and every client evaluates
//! ([`crate::eval`]) (design Decisions 4, 8, 11; AERO-3). Plain data, std
//! only (Decision 1): the C# port mirrors these types.

use crate::curve::MachCurve;
use crate::frame::{Pose, V3};

/// A parachute's canopy, a term of the model (Decision 14).
#[derive(Clone, Debug, PartialEq)]
pub struct Canopy {
    pub area_m2: f64,
    pub drag_coefficient: f64,
    pub point: V3,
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
    /// `Cf·skin_m2(M)·roll_damping_m` (`crate::body::body_coeffs`).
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
    pub(crate) fn into_part(self, pose: &Pose) -> BodyCoeffs {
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
    /// The nose's coordinate along `axis` in the vessel's axes (the
    /// solid's `+axis` end; 0 with no solid): [`Model::area`]'s distances
    /// are measured back from it.
    pub nose_m: f64,
    /// Twice the largest half-wing's semispan (a whole wing tip to tip), 0
    /// with no wings: the reference span (`crate::stability`).
    pub span_m: f64,
    /// In the order of `VesselShape::parts`.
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
