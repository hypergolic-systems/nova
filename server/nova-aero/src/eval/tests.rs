//! The evaluator's tests (in a file of their own, so that the evaluator's
//! source, which `the_evaluator_uses_only_std` reads, holds only what C#
//! mirrors).

use super::*;
use crate::cases::{canopy_part, cases, cylinder, fin, still, velocity, wing_part, SEA_LEVEL};
use crate::geometry::Pose;

/// What is swept, about which angle, and the force at an angle.
type Sweep<'a> = (&'a str, f64, &'a dyn Fn(f64) -> V3);

fn total(forces: &[AppliedForce]) -> V3 {
    let mut f = [0.0; 3];
    for a in forces {
        f = add(f, a.force);
    }
    f
}

fn moment(forces: &[AppliedForce], about: V3) -> V3 {
    let mut m = [0.0; 3];
    for a in forces {
        m = add(m, cross(sub(a.point, about), a.force));
    }
    m
}

fn finite(forces: &[AppliedForce]) -> bool {
    forces
        .iter()
        .all(|a| a.point.iter().chain(&a.force).all(|x| x.is_finite()))
}

fn eval(part: &PartModel, air: &Air, flow: &PartFlow) -> Vec<AppliedForce> {
    let mut state = WingState::default();
    evaluate_part(part, air, flow, 10.0, &mut state, true)
}

/// A wing's lift coefficient: its force across the flow over `q·S`.
fn lift_coefficient(part: &PartModel, air: &Air, v: V3) -> f64 {
    let f = total(&eval(part, air, &still(v)));
    let w = part.wing.as_ref().expect("a wing");
    let vhat = scale(v, 1.0 / norm(v));
    let lift = sub(f, scale(vhat, dot(f, vhat)));
    let q = 0.5 * air.density_kg_m3 * dot(v, v);
    // Positive along the panel's normal side of the flow.
    norm(lift) * dot(lift, w.normal).signum() / (q * w.area_m2)
}

