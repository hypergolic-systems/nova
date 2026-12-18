//! The shared cases: parts, flows and the forces [`crate::eval`] gives for
//! them, written to `tests/cases.txt`, which the C# port of the evaluator
//! is checked against to 1e-9 (Decision 15; `plugins/Nova.AeroCases`).
//!
//! A header line, `# nova evaluator cases v1`, then one case per line:
//!
//! ```text
//! # nova evaluator cases v1
//! case <name> <flat part…> | <ρ a T γ> | <v 3> <ω 3> <exhaust> <chute> <alone> <L> <stall_before> <steady> | <F 3> <M 3> <stall_after>
//! ```
//!
//! The part is [`PartModel::to_flat`]; `alone` and `steady` are 0 or 1;
//! `F` is the sum of the forces [`evaluate_part`] gives and `M` their
//! moment about the part's origin (so a port may split its torques into
//! forces as it likes); every number is in Rust's shortest round-trip form
//! (`{:?}`). A port agrees when each component of `F` and `M` is within
//! 1e-9 of the case's, relative to the component, with a floor of
//! `1e-9·|F|` (and `1e-9·|M|`), and the stall after is the same number.
//!
//! The parts are made here by hand (a body, the same with a base, a fin, a
//! canopy), so that a change to the build does not change the cases: they
//! are inputs, not anything a test asserts.

use crate::build::{build, AeroPart, VesselShape, WingPlanform};
use crate::curve::MachCurve;
use crate::eval::{evaluate_part, Air, AppliedForce, PartFlow, WingState};
use crate::flow::smoothstep;
use crate::frame::{add, cross, Pose, V3};
use crate::model::{BodyCoeffs, Canopy, PartModel, WingCoeffs};
use std::fmt::Write;

/// One case: a part, its air and flow, and the stall it starts with.
#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub part: PartModel,
    pub air: Air,
    pub flow: PartFlow,
    pub reynolds_length_m: f64,
    pub stall_before: f64,
    pub steady: bool,
}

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

/// Every case, in a fixed order.
pub fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    let mut push =
        |name: String, part: &PartModel, air: Air, flow: PartFlow, stall: f64, steady: bool| {
            // The rule of `evaluate_part`: alone, the alone coefficients'
            // length; in its vessel, the model's, which every shaped part's
            // body carries (each case's part is the whole of its vessel).
            let reynolds_length_m = if flow.alone {
                part.alone.reference_length_m
            } else {
                part.body.reference_length_m
            };
            out.push(Case {
                name,
                part: part.clone(),
                air,
                flow,
                reynolds_length_m,
                stall_before: stall,
                steady,
            });
        };
    let a = SEA_LEVEL.speed_of_sound_m_s;
    let machs = [0.3, 0.95, 1.0, 1.05, 2.0, 8.0, 30.0];
    let turning = [0.05, -0.3, 0.2];

    let cyl = cylinder(false);
    for m in machs {
        let flow = PartFlow {
            angular_velocity: turning,
            ..still(velocity(m * a, 5.0, 0.0))
        };
        push(
            format!("cylinder-mach-{m}"),
            &cyl,
            SEA_LEVEL,
            flow,
            0.0,
            true,
        );
    }
    for m in [0.3, 2.0] {
        push(
            format!("cylinder-alpha-45-mach-{m}"),
            &cyl,
            SEA_LEVEL,
            still(velocity(m * a, 45.0, 0.0)),
            0.0,
            true,
        );
    }
    for alpha in [0.0, 90.0, 180.0] {
        push(
            format!("cylinder-alpha-{alpha}"),
            &cyl,
            SEA_LEVEL,
            still(velocity(0.5 * a, alpha, 0.0)),
            0.0,
            true,
        );
    }
    for beta in [-90.0, 90.0] {
        push(
            format!("cylinder-beta-{beta}"),
            &cyl,
            SEA_LEVEL,
            still(velocity(0.5 * a, 0.0, beta)),
            0.0,
            true,
        );
    }
    let rolling = PartFlow {
        angular_velocity: [0.0, 2.0, 0.0],
        ..still(velocity(0.4 * a, 2.0, 0.0))
    };
    push(
        "cylinder-rolling".into(),
        &cyl,
        SEA_LEVEL,
        rolling,
        0.0,
        true,
    );
    let alone = PartFlow {
        alone: true,
        ..still(velocity(0.6 * a, 10.0, 3.0))
    };
    push("cylinder-alone".into(), &cyl, SEA_LEVEL, alone, 0.0, true);
    let thin = Air {
        density_kg_m3: 1e-6,
        speed_of_sound_m_s: 290.0,
        temperature_k: 210.0,
        adiabatic_index: 1.4,
    };
    push(
        "cylinder-rarefied".into(),
        &cyl,
        thin,
        still(velocity(8.0 * 290.0, 3.0, 0.0)),
        0.0,
        true,
    );

    let based = cylinder(true);
    for m in [0.3, 0.95, 2.0] {
        for exhaust in [0.0, 1.0] {
            let flow = PartFlow {
                exhaust,
                ..still(velocity(m * a, 4.0, 0.0))
            };
            push(
                format!("base-mach-{m}-exhaust-{exhaust}"),
                &based,
                SEA_LEVEL,
                flow,
                0.0,
                true,
            );
        }
    }

    let flat = flat_body();
    for (alpha, beta) in [(20.0, 0.0), (0.0, 20.0), (15.0, 15.0)] {
        push(
            format!("flat-alpha-{alpha}-beta-{beta}"),
            &flat,
            SEA_LEVEL,
            still(velocity(0.5 * a, alpha, beta)),
            0.0,
            true,
        );
    }

    let fin = fin();
    for k in -1..=10 {
        let alpha = 10.0 * k as f64;
        push(
            format!("fin-alpha-{alpha}"),
            &fin,
            SEA_LEVEL,
            still(velocity(0.3 * a, alpha, 0.0)),
            0.0,
            true,
        );
    }
    for m in machs {
        for alpha in [4.0, 30.0] {
            push(
                format!("fin-mach-{m}-alpha-{alpha}"),
                &fin,
                SEA_LEVEL,
                still(velocity(m * a, alpha, 0.0)),
                0.0,
                true,
            );
        }
    }
    let spinning = PartFlow {
        angular_velocity: [1.5, 0.0, -0.8],
        ..still(velocity(0.5 * a, 6.0, 4.0))
    };
    push("fin-turning".into(), &fin, SEA_LEVEL, spinning, 0.0, true);
    // A stalled fin coming back: its stall angle at Mach 0.3, then 1° and
    // 2.4° below it, and past it, with history.
    let stall_deg = fin
        .wing
        .as_ref()
        .map_or(0.0, |w| w.stall_angle_rad.at(0.3).to_degrees());
    for (name, below, before) in [
        ("fin-stalled-past", -3.0, 0.2),
        ("fin-stalled-at", 0.0, 1.0),
        ("fin-stalled-1-below", 1.0, 1.0),
        ("fin-stalled-2.4-below", 2.4, 1.0),
        ("fin-stalling-from-clean", -2.0, 0.0),
    ] {
        let flow = still(velocity(0.3 * a, stall_deg - below, 0.0));
        push(name.into(), &fin, SEA_LEVEL, flow, before, false);
    }

    let chute = canopy_part();
    for (m, share) in [(0.1, 1.0), (0.3, 0.5), (0.3, 0.0)] {
        let flow = PartFlow {
            chute: share,
            ..still([3.0, -m * a, 1.0])
        };
        push(
            format!("canopy-mach-{m}-share-{share}"),
            &chute,
            SEA_LEVEL,
            flow,
            0.0,
            true,
        );
    }

    let vacuum = Air {
        density_kg_m3: 0.0,
        speed_of_sound_m_s: 0.0,
        temperature_k: 0.0,
        adiabatic_index: 1.4,
    };
    push(
        "still-air".into(),
        &cyl,
        SEA_LEVEL,
        still([0.0; 3]),
        0.0,
        true,
    );
    push(
        "vacuum".into(),
        &cyl,
        vacuum,
        still(velocity(2000.0, 5.0, 0.0)),
        0.0,
        true,
    );
    push(
        "vacuum-fin-stalled".into(),
        &fin,
        vacuum,
        still(velocity(2000.0, 50.0, 0.0)),
        1.0,
        false,
    );
    // Air from a table nobody validated (the client's is not): no density
    // and a temperature that is not a number. No force, the stall reset.
    let unvalidated = Air {
        density_kg_m3: 0.0,
        speed_of_sound_m_s: 0.0,
        temperature_k: f64::NAN,
        adiabatic_index: 1.4,
    };
    push(
        "unvalidated-air-fin-stalled".into(),
        &fin,
        unvalidated,
        still(velocity(200.0, 30.0, 0.0)),
        1.0,
        false,
    );
    out
}

