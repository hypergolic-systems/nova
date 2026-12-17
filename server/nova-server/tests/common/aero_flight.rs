//! For the flight tests of aerodynamics: the server's model evaluated
//! independently of the scripted client's own evaluation (with
//! `nova_aero::eval::evaluate` on the model's own poses), and a vessel put
//! where a test wants it (the scripted client owns its physics state, as
//! KSP's physics does).

use std::collections::BTreeMap;

use nova_aero::eval::evaluate;
use nova_scripted_client::physics::{self, Quat, V3};
use nova_scripted_client::{ScriptedClient, SimVessel};

/// The vessel's centre of mass in root protocol axes, from the server's
/// masses at the client's UT and the parts' rest poses.
pub fn com(c: &ScriptedClient, v: &SimVessel) -> V3 {
    let masses: Vec<physics::Mass> = v
        .parts
        .iter()
        .map(|p| {
            let m = c.outputs[&p.id].mass.as_ref().expect("mass");
            physics::Mass { kg: m.value + m.rate * (c.ut - m.ut), position: v.rest_pose(p).0 }
        })
        .collect();
    physics::mass_properties(&masses).1
}

/// The force (inertial frame, N) and the moment about the centre of mass
/// (root protocol axes, N m) the vessel's own model gives in the server's
/// air at its altitude, with the vessel moving through the air at
/// `through_air` (inertial) and spinning as it does: `evaluate` on the
/// whole model, steady, the engines' exhaust and the chutes' shares as the
/// server last sent them.
pub fn model_load_at(c: &ScriptedClient, v: &SimVessel, through_air: V3) -> (V3, V3) {
    let model = &c.models.get(&v.id).expect("the vessel's model").model;
    let air = nova_server::aero::air(c.atmospheres.get(&v.body), c.altitude(v));
    let back = physics::quat_conj(v.rotation);
    let velocity = physics::to_ksp(physics::quat_rotate(back, through_air));
    let spin = physics::from_ksp_axial(physics::quat_rotate(back, v.angular_velocity));
    let mut exhaust = BTreeMap::new();
    let mut chutes = BTreeMap::new();
    for p in &v.parts {
        if let Some(o) = c.outputs.get(&p.id) {
            exhaust.insert(p.id, o.thrust_fraction);
            if let Some(r) = &o.chute {
                chutes.insert(p.id, (r.value + r.rate * (c.ut - r.ut)).clamp(0.0, 1.0));
            }
        }
    }
    let mut states = BTreeMap::new();
    let (force, moment) =
        evaluate(model, &air, velocity, spin, physics::to_ksp(com(c, v)), &exhaust, &chutes, &mut states, true);
    (physics::quat_rotate(v.rotation, physics::from_ksp_polar(force)), physics::from_ksp_axial(moment))
}

/// As [`model_load_at`], at the vessel's own velocity through the air.
pub fn model_load(c: &ScriptedClient, v: &SimVessel) -> (V3, V3) {
    model_load_at(c, v, through_air(c, v))
}

/// The vessel's velocity through the air, inertial.
pub fn through_air(c: &ScriptedClient, v: &SimVessel) -> V3 {
    physics::sub(v.velocity, c.body.surface_velocity(v.position))
}

/// The turn taking +z to the unit vector `d` by the shortest way.
pub fn turn_z_to(d: V3) -> Quat {
    let z = [0.0, 0.0, 1.0];
    let axis = physics::cross(z, d);
    let s = physics::norm(axis);
    let angle = s.atan2(physics::dot(z, d));
    if s < 1e-12 {
        return if angle > 1.0 { [1.0, 0.0, 0.0, 0.0] } else { physics::IDENTITY };
    }
    physics::quat_exp(physics::scale(axis, angle / s))
}

/// Put `vessel` at `position` with `velocity` (inertial) and `rotation`,
/// not turning.
pub fn put(c: &mut ScriptedClient, vessel: u32, position: V3, velocity: V3, rotation: Quat) {
    let v = c.vessels.get_mut(&vessel).expect("the vessel");
    v.position = position;
    v.velocity = velocity;
    v.rotation = rotation;
    v.angular_velocity = [0.0; 3];
}

/// The angle, radians, between `a` and `b`.
pub fn angle(a: V3, b: V3) -> f64 {
    physics::norm(physics::cross(a, b)).atan2(physics::dot(a, b))
}