/// AERO-10: lift is proportional to dynamic pressure at the same Mach
/// and Reynolds numbers (a wing of 10 m² at 4°: twice the lift at
/// 10 kPa as at 5 kPa).
#[test]
fn lift_is_proportional_to_dynamic_pressure() {
    let wing = wing_part(1, 4.0, 3.0, 2.0, 0.0);
    assert!((wing.wing.as_ref().unwrap().area_m2 - 10.0).abs() < 1e-12);
    let v = velocity(150.0, 4.0, 0.0);
    let speed2 = dot(v, v);
    let air_at = |q: f64, temperature_k: f64| Air {
        density_kg_m3: 2.0 * q / speed2,
        speed_of_sound_m_s: 300.0,
        temperature_k,
        adiabatic_index: 1.4,
    };
    // The same Reynolds number at twice the density: twice the
    // viscosity at the reference temperature.
    let mach = 150.0 / 300.0;
    let mu = |t: f64| viscosity_pa_s(reference_temperature_k(t, mach, 1.4));
    let want = 2.0 * mu(250.0);
    let (mut lo, mut hi) = (250.0, 5000.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mu(mid) < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let (low, high) = (air_at(5e3, 250.0), air_at(1e4, lo));
    let re = |a: &Air| {
        a.density_kg_m3 * 150.0
            / viscosity_pa_s(reference_temperature_k(a.temperature_k, mach, 1.4))
    };
    assert!((re(&high) / re(&low) - 1.0).abs() < 1e-12);
    let lift = |air: &Air| {
        let f = total(&eval(&wing, air, &still(v)));
        let vhat = scale(v, 1.0 / norm(v));
        norm(sub(f, scale(vhat, dot(f, vhat))))
    };
    let (l1, l2) = (lift(&low), lift(&high));
    assert!(l1 > 0.0);
    assert!((l2 / l1 - 2.0).abs() < 1e-12, "{l1} {l2}");
}

/// Review Focus 2, Decision 5: still air, vacuum and air at absolute
/// zero give exactly no force, never NaN, and a wing's stall is reset;
/// flows and coefficients that are not numbers give no NaN.
#[test]
fn still_air_and_vacuum_give_zero_force_and_no_nan() {
    let parts = [cylinder(true), fin(), canopy_part()];
    let moving = PartFlow {
        chute: 1.0,
        angular_velocity: [0.1, 0.2, 0.3],
        ..still(velocity(200.0, 10.0, 5.0))
    };
    let airs = [
        Air {
            density_kg_m3: 0.0,
            ..SEA_LEVEL
        },
        Air {
            density_kg_m3: 0.0,
            temperature_k: 0.0,
            speed_of_sound_m_s: 0.0,
            ..SEA_LEVEL
        },
        Air {
            temperature_k: 0.0,
            ..SEA_LEVEL
        },
        Air {
            density_kg_m3: -1.0,
            ..SEA_LEVEL
        },
        Air {
            density_kg_m3: f64::NAN,
            ..SEA_LEVEL
        },
        Air {
            speed_of_sound_m_s: 0.0,
            ..SEA_LEVEL
        },
        Air {
            adiabatic_index: 1.0,
            ..SEA_LEVEL
        },
    ];
    for part in &parts {
        // A wing's stall is reset; any other part's state is not its.
        let reset = |state: &WingState| part.wing.is_none() || state.stall == 0.0;
        for air in &airs {
            let mut state = WingState { stall: 0.7 };
            let f = evaluate_part(part, air, &moving, 10.0, &mut state, false);
            assert!(f.is_empty(), "{air:?}: {f:?}");
            assert!(reset(&state));
        }
        // Still air, and a flow slower than 0.1 m/s.
        for v in [[0.0; 3], [0.05, 0.0, 0.0]] {
            let mut state = WingState { stall: 0.7 };
            let f = evaluate_part(part, &SEA_LEVEL, &still(v), 10.0, &mut state, false);
            assert!(f.is_empty(), "{v:?}: {f:?}");
            assert!(reset(&state));
        }
        // Flows that are not numbers.
        for (v, w) in [
            ([f64::NAN, 0.0, 100.0], [0.0; 3]),
            ([0.0, 100.0, 0.0], [f64::INFINITY, 0.0, 0.0]),
            ([f64::INFINITY, 0.0, 0.0], [0.0; 3]),
        ] {
            let flow = PartFlow {
                angular_velocity: w,
                ..still(v)
            };
            let mut state = WingState { stall: f64::NAN };
            let f = evaluate_part(part, &SEA_LEVEL, &flow, 10.0, &mut state, false);
            assert!(finite(&f), "{f:?}");
            assert!(state.stall.is_finite());
        }
    }
    // Coefficients that are not numbers: no NaN, the good terms kept.
    let mut bad = cylinder(true);
    bad.body.skin_m2.0[3] = f64::NAN;
    bad.body.crossflow_m2 = f64::INFINITY;
    bad.body.flatness = 0.0;
    let f = eval(&bad, &SEA_LEVEL, &still(velocity(150.0, 10.0, 0.0)));
    assert!(finite(&f) && !f.is_empty(), "{f:?}");
    let mut bad = fin();
    let w = bad.wing.as_mut().unwrap();
    w.lift_slope_per_rad.0[2] = f64::NAN;
    w.normal = [f64::NAN; 3];
    let mut state = WingState::default();
    let f = evaluate_part(
        &bad,
        &SEA_LEVEL,
        &still(velocity(150.0, 10.0, 0.0)),
        1.0,
        &mut state,
        false,
    );
    assert!(finite(&f), "{f:?}");
    assert!(state.stall.is_finite());
    // A reference length of 0 (a part with no body) is no NaN either.
    let f = evaluate_part(
        &cylinder(false),
        &SEA_LEVEL,
        &still(velocity(150.0, 10.0, 0.0)),
        0.0,
        &mut state,
        true,
    );
    assert!(finite(&f) && !f.is_empty());
}

/// Review Focus 3, Decision 0: forces are finite and continuous through
/// α 0°, 90° and 180° and β ±90°: stepping 0.01° across each, no step
/// changes the force by more than 1 % of its magnitude 1° away.
#[test]
fn forces_are_continuous_through_alpha_0_90_180() {
    let a = SEA_LEVEL.speed_of_sound_m_s;
    let turning = PartFlow {
        angular_velocity: [0.02, 0.1, -0.05],
        ..still([0.0; 3])
    };
    for part in [cylinder(true), crate::cases::flat_body(), fin()] {
        for mach in [0.3, 1.0, 2.5] {
            let force = |alpha: f64, beta: f64| {
                let flow = PartFlow {
                    velocity: velocity(mach * a, alpha, beta),
                    ..turning
                };
                let f = eval(&part, &SEA_LEVEL, &flow);
                assert!(finite(&f), "{alpha} {beta}: {f:?}");
                total(&f)
            };
            let sweeps: [Sweep; 5] = [
                ("alpha", 0.0, &|x| force(x, 0.0)),
                ("alpha", 90.0, &|x| force(x, 0.0)),
                ("alpha", 180.0, &|x| force(x, 0.0)),
                ("beta", 90.0, &|x| force(0.0, x)),
                ("beta", -90.0, &|x| force(0.0, x)),
            ];
            for (what, at, f) in sweeps {
                let reference = norm(f(at - 1.0)).max(norm(f(at + 1.0)));
                assert!(reference > 0.0);
                let mut last = f(at - 0.2);
                for k in -19..=20 {
                    let x = at + 0.01 * k as f64;
                    let now = f(x);
                    let jump = norm(sub(now, last));
                    assert!(
                        jump <= 0.01 * reference,
                        "part {} Mach {mach} {what} {x}: jump {jump} of {reference}",
                        part.id
                    );
                    last = now;
                }
            }
        }
    }
}

/// Decision 0: force coefficients are continuous across Mach 1: Mach
/// stepped by 0.001 from 0.95 to 1.05 (the speed of sound varied, so
/// the dynamic pressure stays), each step changes the force by less
/// than 1 %.
#[test]
fn coefficients_are_continuous_across_mach_1() {
    for part in [cylinder(true), fin(), canopy_part()] {
        for alpha in [5.0, 30.0] {
            let v = velocity(300.0, alpha, 2.0);
            let flow = PartFlow {
                chute: 1.0,
                ..still(v)
            };
            let force = |mach: f64| {
                let air = Air {
                    speed_of_sound_m_s: 300.0 / mach,
                    ..SEA_LEVEL
                };
                total(&eval(&part, &air, &flow))
            };
            let mut last = force(0.95);
            for k in 1..=100 {
                let m = 0.95 + 0.001 * k as f64;
                let now = force(m);
                let change = norm(sub(now, last)) / norm(last);
                assert!(
                    change < 0.01,
                    "part {} α {alpha} Mach {m}: {change}",
                    part.id
                );
                last = now;
            }
        }
    }
}

/// AERO-10: a fin's supersonic lift falls beyond Mach 1.4 (its lift
/// coefficient at 4° is lower at Mach 2 than at 1.4), and the
/// diamond's pressure difference is 0 with no angle of attack.
#[test]
fn supersonic_wing_lift_falls_beyond_mach_1_4() {
    let fin = fin();
    let cl = |mach: f64| {
        let air = Air {
            speed_of_sound_m_s: 300.0,
            ..SEA_LEVEL
        };
        lift_coefficient(&fin, &air, velocity(mach * 300.0, 4.0, 0.0))
    };
    assert!(cl(1.4) > 0.0);
    assert!(cl(2.0) < cl(1.4), "{} {}", cl(2.0), cl(1.4));
    assert!(cl(4.0) < cl(2.0));
    for m in [1.2, 1.5, 2.0, 5.0, 30.0] {
        assert_eq!(diamond_pressure_difference(m, 0.0, 1.4), 0.0);
        assert!(diamond_pressure_difference(m, 0.05, 1.4) > 0.0);
    }
}

/// Study §5.B.4: the shock-expansion on the diamond is finite at every
/// Mach from 1.2 to 30 and every angle of attack, for any gas, and the
/// same either side of the chord.
#[test]
fn the_shock_expansion_never_gives_nan() {
    let mut machs = Vec::new();
    let mut m = 1.2;
    while m <= 30.0 {
        machs.push(m);
        m += if m < 3.0 { 0.05 } else { 0.5 };
    }
    for gamma in [1.1, 1.2, 1.3, 1.4, 1.67] {
        for &m in &machs {
            for d in -90..=90 {
                let alpha = (d as f64).to_radians();
                let p = diamond_pressure_difference(m, alpha, gamma);
                assert!(p.is_finite(), "M {m} α {d} γ {gamma}: {p}");
                assert_eq!(p, diamond_pressure_difference(m, -alpha, gamma));
            }
            // The upper face's turn changes from a shock to an
            // expansion at the diamond's half-angle.
            let at = diamond_pressure_difference(m, 0.05, gamma);
            let below = diamond_pressure_difference(m, 0.05 - 1e-9, gamma);
            let above = diamond_pressure_difference(m, 0.05 + 1e-9, gamma);
            let near = 1e-6 * at.abs().max(1.0);
            assert!(at.is_finite() && (below - at).abs() < near && (above - at).abs() < near);
        }
    }
}

/// AERO-11 (study §5.C.2): with history, the lift is continuous as a
/// rising angle of attack passes the stall angle; falling again the
/// wing stays stalled 1° below it and has recovered 2.4° below it.
#[test]
fn stall_is_continuous_on_entry_and_recovers_only_below_by_a_margin() {
    let fin = fin();
    let air = Air {
        speed_of_sound_m_s: 300.0,
        ..SEA_LEVEL
    };
    let mach = 0.3;
    let stall_deg = fin
        .wing
        .as_ref()
        .unwrap()
        .stall_angle_rad
        .at(mach)
        .to_degrees();
    let step = |state: &mut WingState, alpha: f64| -> f64 {
        let v = velocity(mach * 300.0, alpha, 0.0);
        let f = total(&evaluate_part(&fin, &air, &still(v), 1.0, state, false));
        let vhat = scale(v, 1.0 / norm(v));
        norm(sub(f, scale(vhat, dot(f, vhat))))
    };
    let mut state = WingState::default();
    let mut lifts = Vec::new();
    let mut alpha = stall_deg - 0.5;
    while alpha < stall_deg + 0.5 {
        lifts.push(step(&mut state, alpha));
        alpha += 0.001;
    }
    let max = lifts.iter().copied().fold(0.0, f64::max);
    for w in lifts.windows(2) {
        assert!((w[1] - w[0]).abs() <= 1e-3 * max, "{} {}", w[0], w[1]);
    }
    assert!(state.stall > 0.0);
    // Deep into the stall, then back down.
    let mut alpha = stall_deg + 0.5;
    while alpha < stall_deg + 8.0 {
        step(&mut state, alpha);
        alpha += 0.25;
    }
    assert_eq!(state.stall, 1.0);
    let mut alpha = stall_deg + 8.0;
    while alpha > stall_deg - 1.0 {
        step(&mut state, alpha);
        alpha -= 0.25;
    }
    step(&mut state, stall_deg - 1.0);
    assert!(state.stall > 0.4, "{}", state.stall);
    let stalled = step(&mut state, stall_deg - 2.4);
    assert_eq!(state.stall, 0.0);
    let clean = step(&mut WingState::default(), stall_deg - 2.4);
    assert_eq!(stalled, clean);
    // With no history (steady), below the stall angle is clean.
    let mut s = WingState { stall: 1.0 };
    let v = velocity(mach * 300.0, stall_deg - 1.0, 0.0);
    evaluate_part(&fin, &air, &still(v), 1.0, &mut s, true);
    assert_eq!(s.stall, 0.0);
}

/// A cylinder with four fins at 90° about its axis, as a model.
fn finned() -> Model {
    let body = cylinder(false);
    let mut parts = vec![body];
    let mut poses = vec![Pose::IDENTITY];
    for k in 0..4 {
        let theta = k as f64 * std::f64::consts::FRAC_PI_2;
        let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
        let r = Pose {
            position: [0.0; 3],
            rotation,
        };
        let mut f = fin();
        f.id = 10 + k;
        parts.push(f);
        poses.push(Pose {
            position: r.rotate([-0.6, -4.0, 0.0]),
            rotation,
        });
    }
    Model {
        reference_length_m: 10.0,
        axis: [0.0, 1.0, 0.0],
        nose_m: 5.0,
        span_m: 0.0,
        parts,
        poses,
        area: Vec::new(),
        unshaped: Vec::new(),
    }
}

/// A rigid vessel's force and moment about `com`.
fn vessel_forces(model: &Model, v: V3, w: V3, com: V3) -> (V3, V3) {
    let mut states = BTreeMap::new();
    evaluate(
        model,
        &SEA_LEVEL,
        v,
        w,
        com,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &mut states,
        true,
    )
}

/// A vessel symmetric about its pitch plane makes no side force and no
/// rolling moment at zero sideslip, at any angle of attack.
#[test]
fn a_symmetric_vessel_makes_no_side_force_or_roll_at_zero_sideslip() {
    let model = finned();
    for mach in [0.3, 0.9, 1.5, 3.0] {
        for d in 0..=12 {
            let alpha = 5.0 * d as f64;
            let v = velocity(mach * SEA_LEVEL.speed_of_sound_m_s, alpha, 0.0);
            let (f, m) = vessel_forces(&model, v, [0.0; 3], [0.0, -1.0, 0.0]);
            let size = norm(f);
            assert!(size > 0.0);
            assert!(f[0].abs() < 1e-9 * size, "Mach {mach} α {alpha}: {f:?}");
            assert!(m[1].abs() < 1e-9 * size, "Mach {mach} α {alpha}: {m:?}");
        }
    }
}

/// AERO-7: a firing engine takes off its part's base drag and nothing
/// else: the difference is the base term, `q·base(M)·cos²α`.
#[test]
fn a_firing_engine_halves_nothing_but_lowers_base_drag() {
    let part = cylinder(true);
    for mach in [0.5, 0.95, 2.0] {
        let v = [0.0, mach * SEA_LEVEL.speed_of_sound_m_s, 0.0];
        let with = |exhaust: f64| {
            total(&eval(
                &part,
                &SEA_LEVEL,
                &PartFlow {
                    exhaust,
                    ..still(v)
                },
            ))
        };
        let (cold, firing) = (with(0.0), with(1.0));
        assert!(norm(firing) < norm(cold));
        let q = 0.5 * SEA_LEVEL.density_kg_m3 * dot(v, v);
        let base = q * part.body.base_m2.at(mach);
        assert!(base > 0.0);
        assert!(((firing[1] - cold[1]) / base - 1.0).abs() < 1e-12);
        assert_eq!(firing[0], cold[0]);
        assert_eq!(firing[2], cold[2]);
        // Half the exhaust, half the base drag off.
        let half = with(0.5);
        assert!(((half[1] - cold[1]) / base - 0.5).abs() < 1e-12);
    }
}

/// AERO-16: a canopy's drag is `q·Cd·area·share` against the flow, at
/// its point.
#[test]
fn canopy_drag_is_q_times_area_times_cd_times_share() {
    let part = canopy_part();
    let c = part.canopy.clone().unwrap();
    let v = [3.0, -60.0, 1.0];
    let w = [0.1, 0.0, -0.2];
    for share in [0.0, 0.25, 1.0] {
        let flow = PartFlow {
            chute: share,
            angular_velocity: w,
            ..still(v)
        };
        let f = eval(&part, &SEA_LEVEL, &flow);
        if share == 0.0 {
            assert!(f.is_empty());
            continue;
        }
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].point, c.point);
        let local = add(v, cross(w, c.point));
        let speed = norm(local);
        let q = 0.5 * SEA_LEVEL.density_kg_m3 * speed * speed;
        let want = scale(local, -q * c.drag_coefficient * c.area_m2 * share / speed);
        for k in 0..3 {
            assert!(
                (f[0].force[k] - want[k]).abs() <= 1e-12 * norm(want),
                "{f:?} {want:?}"
            );
        }
    }
}

