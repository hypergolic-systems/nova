//! For the flight tests of aerodynamics: the server's model evaluated
//! independently of the server's own evaluation in its physics (with
//! `nova_aero::eval::evaluate` on the model's own poses), and a vessel put
//! where a test wants it (the server's development command DevSetMotion).
//! The model is the server's, read on the debug channel.

use std::collections::BTreeMap;

use nova_aero::eval::evaluate;
use nova_aero::model::Model;
use nova_proto::control as cp;
use nova_scripted_client::math::{self as physics, Quat, V3};
use nova_scripted_client::{ScriptedClient, SimVessel};

/// The vessel's centre of mass in root protocol axes: the server's, from
/// the newest snapshot's response model when the vessel is the one flown;
/// else from the server's masses at the client's UT and the parts' rest
/// poses.
pub fn com(c: &ScriptedClient, v: &SimVessel) -> V3 {
    if let Some(r) = c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).filter(|r| r.vessel == v.id) {
        let m = r.centre_of_mass.unwrap_or_default();
        return [m.x as f64, m.y as f64, m.z as f64];
    }
    let (mut total, mut sum) = (0.0, [0.0; 3]);
    for p in &v.parts {
        let m = c.outputs[&p.id].mass.as_ref().expect("mass");
        let kg = m.value + m.rate * (c.ut - m.ut);
        total += kg;
        sum = physics::add(sum, physics::scale(v.rest_pose(p).0, kg));
    }
    physics::scale(sum, 1.0 / total)
}

/// The aerodynamic model the server holds for `vessel` now, from the debug
/// channel (`AeroModelOf`), read by the server's own decoder.
pub fn model_of(server: &super::TestServer, vessel: u32) -> Model {
    server.debug().aero_model(vessel).expect("the debug channel").unwrap_or_else(|e| panic!("vessel {vessel}'s model: {e}"))
}

/// The force (inertial frame, N) and the moment about the centre of mass
/// (root protocol axes, N m) `model` (the vessel's) gives in the air at its
/// altitude (the fixture's bodies' own, as the server has them), with the
/// vessel moving through the air at `through_air` (inertial) and spinning
/// as it does: `evaluate` on the whole model, steady, the engines' exhaust
/// and the chutes' shares as the server last sent them.
pub fn model_load_at(c: &ScriptedClient, model: &Model, v: &SimVessel, through_air: V3) -> (V3, V3) {
    let atmosphere = c.bodies.bodies().iter().find(|b| b.id.0 == v.body).and_then(|b| b.atmosphere.as_ref());
    let air = nova_server::aero::air(atmosphere, c.altitude(v));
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
pub fn model_load(c: &ScriptedClient, model: &Model, v: &SimVessel) -> (V3, V3) {
    model_load_at(c, model, v, through_air(c, v))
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
/// not turning: the server's development command, and the client's copy
/// with it.
pub fn put(c: &mut ScriptedClient, vessel: u32, position: V3, velocity: V3, rotation: Quat) {
    set_motion(c, vessel, position, velocity, Some((rotation, [0.0; 3])));
}

/// Put `vessel` at `position` with `velocity`, and, given, `attitude` (its
/// rotation and spin; else it keeps the server's): DevSetMotion, and the
/// client's copy with it.
pub fn set_motion(c: &mut ScriptedClient, vessel: u32, position: V3, velocity: V3, attitude: Option<(Quat, V3)>) {
    let v3 = |a: V3| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let (rotation, spin) = attitude.unwrap_or((physics::IDENTITY, [0.0; 3]));
    c.command_ok(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel,
        position: v3(position),
        velocity: v3(velocity),
        rotation: Some(cp::Quatd { x: rotation[0], y: rotation[1], z: rotation[2], w: rotation[3] }),
        angular_velocity: v3(spin),
        translation_only: attitude.is_none(),
    }))
    .expect("the server puts the vessel there");
    let v = c.vessels.get_mut(&vessel).expect("the vessel");
    v.position = position;
    v.velocity = velocity;
    if attitude.is_some() {
        v.rotation = rotation;
        v.angular_velocity = spin;
    }
}

/// The angle, radians, between `a` and `b`.
pub fn angle(a: V3, b: V3) -> f64 {
    physics::norm(physics::cross(a, b)).atan2(physics::dot(a, b))
}
