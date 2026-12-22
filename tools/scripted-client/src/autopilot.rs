//! Nova's autopilot (`nova-autopilot`) at the protocol: the server's
//! snapshot made the state it flies on, and its command the player's input.
//! The one place where either is done, for a flight in lockstep
//! ([`fly_step`]) and for one with KSP's mod between ([`vessel_state`] on
//! the snapshot it passes on, [`control_sample`]).

use anyhow::Result;
use nova_autopilot::{Autopilot, Body, Command, Inertia, Status, Vec3d, VesselState};
use nova_proto::realtime as rp;

use crate::client::{ScriptedClient, DT};
use crate::math;

/// What the snapshot does not say of a vessel and where it is. Any of it
/// may change from step to step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub body: Body,
    /// The control point's axes in root axes ([`VesselState::control`]).
    pub control: [f64; 4],
    /// The point it stands on, root axes, m ([`VesselState::foot`],
    /// [`standing_foot`]).
    pub foot: Vec3d,
    /// The height, m above the body's radius, of what is under it
    /// ([`VesselState::ground`]).
    pub ground: f64,
}

/// Where a vessel's root part is on it, from the ground up: the foot of a
/// vessel standing upright now, its root part's origin at `position`
/// (inertial, m), on ground `ground` m above `body`'s radius.
pub fn standing_foot(body: &Body, position: [f64; 3], ground: f64) -> Vec3d {
    Vec3d::new(0.0, 0.0, body.radius + ground - math::norm(position))
}

/// `vessel` as the autopilot sees it, from a snapshot. `None` unless the
/// snapshot has the vessel and its response model: it is the vessel flown,
/// and the server's physics holds it.
pub fn vessel_state(s: &rp::Snapshot, vessel: u32, site: &Site) -> Option<VesselState> {
    let m = s.vessels.iter().find(|m| m.vessel == vessel)?;
    let r = s.response.as_ref().filter(|r| r.vessel == vessel)?;
    let d = |v: &rp::Vec3d| Vec3d::new(v.x, v.y, v.z);
    let f = |v: &rp::Vec3f| Vec3d::new(v.x as f64, v.y as f64, v.z as f64);
    let (q, a) = (m.rotation.as_ref()?, r.inertia_axes.as_ref()?);
    let mut state = VesselState {
        ut: s.ut,
        body: site.body,
        position: d(m.position.as_ref()?),
        velocity: d(m.velocity.as_ref()?),
        rotation: math::quat_unit([q.x, q.y, q.z, q.w]),
        // Proto3 leaves out nothing here: a vessel at rest sends zeros.
        angular_velocity: m.angular_velocity.as_ref().map_or(Vec3d::ZERO, f),
        mass: r.mass,
        centre_of_mass: r.centre_of_mass.as_ref().map_or(Vec3d::ZERO, f),
        inertia: Inertia { principal: f(r.inertia.as_ref()?), axes: math::quat_unit([a.x as f64, a.y as f64, a.z as f64, a.w as f64]) },
        control: site.control,
        thrust: Vec3d::ZERO,
        torque: Default::default(),
        foot: site.foot,
        ground: site.ground,
        contact: r.contact,
    };
    let [pitch, yaw, roll] = [0, 1, 2].map(|i| r.d_torque_d_control.get(i).map_or(Vec3d::ZERO, f));
    state.set_response(r.d_force_d_control.get(6).map_or(Vec3d::ZERO, f), [pitch, yaw, roll]);
    Some(state)
}

/// `command` as the player's input for `tick`.
pub fn control_sample(command: &Command, tick: u64, vessel: u32) -> rp::ControlSample {
    rp::ControlSample {
        tick,
        pitch: command.pitch as f32,
        yaw: command.yaw as f32,
        roll: command.roll as f32,
        x: command.x as f32,
        y: command.y as f32,
        z: command.z as f32,
        throttle: command.throttle as f32,
        vessel,
    }
}

/// What a step of a flight in lockstep did.
#[derive(Clone, Copy, Debug)]
pub struct Flown {
    /// The state the autopilot was given; what it answered; and how the
    /// flight stood then.
    pub state: VesselState,
    pub command: Command,
    pub status: Status,
}

/// One tick of the vessel flown, by the autopilot: its state from the
/// newest snapshot, the command onto the client's controls, and a tick for
/// which they are in force. The client must be in lockstep: a command then
/// acts one tick after its state. With no state to be had ([`vessel_state`])
/// the controls stay as they are and `None` is returned.
pub fn fly_step(client: &mut ScriptedClient, autopilot: &mut Autopilot, site: &Site) -> Result<Option<Flown>> {
    let state = client.last_snapshot.as_ref().and_then(|s| vessel_state(s, client.active_vessel, site));
    let flown = state.map(|state| {
        let command = autopilot.step(&state, DT);
        Flown { state, command, status: *autopilot.status() }
    });
    if let Some(Flown { command: c, .. }) = &flown {
        client.input = [c.pitch, c.yaw, c.roll, c.x, c.y, c.z];
        client.throttle = c.throttle;
    }
    client.step()?;
    Ok(flown)
}

/// The height of the synthetic world's top ([`crate::ground::top`]) under
/// the vessel flown, m above its body's radius.
pub fn synthetic_ground(client: &ScriptedClient) -> Option<f64> {
    let v = client.active()?;
    let body = client.bodies.bodies().iter().find(|b| b.id.0 == v.body)?;
    let turned = Body::of(body);
    let at = nova_autopilot::Place::under(&turned, Vec3d::new(v.position[0], v.position[1], v.position[2]), client.ut);
    Some(crate::ground::top(body, &client.sites, crate::ground::up(at.latitude, at.longitude)))
}