/// The wing's profile skin factor is the build's (study §5.D.1).
#[test]
fn the_profile_skin_factor_is_the_wing_s() {
    assert_eq!(PROFILE_SKIN_FACTOR, crate::wing::PROFILE_SKIN_FACTOR);
}

/// Decision 11: a part flown alone uses its `alone` coefficients.
#[test]
fn a_part_flown_alone_uses_its_alone_coefficients() {
    let part = cylinder(true);
    let mut as_alone = part.clone();
    as_alone.body = part.alone.clone();
    let flow = PartFlow {
        angular_velocity: [0.1, -0.2, 0.3],
        exhaust: 0.3,
        ..still(velocity(250.0, 12.0, -4.0))
    };
    let alone = eval(
        &part,
        &SEA_LEVEL,
        &PartFlow {
            alone: true,
            ..flow
        },
    );
    assert_eq!(alone, eval(&as_alone, &SEA_LEVEL, &flow));
    assert_ne!(alone, eval(&part, &SEA_LEVEL, &flow));
}

/// Audit rows 13, 14: rotation is damped, never driven: each body
/// term's velocity is `v + ω × p`, and the pitch, yaw and roll damping
/// oppose the rate.
#[test]
fn damping_opposes_rotation() {
    let part = cylinder(false);
    for w in [
        [0.0, 3.0, 0.0],
        [0.0, -3.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
    ] {
        for alpha in [0.5, 10.0] {
            let v = velocity(200.0, alpha, 0.0);
            let turning = eval(
                &part,
                &SEA_LEVEL,
                &PartFlow {
                    angular_velocity: w,
                    ..still(v)
                },
            );
            let at_rest = eval(&part, &SEA_LEVEL, &still(v));
            let damping = sub(moment(&turning, [0.0; 3]), moment(&at_rest, [0.0; 3]));
            assert!(dot(damping, w) < 0.0, "ω {w:?} α {alpha}: {damping:?}");
        }
    }
}

/// The rigid vessel's total is the sum of its parts', each evaluated in
/// its own axes with the velocity of its own origin, turned back into
/// the vessel's axes; the moment is about `com`.
#[test]
fn evaluate_is_the_sum_of_the_parts_in_the_vessel_frame() {
    let model = finned();
    let (v, w, com) = (
        velocity(220.0, 7.0, 3.0),
        [0.05, 0.3, -0.1],
        [0.1, -1.0, 0.0],
    );
    let (f, m) = vessel_forces(&model, v, w, com);
    let (mut want_f, mut want_m) = ([0.0; 3], [0.0; 3]);
    for (part, pose) in model.parts.iter().zip(&model.poses) {
        let inv = pose.inverse();
        let origin_v = add(v, cross(w, sub(pose.position, com)));
        let flow = PartFlow {
            angular_velocity: inv.rotate(w),
            ..still(inv.rotate(origin_v))
        };
        for a in eval(part, &SEA_LEVEL, &flow) {
            let (p, force) = (pose.apply(a.point), pose.rotate(a.force));
            want_f = add(want_f, force);
            want_m = add(want_m, cross(sub(p, com), force));
        }
    }
    for k in 0..3 {
        assert!((f[k] - want_f[k]).abs() < 1e-9 * norm(want_f));
        assert!((m[k] - want_m[k]).abs() < 1e-9 * norm(want_f));
    }
    // Turning the whole vessel turns its force.
    let quarter = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, (0.25f64).sin(), (0.25f64).cos()],
    };
    let mut turned = model.clone();
    for p in turned.poses.iter_mut() {
        *p = quarter.then(p);
    }
    let (g, _) = vessel_forces(
        &turned,
        quarter.rotate(v),
        quarter.rotate(w),
        quarter.apply(com),
    );
    let want = quarter.rotate(f);
    for k in 0..3 {
        assert!((g[k] - want[k]).abs() < 1e-9 * norm(f), "{g:?} {want:?}");
    }
}