/// The forces' sum and their moment about the part's origin.
pub fn resultant(forces: &[AppliedForce]) -> (V3, V3) {
    let (mut force, mut moment) = ([0.0; 3], [0.0; 3]);
    for a in forces {
        force = add(force, a.force);
        moment = add(moment, cross(a.point, a.force));
    }
    (force, moment)
}

/// The first line of [`write`]'s file: the kind a checker recognises it
/// by.
pub const HEADER: &str = "# nova evaluator cases v1";

/// Every case with the forces the evaluator gives, in the file's format,
/// after [`HEADER`].
pub fn write() -> String {
    let mut s = String::new();
    s.push_str(HEADER);
    s.push_str(": written by nova_aero::cases::write\n");
    for c in cases() {
        let mut state = WingState {
            stall: c.stall_before,
        };
        let forces = evaluate_part(
            &c.part,
            &c.air,
            &c.flow,
            c.reynolds_length_m,
            &mut state,
            c.steady,
        );
        let flag = |b: bool| if b { 1.0f64 } else { 0.0 };
        let mut line = format!("case {}", c.name);
        let nums = |line: &mut String, xs: &[f64]| {
            for x in xs {
                // Writing to a String cannot fail.
                let _ = write!(line, " {x:?}");
            }
        };
        nums(&mut line, &c.part.to_flat());
        line.push_str(" |");
        let air = c.air;
        nums(
            &mut line,
            &[
                air.density_kg_m3,
                air.speed_of_sound_m_s,
                air.temperature_k,
                air.adiabatic_index,
            ],
        );
        line.push_str(" |");
        let f = c.flow;
        nums(&mut line, &f.velocity);
        nums(&mut line, &f.angular_velocity);
        nums(
            &mut line,
            &[
                f.exhaust,
                f.chute,
                flag(f.alone),
                c.reynolds_length_m,
                c.stall_before,
                flag(c.steady),
            ],
        );
        line.push_str(" |");
        let (force, moment) = resultant(&forces);
        nums(&mut line, &force);
        nums(&mut line, &moment);
        nums(&mut line, &[state.stall]);
        s.push_str(&line);
        s.push('\n');
    }
    s
}
