//! Parts and flows the evaluator's tests (and the server's) evaluate.
//!
//! The parts are made here by hand (a body, the same with a base, a fin, a
//! canopy), so that a change to the build does not change them: they are
//! inputs, not anything a test asserts.

use crate::build::{build, AeroPart, VesselShape, WingPlanform};
use crate::curve::MachCurve;
use crate::eval::{Air, PartFlow};
use crate::flow::smoothstep;
use crate::frame::{Pose, V3};
use crate::model::{BodyCoeffs, Canopy, PartModel, WingCoeffs};

/// Sea-level air.
pub const SEA_LEVEL: Air = Air {
    density_kg_m3: 1.225,
    speed_of_sound_m_s: 340.0,
    temperature_k: 288.15,
    adiabatic_index: 1.4,
};

/// A round body along +Y, 10 m long, its coefficients made up by hand in
/// the shape the build gives them; with `base`, base drag besides.
pub fn cylinder(base: bool) -> PartModel {
    let body = BodyCoeffs {
        axis: [0.0, 1.0, 0.0],
        flat_normal: [1.0, 0.0, 0.0],
        flatness: 1.0,
        reference_length_m: 10.0,
        skin_m2: MachCurve::from_fn(|m| 30.0 * (0.05 + 0.95 * smoothstep(1.0, 2.0, m))),
        axial_forward_m2: MachCurve::from_fn(|m| {
            0.1 + 0.6 * smoothstep(0.8, 1.1, m) - 0.2 * smoothstep(1.1, 5.0, m)
        }),
        axial_backward_m2: MachCurve::from_fn(|m| 0.3 + 0.9 * smoothstep(0.8, 1.2, m)),
        base_m2: if base {
            MachCurve::from_fn(|m| {
                0.1 + 0.4 * smoothstep(0.7, 1.0, m) - 0.3 * smoothstep(1.0, 4.0, m)
            })
        } else {
            MachCurve::zero()
        },
        axial_point: [0.0, 0.1, 0.0],
        potential_forward_m2: 0.8,
        potential_forward_point: [0.0, 4.0, 0.0],
        potential_backward_m2: 0.6,
        potential_backward_point: [0.0, -4.5, 0.0],
        crossflow_m2: 12.0,
        crossflow_point: [0.0, 0.5, 0.0],
        crossflow_diameter_m: 1.25,
        moment_forward_m3: MachCurve::from_fn(|m| -0.5 - 0.1 * m.min(6.0)),
        moment_backward_m3: MachCurve::from_fn(|m| -0.3 - 0.15 * m.min(6.0)),
        roll_damping_m: 0.4,
    };
    let mut alone = body.clone();
    alone.skin_m2 = MachCurve::from_fn(|m| 40.0 * (0.05 + 0.95 * smoothstep(1.0, 2.0, m)));
    alone.axial_forward_m2 = MachCurve::from_fn(|m| 0.4 + 0.8 * smoothstep(0.8, 1.1, m));
    alone.base_m2 = MachCurve::from_fn(|m| 0.6 + 0.2 * smoothstep(0.7, 1.0, m));
    alone.potential_forward_m2 = 1.2;
    alone.crossflow_m2 = 14.0;
    PartModel {
        id: if base { 2 } else { 1 },
        body,
        alone,
        wing: None,
        canopy: None,
        exposed_faces_m2: [5.0, 5.0, 0.5, 0.0, 5.0, 5.0],
        wetted_m2: 39.0,
        shielded: false,
    }
}

/// The cylinder flattened: `F = 2`, thinnest along Z.
pub fn flat_body() -> PartModel {
    let mut p = cylinder(false);
    p.id = 3;
    p.body.flatness = 2.0;
    p.body.flat_normal = [0.0, 0.0, 1.0];
    p
}

/// A wing panel's part model from its planform, as the build gives it for
/// a vessel of that panel alone with no shape (so no body). The panel
/// lies in the part's X–Y plane, its normal +Z.
pub fn wing_part(
    id: u32,
    span_m: f64,
    root_chord_m: f64,
    tip_chord_m: f64,
    sweep_deg: f64,
) -> PartModel {
    let vessel = VesselShape {
        parts: vec![AeroPart {
            id,
            parent: 0,
            pose: Pose::IDENTITY,
            shape: None,
            wing: Some(WingPlanform {
                span_m,
                root_chord_m,
                tip_chord_m,
                sweep_deg,
                incidence_deg: 0.0,
                root_offset_m: [0.0; 3],
                mirrored: false,
            }),
            canopy: None,
        }],
        controlled: false,
    };
    build(&vessel).parts.remove(0)
}