/// Decision 15: every case's part goes to the flat form and back
/// unchanged; a flat form of the wrong length or with a flag that is
/// not 0 or 1 is refused.
#[test]
fn flat_round_trips() {
    for c in cases() {
        let flat = c.part.to_flat();
        assert_eq!(
            PartModel::from_flat(&flat).as_ref(),
            Some(&c.part),
            "{}",
            c.name
        );
        assert_eq!(PartModel::from_flat(&flat[..flat.len() - 1]), None);
        let mut longer = flat.clone();
        longer.push(0.0);
        assert_eq!(PartModel::from_flat(&longer), None);
        let mut bad = flat.clone();
        *bad.last_mut().unwrap() = 0.5;
        assert_eq!(PartModel::from_flat(&bad), None);
        let mut bad = flat.clone();
        bad[0] = -1.0;
        assert_eq!(PartModel::from_flat(&bad), None);
    }
    assert_eq!(PartModel::from_flat(&[]), None);
    // A number that is not finite is refused.
    let flat = cylinder(true).to_flat();
    for k in [1, 40, flat.len() - 3] {
        for x in [f64::NAN, f64::INFINITY] {
            let mut bad = flat.clone();
            bad[k] = x;
            assert_eq!(PartModel::from_flat(&bad), None);
        }
    }
}

