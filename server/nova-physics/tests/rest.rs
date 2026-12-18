//! A stack standing on a pad that turns with Kerbin, in the body-centred
//! inertial frame (design §4 "Physics frame": the named risk). The pad is
//! kinematic scenery; the vessel must ride it as if the ground were still.

mod common;
use common::*;
use nova_physics::*;

/// What resting for `seconds` measured: the largest tilt against the
/// pad's up (deg, throughout), and after the first 5 s the largest speed
/// against the pad (m/s), rate against the planet's (rad/s), and error in
/// the support as a fraction of the weight.
struct Rest {
    tilt_deg: f64,
    drift_m_s: f64,
    spin_rad_s: f64,
    support_err: f64,
}

fn rest(seconds: f64) -> Rest {
    let mut world = World::new(params());
    add_pad(&mut world, 1);
    let (parts, state) = stack_on_pad(0.002);
    let mass = total_mass(&parts);
    let v = world.add_vessel(parts, state, true);

    let dt = 0.02;
    let steps = (seconds / dt) as usize;
    let (mut tilt_max, mut drift_max, mut support_err_max, mut spin_max) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut prev_v: Option<V3> = None;
    for k in 0..steps {
        let t = k as f64 * dt;
        world.set_planet_rotation(planet_rotation(t), omega());
        let com = world.centre_of_mass(v);
        let g = gravity(com);
        world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: g,
        }]);

        let after = t + dt;
        let s = world.state(v);
        let com_after = world.centre_of_mass(v);
        let up_pad = planet_rotation(after) * V3::X;
        let tilt = (s.rotation * V3::Y)
            .dot(up_pad)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        tilt_max = tilt_max.max(tilt);
        // Velocity against the pad: how far the centre of mass moved over
        // the step in the pad's (body-fixed) axes. (Against ω × r at the
        // step's end the velocity is off by half a step of the planet's
        // turn, 0.5 mm/s at the equator: a body moves along chords.)
        let v_com = s.velocity + s.angular_velocity.cross(com_after - s.position);
        let rel = (planet_rotation(after).inverse() * com_after
            - planet_rotation(t).inverse() * com)
            / dt;
        if after > 5.0 {
            drift_max = drift_max.max(rel.length());
            spin_max = spin_max.max((s.angular_velocity - omega()).length());
        }
        // Support: what the ground does, mass × (acceleration − gravity),
        // against what holds a body on the turning pad, mass × (the pad's
        // centripetal acceleration − gravity). Relative to the weight.
        if let Some(pv) = prev_v {
            if after > 5.0 {
                let a = (v_com - pv) / dt;
                let support = (a - g) * mass;
                let needed = (omega().cross(omega().cross(com)) - g) * mass;
                support_err_max =
                    support_err_max.max((support - needed).length() / (mass * g.length()));
            }
        }
        prev_v = Some(v_com);
    }
    Rest {
        tilt_deg: tilt_max,
        drift_m_s: drift_max,
        spin_rad_s: spin_max,
        support_err: support_err_max,
    }
}

fn check(name: &str, r: Rest) {
    println!(
        "{name}: tilt max {:.2e}°, drift after 5 s {:.3e} mm/s, rate against the planet's {:.2e} rad/s, support error max {:.2e} of the weight",
        r.tilt_deg,
        r.drift_m_s * 1000.0,
        r.spin_rad_s,
        r.support_err
    );
    assert!(r.tilt_deg < 0.01, "tilt {}°", r.tilt_deg);
    assert!(
        r.drift_m_s < 1e-3,
        "velocity against the pad {} m/s",
        r.drift_m_s
    );
    assert!(
        r.support_err < 0.005,
        "support off by {} of the weight",
        r.support_err
    );
}

#[test]
fn rests_on_turning_pad() {
    check("rests_on_turning_pad", rest(60.0));
}

/// The same for ten minutes: a contact Rapier recycles keeps its solver
/// data frozen for as long as nothing moves, so what the frozen data gets
/// wrong as the planet turns shows only after minutes (the fork's
/// `kinematic_turn`).
#[test]
fn rests_on_turning_pad_for_ten_minutes() {
    check("rests_on_turning_pad_for_ten_minutes", rest(600.0));
}