/// A tail fin of aspect ratio 2.2 and 0.33 m², in the part's X–Y plane
/// (normal +Z, span −X, leading edge +Y), its curves made up by hand in
/// the shapes the build gives (FAR's lift slope with `1 − M²` frozen from
/// Mach 0.9, a stall angle of `1.6/CLα` to 60°, a transonic wave-drag rise
/// to the diamond's `4τ²/β`, an induced factor with `e = 0.8`).
pub fn fin() -> PartModel {
    let aspect_ratio = 2.2;
    let tan_half: f64 = 0.5;
    let slope = move |m: f64| {
        let b2 = if m < 0.9 { 1.0 - m * m } else { 0.19 };
        2.0 * std::f64::consts::PI * aspect_ratio
            / (2.0 + (aspect_ratio * aspect_ratio * (b2 + tan_half * tan_half) + 4.0).sqrt())
    };
    let sixty = 60f64.to_radians();
    let beta = |m: f64| (m * m - 1.0).max(0.44).sqrt();
    let supersonic_wave = |m: f64| 0.009216 / beta(m);
    PartModel {
        id: 4,
        body: BodyCoeffs::none(),
        alone: BodyCoeffs::none(),
        wing: Some(WingCoeffs {
            normal: [0.0, 0.0, 1.0],
            chord: [0.0, 1.0, 0.0],
            span: [-1.0, 0.0, 0.0],
            area_m2: 0.33,
            mac_m: 0.59,
            aspect_ratio,
            downwash_factor: 1.0,
            exposure: 1.0,
            lift_slope_per_rad: MachCurve::from_fn(slope),
            stall_angle_rad: MachCurve::from_fn(|m| {
                let low = 1.6 / slope(m.min(0.8));
                low + (sixty - low) * ((m - 0.8) / 0.6).clamp(0.0, 1.0)
            }),
            wave_drag: MachCurve::from_fn(|m| {
                let rise = 0.025 * smoothstep(0.85, 1.15, m);
                let t = ((m - 1.2) / 0.2).clamp(0.0, 1.0);
                rise * (1.0 - t) + supersonic_wave(m) * t
            }),
            induced_factor: MachCurve::from_fn(|m| {
                let s = smoothstep(0.8, 1.4, m);
                (s * beta(m) + 1.0 - s) / (std::f64::consts::PI * aspect_ratio * 0.8)
            }),
            k_le: MachCurve::from_fn(|m| 1.0 + 0.15 * smoothstep(1.2, 3.0, m)),
            ac_subsonic: [-0.27, 0.05, 0.0],
            ac_supersonic: [-0.27, -0.04, 0.0],
        }),
        canopy: None,
        exposed_faces_m2: [0.0, 0.0, 0.01, 0.01, 0.33, 0.33],
        wetted_m2: 0.68,
        shielded: false,
    }
}

/// A canopy of 20 m², Cd 0.8, 1 m above the part's origin, on a part with
/// no body.
pub fn canopy_part() -> PartModel {
    PartModel {
        id: 5,
        body: BodyCoeffs::none(),
        alone: BodyCoeffs::none(),
        wing: None,
        canopy: Some(Canopy {
            area_m2: 20.0,
            drag_coefficient: 0.8,
            point: [0.0, 1.0, 0.0],
        }),
        exposed_faces_m2: [0.0; 6],
        wetted_m2: 0.0,
        shielded: false,
    }
}

/// A velocity of `speed` at angle of attack `alpha_deg` and sideslip
/// `beta_deg` to the +Y axis: the air comes from below (−Z) at positive α
/// and from −X at positive β.
pub fn velocity(speed: f64, alpha_deg: f64, beta_deg: f64) -> V3 {
    let (a, b) = (alpha_deg.to_radians(), beta_deg.to_radians());
    [
        -speed * a.cos() * b.sin(),
        speed * a.cos() * b.cos(),
        -speed * a.sin(),
    ]
}

/// A flow with no rotation, exhaust or canopy.
pub fn still(velocity: V3) -> PartFlow {
    PartFlow {
        velocity,
        angular_velocity: [0.0; 3],
        exhaust: 0.0,
        chute: 0.0,
        alone: false,
    }
}