/// Decision 1: the evaluator's side (`eval`, `flow`, `curve`, `model`,
/// `frame`) names no crate but `std` and `core`, and no module of this
/// crate but those five: no `use`, `extern` or path of another.
#[test]
fn the_evaluator_uses_only_std() {
    let sources = [
        ("eval.rs", include_str!("../eval.rs")),
        ("flow.rs", include_str!("../flow.rs")),
        ("curve.rs", include_str!("../curve.rs")),
        ("model.rs", include_str!("../model.rs")),
        ("frame.rs", include_str!("../frame.rs")),
    ];
    for (file, text) in sources {
        let found = foreign(text);
        assert!(found.is_empty(), "{file}: {found:?}");
    }
    // The check itself finds a crate's path, `use` or `extern`.
    let crate_use = ["use nalgebra", "Schur;"].join("::");
    let crate_path = ["let x = parry3d_f64", "query", "details();"].join("::");
    let external = ["extern", "crate", "foo;"].join(" ");
    let build_side = ["use crate", "voxel", "Grid;"].join("::");
    let build_braced = ["use crate", "{curve", "MachCurve, wing", "wing_coeffs};"].join("::");
    for bad in [crate_use, crate_path, external, build_side, build_braced] {
        assert!(!foreign(&bad).is_empty(), "{bad}");
    }
    let fine = [
        "use std",
        "f64",
        "consts",
        "PI; let c = MachCurve",
        "zero();",
    ]
    .join("::");
    assert!(foreign(&fine).is_empty());
}

/// The lines of `text` (not comments) that reach outside the evaluator:
/// an `extern crate`, or a path whose first segment is not `std`, `core`,
/// `super`, `self`, a primitive, a type (capitalised) or one of the
/// evaluator's modules (`curve`, `flow`, `frame`, `model`, `eval`), or
/// whose first segment is `crate` and whose second is not one of those.
fn foreign(text: &str) -> Vec<String> {
    let allowed = [
        "std", "core", "super", "self", "clippy", "f64", "f32", "u8", "u16", "u32", "u64", "usize",
        "i8", "i16", "i32", "i64", "isize", "bool", "char", "str",
    ];
    let evaluator = ["curve", "flow", "frame", "model", "eval"];
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let external = ["extern", "crate"].join(" ");
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        let code = code.split("//").next().unwrap_or("");
        if code.contains(&external) {
            found.push(format!("{}: {line}", n + 1));
        }
        let bytes = code.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if !(bytes[i] == b':' && bytes[i + 1] == b':') {
                i += 1;
                continue;
            }
            // The segment before `::`, if it begins a path.
            let end = i;
            let mut start = end;
            while start > 0 && is_ident(bytes[start - 1]) {
                start -= 1;
            }
            i += 2;
            let rooted = start == 0 || bytes[start - 1] != b':';
            let root = &code[start..end];
            if !rooted || root.is_empty() {
                continue;
            }
            let capitalised = root.as_bytes()[0].is_ascii_uppercase();
            let ok = if root == "crate" {
                // The module after `crate::`, or each in `crate::{a, b}`.
                let rest = &code[i..];
                let names: Vec<&str> = if let Some(inner) = rest.strip_prefix('{') {
                    let inner = inner.split('}').next().unwrap_or("");
                    inner
                        .split(',')
                        .map(|s| s.trim().split("::").next().unwrap_or(""))
                        .collect()
                } else {
                    let len = rest.bytes().take_while(|b| is_ident(*b)).count();
                    vec![&rest[..len]]
                };
                names.iter().all(|m| m.is_empty() || evaluator.contains(m))
            } else {
                capitalised || allowed.contains(&root) || evaluator.contains(&root)
            };
            if !ok {
                found.push(format!("{}: `{root}` in {line}", n + 1));
            }
        }
    }
    found
}

/// AERO-16 on a vessel, worked by hand: a canopy part at a pose away from
/// the root, its drag `q·Cd·A·share` against the flow at its point, and
/// the moment about the centre of mass `M = r × F` written out.
#[test]
fn a_canopy_off_the_axis_gives_its_moment_about_the_centre_of_mass() {
    // A quarter turn about Z: the canopy's point (0, 1, 0) lies at
    // (2, 0, 1) + (−1, 0, 0) = (1, 0, 1) in the vessel.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let pose = Pose {
        position: [2.0, 0.0, 1.0],
        rotation: [0.0, 0.0, h, h],
    };
    let model = Model {
        reference_length_m: 3.0,
        axis: [0.0, 1.0, 0.0],
        nose_m: 0.0,
        span_m: 0.0,
        parts: vec![canopy_part()],
        poses: vec![pose],
        area: Vec::new(),
        unshaped: Vec::new(),
    };
    let chutes = BTreeMap::from([(5, 0.5)]);
    let (f, m) = evaluate(
        &model,
        &SEA_LEVEL,
        [0.0, -50.0, 0.0],
        [0.0; 3],
        [0.0; 3],
        &BTreeMap::new(),
        &chutes,
        &mut BTreeMap::new(),
        true,
    );
    // q = ½·1.225·50², Cd 0.8, A 20 m², share 0.5; the vessel falls, so
    // the drag is up (+Y).
    let k = 0.5 * 1.225 * 2500.0 * 0.8 * 20.0 * 0.5;
    let (fx, fy, fz) = (0.0, k, 0.0);
    // r = (1, 0, 1): M = (r_y·F_z − r_z·F_y, r_z·F_x − r_x·F_z, r_x·F_y − r_y·F_x).
    let (rx, ry, rz) = (1.0, 0.0, 1.0);
    let want_m = [ry * fz - rz * fy, rz * fx - rx * fz, rx * fy - ry * fx];
    assert_eq!(want_m, [-k, 0.0, k]);
    for (got, want) in f.iter().zip([fx, fy, fz]) {
        assert!((got - want).abs() <= 1e-12 * k, "{f:?}");
    }
    for (got, want) in m.iter().zip(want_m) {
        assert!((got - want).abs() <= 1e-12 * k, "{m:?}");
    }
}

/// AERO-9: a bare slender body at a small angle of attack is unstable: its
/// moment about its middle turns the nose further from the flow (Munk's
/// moment; in FAR's model the potential force at the nose, with the rear's
/// negative share dropped). The pitching moment's own couple (`m_f`, FAR's
/// Newtonian moment, negative as FAR's) turns it the other way and is
/// small beside it; this pins both signs.
#[test]
fn a_bare_slender_body_is_unstable_in_pitch() {
    use crate::build::{build, AeroPart, VesselShape};
    use crate::geometry::test_shapes::sears_haack;
    use std::sync::Arc;
    let vessel = VesselShape {
        parts: vec![AeroPart {
            id: 1,
            parent: 0,
            pose: Pose::IDENTITY,
            shape: Some(Arc::new(sears_haack(10.0, 0.5, 40))),
            wing: None,
            canopy: None,
        }],
        controlled: false,
    };
    let model = build(&vessel);
    assert_eq!(model.axis, [0.0, 1.0, 0.0]);
    let mut couple_only = model.clone();
    let body = &mut couple_only.parts[0].body;
    body.potential_forward_m2 = 0.0;
    body.potential_backward_m2 = 0.0;
    body.crossflow_m2 = 0.0;
    for alpha in [1.0, 3.0, 5.0] {
        // The vessel moving toward −Z (its top, as KSP has it), the air
        // meets it from that side: the nose turning to +Z, about +X, turns
        // it further from the flow.
        let v = velocity(170.0, alpha, 0.0);
        let (f, m) = vessel_forces(&model, v, [0.0; 3], [0.0; 3]);
        assert!(f[2] > 0.0);
        assert!(m[0] > 0.0, "α {alpha}: {m:?}");
        let (_, couple) = vessel_forces(&couple_only, v, [0.0; 3], [0.0; 3]);
        assert!(couple[0] < 0.0, "α {alpha}: {couple:?}");
        assert!(couple[0].abs() < 0.1 * m[0]);
    }
}
