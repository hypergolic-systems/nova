//! The actuator model (specs/design/control.md CTL-18 to CTL-21): every
//! gimbal axis, wheel axis and RCS nozzle of a vessel as a column of the
//! allocator's problem, the torque and force it gives per unit of its
//! variable about the centre of mass, and the engines' own torque that
//! gimbals and wheels cancel (CTL-15). Root axes, protocol axes (right-handed,
//! KSP's Y and Z swapped, a part's stack axis +Z). Lever arms are where the
//! parts are in the rigid vessel's rest layout ([`pose_of`]).

use super::mass::{pose_of, MassProps};
use super::Pose;
use crate::catalog::GimbalGeometry;
use crate::world::{quat_mul, quat_rotate, quat_unit, rcs_has_propellant, Kerbal, Part, PartId, Vessel};

/// What a column's variable sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An engine's deflection about its gimbal's x (0) or y (1), radians.
    Gimbal { axis: usize },
    /// A wheel's torque about the control point's pitch (0), yaw (1) or
    /// roll (2) axis, N m.
    Wheel { axis: usize },
    /// One RCS nozzle's throttle, 0..1; `index` into the part's reported
    /// nozzles.
    Nozzle { index: usize },
}

/// Cheapest first (CTL-18).
pub const TIER_GIMBAL: u8 = 0;
pub const TIER_WHEEL: u8 = 1;
pub const TIER_RCS: u8 = 2;

/// One variable of the allocator: per unit of it, `torque` about the
/// centre of mass and `force`, in root axes; it lies in `lo..=hi` (CTL-20).
/// The setting it stands for is `base` plus the variable: a gimbal's
/// column is linearised about the deflection applied to it, and its
/// variable is the change from there (its bounds shifted to keep the whole
/// deflection within range); every other column's `base` is 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub part: PartId,
    pub kind: Kind,
    pub torque: [f64; 3],
    pub force: [f64; 3],
    pub lo: f64,
    pub hi: f64,
    pub base: f64,
    /// [`TIER_GIMBAL`], [`TIER_WHEEL`] or [`TIER_RCS`].
    pub tier: u8,
}

/// Every actuator able to act now, in part order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actuators {
    pub columns: Vec<Column>,
    /// Reaction wheels limited by what the bus keeps up (POW-22): for each
    /// such part, the most `Σ_axis |torque_axis| / rated_axis` it may give,
    /// in its ratings. A wheel not named here is limited by its columns'
    /// bounds alone.
    pub wheel_supply: std::collections::BTreeMap<PartId, f64>,
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The unit vector along `v`; `None` for a zero or non-finite one.
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (n > 0.0 && n.is_finite()).then(|| scale(v, 1.0 / n))
}

/// A point of a part's own axes in root axes.
fn point(pose: &Pose, p: [f64; 3]) -> [f64; 3] {
    add(pose.position, quat_rotate(quat_unit(pose.rotation), p))
}

/// A direction of a part's own axes in root axes.
fn direction(pose: &Pose, d: [f64; 3]) -> [f64; 3] {
    quat_rotate(quat_unit(pose.rotation), d)
}

/// The control axes (CTL-12): unit vectors of pitch, yaw and roll in root
/// axes, from the control point's pose and its control reference
/// (`geometry.control_rotation`); the root part's axes with no control
/// point.
///
/// KSP's convention (`ModuleReactionWheel.OnFixedUpdate`): the input
/// `(pitch, roll, yaw)` becomes the Unity torque
/// `ReferenceTransform.rotation * -(pitch, roll, yaw)`, so positive pitch
/// turns about the reference transform's -x, positive roll about its -y,
/// positive yaw about its -z, by Unity's left-hand rule. Into protocol
/// axes a rotation's axis `a` becomes `-P a` (P swaps Y and Z, a
/// reflection, which also flips the hand: the same rule that turns a Unity
/// quaternion `(x, y, z, w)` into `(-x, -z, -y, w)`). So, by the right-hand
/// rule in the reference's protocol axes, positive pitch is a turn about
/// +x, positive yaw about +y (Unity's z), positive roll about +z (Unity's
/// y, a pod's stack axis). Task 16 checks these signs in KSP.
pub fn control_axes(vessel: &Vessel, roster: &[Kerbal]) -> [[f64; 3]; 3] {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let Some(id) = vessel.control_point(roster) else { return identity };
    let Some(pose) = pose_of(vessel, id) else { return identity };
    let reference = vessel.part(id).and_then(|p| p.def()).and_then(|d| d.geometry.control_rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let q = quat_unit(quat_mul(quat_unit(pose.rotation), quat_unit(reference)));
    identity.map(|axis| quat_rotate(q, axis))
}

/// The rotation by rotation vector `v` (about it, by its length, rad).
fn exp(v: [f64; 3]) -> [f64; 4] {
    let angle = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !(angle > 1e-15) || !angle.is_finite() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let s = (angle / 2.0).sin() / angle;
    [v[0] * s, v[1] * s, v[2] * s, (angle / 2.0).cos()]
}

/// A gimballed engine's range, rad, and the deflection applied to it now
/// (`attitude.applied`; centred if none), within that range. `None` for an engine with no gimbal or no measure of one.
fn gimbal_state(vessel: &Vessel, part: &Part) -> Option<(f64, [f64; 2], GimbalGeometry)> {
    let def = part.def()?;
    let range = def.engine.as_ref()?.gimbal.as_ref()?.range_deg.to_radians();
    let geometry = def.geometry.gimbal?;
    if !(range > 0.0 && range.is_finite()) {
        return None;
    }
    let sent = vessel.attitude.applied.parts.get(&part.id).map_or([0.0; 2], |s| s.gimbal);
    Some((range, sent.map(|d| if d.is_finite() { d.clamp(-range, range) } else { 0.0 }), geometry))
}

/// The turn a gimbal at deflection `d` gives its thrust, part axes: about
/// its x by `d[0]`, then (the y it carries round) by `d[1]`. KSP turns the
/// gimbal transform the same way.
fn deflection(g: &GimbalGeometry, d: [f64; 2]) -> [f64; 4] {
    let (Some(x), Some(y)) = (unit(g.x), unit(g.y)) else { return [0.0, 0.0, 0.0, 1.0] };
    quat_mul(exp(scale(x, d[0])), exp(scale(y, d[1])))
}

/// An engine's thrust lines now, in root axes: for each reported thrust
/// transform, turned about the gimbal's pivot by the deflection applied,
/// where its force acts and the force, the engine's thrust shared equally,
/// opposite the exhaust. Empty for an engine that is off, shut down or
/// giving no thrust (ENG-17), or whose thrust transforms KSP has not
/// reported.
fn thrust_lines(vessel: &Vessel, part: &Part) -> Vec<([f64; 3], [f64; 3])> {
    let Some(def) = part.def() else { return Vec::new() };
    let thrust = part.thrust();
    if !part.ignited || part.shut_down || !(thrust > 0.0 && thrust.is_finite()) || def.geometry.thrusts.is_empty() {
        return Vec::new();
    }
    let Some(pose) = pose_of(vessel, part.id) else { return Vec::new() };
    let (turn, pivot) = match gimbal_state(vessel, part) {
        Some((_, d, g)) => (deflection(&g, d), g.pivot),
        None => ([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
    };
    let each = thrust / def.geometry.thrusts.len() as f64;
    def.geometry
        .thrusts
        .iter()
        .filter_map(|n| {
            let at = add(pivot, quat_rotate(turn, sub(n.position, pivot)));
            let exhaust = quat_rotate(turn, n.direction);
            Some((point(&pose, at), scale(unit(direction(&pose, exhaust))?, -each)))
        })
        .collect()
}

/// The torque of the engines' own thrust about the centre of mass, root
/// axes (CTL-15): every burning engine's thrust along its thrust lines as
/// they are now (CTL-21), each gimbal at the deflection applied.
pub fn engine_torque(vessel: &Vessel, mass: &MassProps) -> [f64; 3] {
    let mut torque = [0.0; 3];
    for part in &vessel.parts {
        for (at, force) in thrust_lines(vessel, part) {
            torque = add(torque, cross(sub(at, mass.com), force));
        }
    }
    torque
}

/// A force at a point and a pure torque on one part, root axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    pub part: PartId,
    pub at: [f64; 3],
    pub force: [f64; 3],
    pub torque: [f64; 3],
}

/// Every force and torque the vessel's own actuators put on it over the
/// step being advanced (control.md CTL-22, engines.md ENG-19, power.md
/// POW-22), root axes: each burning engine's thrust along its thrust lines
/// at the deflection applied; each RCS nozzle's thrust at its throttle in
/// `attitude.applied`, and each wheel's torque, both scaled down by what
/// the resource solver gives them of what they ask (`devices.rcs`,
/// `devices.wheel`), so that what acts is what is booked. `axes` are the
/// control axes ([`control_axes`]) the wheels' settings are about.
pub fn applied_loads(vessel: &Vessel, axes: &[[f64; 3]; 3]) -> Vec<Load> {
    loads(vessel, axes, true)
}

/// [`applied_loads`] as asked for: each RCS nozzle and wheel at its setting
/// in `attitude.applied` in full, whatever the resource solver gives it
/// (the replay's trace).
pub fn asked_loads(vessel: &Vessel, axes: &[[f64; 3]; 3]) -> Vec<Load> {
    loads(vessel, axes, false)
}

fn loads(vessel: &Vessel, axes: &[[f64; 3]; 3], booked: bool) -> Vec<Load> {
    let mut out = Vec::new();
    for part in &vessel.parts {
        for (at, force) in thrust_lines(vessel, part) {
            out.push(Load { part: part.id, at, force, torque: [0.0; 3] });
        }
        let Some(def) = part.def() else { continue };
        let Some(setting) = vessel.attitude.applied.parts.get(&part.id) else { continue };
        let Some(pose) = pose_of(vessel, part.id) else { continue };
        let clean = |x: f64| if x.is_finite() { x } else { 0.0 };
        if let Some(rcs) = def.rcs.as_ref().filter(|r| r.thrust_n > 0.0 && r.thrust_n.is_finite()) {
            let nozzles = &def.geometry.rcs_nozzles;
            let throttles: Vec<f64> = setting.rcs.iter().take(nozzles.len()).map(|t| clean(*t).clamp(0.0, 1.0)).collect();
            let asked = if nozzles.is_empty() { 0.0 } else { throttles.iter().sum::<f64>() / nozzles.len() as f64 };
            let share = if !booked { 1.0 } else if asked > 0.0 { (clean(part.devices.rcs) / asked).clamp(0.0, 1.0) } else { 0.0 };
            for (nozzle, t) in nozzles.iter().zip(&throttles) {
                let Some(exhaust) = unit(direction(&pose, nozzle.direction)) else { continue };
                if *t > 0.0 && share > 0.0 {
                    out.push(Load { part: part.id, at: point(&pose, nozzle.position), force: scale(exhaust, -rcs.thrust_n * t * share), torque: [0.0; 3] });
                }
            }
        }
        if let Some(wheel) = &def.wheel {
            let asked: f64 = (0..3)
                .map(|i| {
                    let rated = wheel.torque_nm[i];
                    if rated > 0.0 && rated.is_finite() { (clean(setting.wheel[i]).abs() / rated).min(1.0) } else { 0.0 }
                })
                .sum();
            let share = if !booked { 1.0 } else if asked > 0.0 { (clean(part.devices.wheel) / asked).clamp(0.0, 1.0) } else { 0.0 };
            if share > 0.0 {
                let torque = (0..3).fold([0.0; 3], |sum, i| add(sum, scale(axes[i], clean(setting.wheel[i]) * share)));
                out.push(Load { part: part.id, at: pose.position, force: [0.0; 3], torque });
            }
        }
    }
    out
}

/// The share of its capacity at or below which a wheel's store runs out.
const WHEEL_EMPTY: f64 = 1e-6;
/// The share of its capacity an empty wheel's store must hold again to
/// count as charged (POW-22): without it, a store the bus is keeping up
/// with (gathering the solver's tolerance, a hair a second) or one asked a
/// little less than the bus gives would empty and fill frame by frame.
const WHEEL_CHARGED: f64 = 0.01;

/// Whether each reaction wheel's store of `vessel` has run out at `ut`
/// (POW-22, [`crate::world::WheelState::empty`]): it runs out at
/// [`WHEEL_EMPTY`] of its capacity and is charged again at
/// [`WHEEL_CHARGED`], each crossing changing it once.
pub fn note_wheel_stores(vessel: &mut Vessel, ut: f64) {
    for w in vessel.parts.iter_mut().filter_map(|p| p.wheel.as_mut()) {
        let level = w.level.at(ut, w.capacity);
        if !level.is_finite() {
            continue;
        }
        if !w.empty && level <= WHEEL_EMPTY * w.capacity {
            w.empty = true;
        } else if w.empty && level >= WHEEL_CHARGED * w.capacity {
            w.empty = false;
        }
    }
}

/// What a reaction wheel can give, in its ratings (POW-22): with its store
/// empty ([`note_wheel_stores`]), what the bus keeps up with, which is what
/// its recharge is given (not what it drew, which follows what it was
/// asked for); `None` (its rated torque on every axis at once) while its
/// store holds charge or it has no store. Asking less than the bus gives
/// fills the store again, and once it holds [`WHEEL_CHARGED`] it is
/// unlimited again.
fn wheel_supply(part: &Part) -> Option<f64> {
    let w = part.wheel.as_ref()?;
    if !w.empty {
        return None;
    }
    let share = part.devices.wheel_refill;
    Some(if share.is_finite() { share.clamp(0.0, 3.0) } else { 0.0 })
}

/// Every actuator of `vessel` able to act at `ut`, as columns about
/// `mass.com` (CTL-20).
///
/// - A gimbal: two columns, radians about its x and y, the change from
///   the deflection applied (`base`), within its full range (ENG-17),
///   while its engine gives thrust. Its torque is the rate at which the
///   thrust's torque changes as the thrust lines turn about that axis at
///   the pivot, at the deflection applied (a positive deflection is a
///   right-hand turn about the reported axis; y is carried round by the
///   turn about x). Linearised there rather than at the centre, a gimbal
///   far off centre cancels its engine exactly within a few answers. It
///   gives no force (CTL-19).
/// - A reaction wheel: three columns, N m about the control axes
///   ([`control_axes`]), within its rated torque on each; with its store
///   empty, its axes together within what the bus keeps up (POW-22,
///   [`Actuators::wheel_supply`]).
/// - An RCS nozzle: one column, 0..1, its thrust opposite its exhaust at
///   where it is, while RCS is on (CTL-11) and propellant reaches it
///   (ENG-19, [`rcs_has_propellant`]).
pub fn actuators(vessel: &Vessel, ut: f64, mass: &MassProps, roster: &[Kerbal]) -> Actuators {
    let axes = control_axes(vessel, roster);
    let mut columns = Vec::new();
    let mut wheel_supply_of = std::collections::BTreeMap::new();
    for part in &vessel.parts {
        let Some(def) = part.def() else { continue };
        let Some(pose) = pose_of(vessel, part.id) else { continue };

        if let Some((range, base, geometry)) = gimbal_state(vessel, part) {
            let lines = thrust_lines(vessel, part);
            if !lines.is_empty() {
                let pivot = point(&pose, geometry.pivot);
                let carried_y = quat_rotate(exp(scale(unit(geometry.x).unwrap_or([0.0; 3]), base[0])), geometry.y);
                for (axis, local) in [geometry.x, carried_y].into_iter().enumerate() {
                    let Some(a) = unit(direction(&pose, local)) else { continue };
                    // d/dθ of (p - com) × F with p turning about the pivot
                    // and F turning: (a × (p - pivot)) × F + (p - com) × (a × F).
                    let torque = lines.iter().fold([0.0; 3], |sum, (at, force)| {
                        let moved = cross(cross(a, sub(*at, pivot)), *force);
                        let turned = cross(sub(*at, mass.com), cross(a, *force));
                        add(sum, add(moved, turned))
                    });
                    let base = base[axis];
                    columns.push(Column { part: part.id, kind: Kind::Gimbal { axis }, torque, force: [0.0; 3], lo: -range - base, hi: range - base, base, tier: TIER_GIMBAL });
                }
            }
        }

        if let Some(wheel) = &def.wheel {
            let mut any = false;
            for (axis, torque) in axes.iter().enumerate() {
                let rated = wheel.torque_nm[axis];
                if rated > 0.0 && rated.is_finite() {
                    columns.push(Column { part: part.id, kind: Kind::Wheel { axis }, torque: *torque, force: [0.0; 3], lo: -rated, hi: rated, base: 0.0, tier: TIER_WHEEL });
                    any = true;
                }
            }
            if let Some(supply) = wheel_supply(part).filter(|_| any) {
                wheel_supply_of.insert(part.id, supply);
            }
        }

        if let Some(rcs) = &def.rcs {
            if vessel.attitude.rcs && rcs.thrust_n > 0.0 && rcs.thrust_n.is_finite() && rcs_has_propellant(vessel, part, ut) {
                for (index, nozzle) in def.geometry.rcs_nozzles.iter().enumerate() {
                    let Some(exhaust) = unit(direction(&pose, nozzle.direction)) else { continue };
                    let force = scale(exhaust, -rcs.thrust_n);
                    let torque = cross(sub(point(&pose, nozzle.position), mass.com), force);
                    columns.push(Column { part: part.id, kind: Kind::Nozzle { index }, torque, force, lo: 0.0, hi: 1.0, base: 0.0, tier: TIER_RCS });
                }
            }
        }
    }
    Actuators { columns, wheel_supply: wheel_supply_of }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{ActuatorGeometry, Catalog, CraftDef, CraftPart, EngineDef, GimbalDef, GimbalGeometry, Nozzle, PartDef, Placement, WheelDef};
    use crate::world::{Kinematics, Situation, VesselId, World};
    use nova_proto::save as pb;
    use std::sync::Arc;

    /// A craft of `defs`, the first the root and the others its children,
    /// each at a KSP org_pos and org_rot (Unity quaternion).
    fn craft(defs: Vec<(PartDef, [f32; 3], [f32; 4])>) -> (World, VesselId) {
        tree(defs.into_iter().enumerate().map(|(i, (d, p, r))| (d, if i == 0 { None } else { Some(0) }, None, p, r)).collect())
    }

    /// A craft of `defs`: each with its parent's index and its stage.
    fn tree(defs: Vec<(PartDef, Option<usize>, Option<usize>, [f32; 3], [f32; 4])>) -> (World, VesselId) {
        let mut c = Catalog::builtin().clone();
        let parts = defs
            .into_iter()
            .map(|(def, parent, stage, pos, rot)| {
                let name = def.name.clone();
                c.insert_part_for_test(Arc::new(def));
                CraftPart {
                    part: name,
                    parent,
                    stage,
                    feeds: vec![],
                    placement: Placement {
                        org_pos: Some(pb::Vec3 { x: pos[0], y: pos[1], z: pos[2] }),
                        org_rot: Some(pb::Quat { x: rot[0], y: rot[1], z: rot[2], w: rot[3] }),
                        ..Default::default()
                    },
                    tanks: None,
                    antenna_relay: false, legs_extended: false,
                    shape: Default::default(),
                    seat_titles: Vec::new(),
                    source: (0, 0),
                }
            })
            .collect();
        let def = CraftDef { name: "t".into(), title: "T".into(), root_height: 0.0, parts };
        let mut w = World::new("t");
        let kin = Kinematics { body: 1, position: [601_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Flying };
        let v = w.launch_craft(&c, &def, kin).unwrap();
        (w, v)
    }

    const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    fn at_com(com: [f64; 3]) -> MassProps {
        MassProps { mass: 1000.0, com, inertia: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }

    fn builtin(name: &str) -> PartDef {
        Catalog::builtin().part(name).unwrap().as_ref().clone()
    }

    /// The fixture's RCS block (1000 N a nozzle, hydrazine) with one nozzle
    /// at (1, 0, 0) whose exhaust goes along -Y.
    fn rcs_block() -> PartDef {
        let mut d = builtin("rcsBlock");
        d.geometry = ActuatorGeometry { rcs_nozzles: vec![Nozzle { position: [1.0, 0.0, 0.0], direction: [0.0, -1.0, 0.0] }], ..Default::default() };
        d
    }

    fn engine(name: &str, thrusts: Vec<Nozzle>, gimbal: Option<(f64, GimbalGeometry)>) -> PartDef {
        PartDef {
            name: name.into(),
            title: name.into(),
            dry_mass: 500.0,
            engine: Some(EngineDef {
                max_thrust: 200_000.0,
                isp: 300.0,
                propellants: vec![],
                solid: false,
                chemistry: String::new(),
                thrust_transform: "thrustTransform".into(),
                gimbal: gimbal.map(|(range_deg, _)| GimbalDef { range_deg, transform: "thrustTransform".into() }),
            }),
            geometry: ActuatorGeometry { thrusts, gimbal: gimbal.map(|g| g.1), ..Default::default() },
            ..Default::default()
        }
    }

    fn burn(w: &mut World, v: VesselId, fraction: f64) {
        for p in &mut w.vessels.get_mut(&v).unwrap().parts {
            if p.def().is_some_and(|d| d.engine.is_some()) {
                p.ignited = true;
                p.thrust_fraction = fraction;
            }
        }
    }

    fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        let scale = b.iter().map(|x| x.abs()).fold(1.0, f64::max);
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol * scale)
    }

    fn nozzles(a: &Actuators) -> Vec<&Column> {
        a.columns.iter().filter(|c| matches!(c.kind, Kind::Nozzle { .. })).collect()
    }

    #[test]
    fn eng_19_a_nozzle_pushes_opposite_its_exhaust_at_its_lever() {
        // The tank beside it feeds it: both are in the never-discarded stage.
        let (mut w, v) = craft(vec![(rcs_block(), [0.0; 3], IDENTITY), (builtin("monoTank"), [0.0, -1.0, 0.0], IDENTITY)]);
        w.vessels.get_mut(&v).unwrap().attitude.rcs = true;
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster);
        let n = nozzles(&a);
        assert_eq!(n.len(), 1, "{a:?}");
        assert!(close(n[0].force, [0.0, 1000.0, 0.0], 1e-12), "{:?}", n[0]);
        assert!(close(n[0].torque, [0.0, 0.0, 1000.0], 1e-12), "{:?}", n[0]);
        assert_eq!((n[0].lo, n[0].hi, n[0].tier), (0.0, 1.0, TIER_RCS));
    }

    #[test]
    fn ctl_11_rcs_off_gives_no_nozzles() {
        let (w, v) = craft(vec![(rcs_block(), [0.0; 3], IDENTITY), (builtin("monoTank"), [0.0, -1.0, 0.0], IDENTITY)]);
        assert!(!w.vessels[&v].attitude.rcs);
        assert!(nozzles(&actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster)).is_empty());
    }

    #[test]
    fn eng_19_an_empty_hydrazine_tank_gives_no_nozzles() {
        let (mut w, v) = craft(vec![(rcs_block(), [0.0; 3], IDENTITY), (builtin("monoTank"), [0.0, -1.0, 0.0], IDENTITY)]);
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.attitude.rcs = true;
        for t in &mut vessel.parts[1].tanks {
            t.level.value = 0.0;
            t.level.rate = 0.0;
        }
        let vessel = &w.vessels[&v];
        assert!(!rcs_has_propellant(vessel, &vessel.parts[0], 0.0));
        assert!(nozzles(&actuators(vessel, 0.0, &at_com([0.0; 3]), &w.roster)).is_empty());
    }

    #[test]
    fn eng_19_a_tank_running_dry_by_ut_feeds_nothing_then() {
        let (mut w, v) = craft(vec![(rcs_block(), [0.0; 3], IDENTITY), (builtin("monoTank"), [0.0, -1.0, 0.0], IDENTITY)]);
        let vessel = w.vessels.get_mut(&v).unwrap();
        for t in &mut vessel.parts[1].tanks {
            t.level = crate::world::Level { ut: 0.0, value: 10.0, rate: -1.0 };
        }
        let vessel = &w.vessels[&v];
        assert!(rcs_has_propellant(vessel, &vessel.parts[0], 5.0));
        assert!(!rcs_has_propellant(vessel, &vessel.parts[0], 10.0));
    }

    #[test]
    fn eng_19_rcs_reaches_tanks_by_the_engines_rule() {
        // The tank hangs below a staged decoupler: it is discarded with
        // that stage, and does not feed the RCS block, which stays.
        let (mut w, v) = tree(vec![
            (rcs_block(), None, None, [0.0; 3], IDENTITY),
            (builtin("decoupler"), Some(0), Some(0), [0.0, -1.0, 0.0], IDENTITY),
            (builtin("monoTank"), Some(1), None, [0.0, -2.0, 0.0], IDENTITY),
        ]);
        let vessel = &w.vessels[&v];
        let stages = vessel.discard_stages();
        let (rcs_stage, tank_stage) = (stages[&vessel.parts[0].id], stages[&vessel.parts[2].id]);
        assert_ne!(rcs_stage, tank_stage);
        assert!(!rcs_has_propellant(vessel, &vessel.parts[0], 0.0));
        // Marked as feeding the block's stage, it does.
        w.vessels.get_mut(&v).unwrap().parts[2].feeds = vec![rcs_stage];
        let vessel = &w.vessels[&v];
        assert!(rcs_has_propellant(vessel, &vessel.parts[0], 0.0));
    }

    #[test]
    fn ctl_15_an_engine_on_the_axis_makes_no_torque_and_one_off_it_does() {
        let down = |x: f64| Nozzle { position: [x, 0.0, -1.0], direction: [0.0, 0.0, -1.0] };
        let (mut w, v) = craft(vec![(engine("e", vec![down(0.0)], None), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 1.0);
        assert_eq!(engine_torque(&w.vessels[&v], &at_com([0.0, 0.0, 3.0])), [0.0; 3]);

        let (mut w, v) = craft(vec![(engine("e", vec![down(0.1)], None), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 1.0);
        let t = engine_torque(&w.vessels[&v], &at_com([0.0; 3]));
        let magnitude = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        assert!((magnitude - 200_000.0 * 0.1).abs() < 1e-6, "{t:?}");
        // Thrust +Z at x = 0.1 pitches the vessel about -Y.
        assert!(close(t, [0.0, -20_000.0, 0.0], 1e-12), "{t:?}");
    }

    #[test]
    fn ctl_15_thrust_is_shared_over_the_thrust_transforms() {
        let down = |x: f64| Nozzle { position: [x, 0.0, -1.0], direction: [0.0, 0.0, -1.0] };
        let (mut w, v) = craft(vec![(engine("e", vec![down(0.5), down(-0.5)], None), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 1.0);
        assert!(close(engine_torque(&w.vessels[&v], &at_com([0.0; 3])), [0.0; 3], 1e-12));
        let (mut w, v) = craft(vec![(engine("e", vec![down(0.5), down(0.3)], None), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 1.0);
        assert!(close(engine_torque(&w.vessels[&v], &at_com([0.0; 3])), [0.0, -200_000.0 * 0.4, 0.0], 1e-12));
    }

    /// Turn a point about `axis` (unit) through `pivot` by `angle`.
    fn turn(p: [f64; 3], pivot: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
        let h = angle / 2.0;
        let q = [axis[0] * h.sin(), axis[1] * h.sin(), axis[2] * h.sin(), h.cos()];
        add(pivot, quat_rotate(q, sub(p, pivot)))
    }

    #[test]
    fn eng_17_a_gimbal_column_is_the_rate_of_change_of_engine_torque() {
        let pivot = [0.05, -0.02, -0.4];
        let nozzles = vec![Nozzle { position: [0.3, 0.1, -1.2], direction: [0.1, 0.05, -1.0] }, Nozzle { position: [-0.2, 0.0, -1.1], direction: [0.0, -0.1, -1.0] }];
        let geometry = GimbalGeometry { pivot, x: [1.0, 0.0, 0.0], y: [0.0, 0.8, 0.6] };
        // On a parent, offset and turned (30 degrees about KSP's X).
        let r = (15.0f32).to_radians();
        let mount = [r.sin(), 0.0, 0.0, r.cos()];
        let (mut w, v) = craft(vec![(builtin("rcsBlock"), [0.0; 3], IDENTITY), (engine("e", nozzles.clone(), Some((5.0, geometry))), [0.4, -2.0, 0.3], mount)]);
        burn(&mut w, v, 0.7);
        let mass = at_com([0.1, 0.2, 0.5]);
        let a = actuators(&w.vessels[&v], 0.0, &mass, &w.roster);
        let gimbals: Vec<_> = a.columns.iter().filter(|c| matches!(c.kind, Kind::Gimbal { .. })).collect();
        assert_eq!(gimbals.len(), 2, "{a:?}");
        for (axis, local) in [geometry.x, geometry.y].into_iter().enumerate() {
            let column = gimbals.iter().find(|c| c.kind == Kind::Gimbal { axis }).unwrap();
            assert_eq!(column.force, [0.0; 3], "CTL-19: gimbals give torque only");
            assert_eq!((column.lo, column.hi, column.tier), (-5.0f64.to_radians(), 5.0f64.to_radians(), TIER_GIMBAL));
            let a = unit(local).unwrap();
            let turned = |angle: f64| {
                let mut w = w.clone();
                let vessel = w.vessels.get_mut(&v).unwrap();
                let part = &mut vessel.parts[1];
                let mut def = part.def().unwrap().clone();
                for n in &mut def.geometry.thrusts {
                    n.position = turn(n.position, pivot, a, angle);
                    n.direction = turn(n.direction, [0.0; 3], a, angle);
                }
                part.def = Some(Arc::new(def));
                engine_torque(&w.vessels[&v], &mass)
            };
            let h = 1e-6;
            let difference = scale(sub(turned(h), turned(-h)), 0.5 / h);
            assert!(close(column.torque, difference, 1e-6), "axis {axis}: {:?} against {difference:?}", column.torque);
        }
    }

    #[test]
    fn eng_17_an_engine_at_zero_throttle_has_no_gimbal() {
        let geometry = GimbalGeometry { pivot: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] };
        let (mut w, v) = craft(vec![(engine("e", vec![Nozzle { position: [0.0, 0.0, -1.0], direction: [0.0, 0.0, -1.0] }], Some((5.0, geometry))), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 0.0);
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster);
        assert!(a.columns.iter().all(|c| !matches!(c.kind, Kind::Gimbal { .. })), "{a:?}");
        // And one burning has two.
        burn(&mut w, v, 1.0);
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster);
        assert_eq!(a.columns.iter().filter(|c| matches!(c.kind, Kind::Gimbal { .. })).count(), 2);
        // Shut down, it has none however the solver last left it.
        w.vessels.get_mut(&v).unwrap().parts[0].shut_down = true;
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster);
        assert!(a.columns.is_empty(), "{a:?}");
    }

    #[test]
    fn eng_17_a_gimbal_far_off_centre_cancels_its_engine_exactly() {
        // ENG-17, CTL-15: an engine whose thrust misses the centre of mass
        // by enough that its gimbal stands about 8.5 degrees off centre to
        // cancel it. Each answer is worked out about the deflection applied,
        // so the exact torque at the deflection applied (thrust turned, not
        // linearised) shrinks to nothing within a few steps.
        let geometry = GimbalGeometry { pivot: [0.0, 0.0, -0.5], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] };
        let nozzle = Nozzle { position: [0.0, 0.0, -1.0], direction: [0.0, 0.0, -1.0] };
        let (mut w, v) = craft(vec![(engine("e", vec![nozzle], Some((15.0, geometry))), [0.0; 3], IDENTITY)]);
        burn(&mut w, v, 0.15);
        let mass = at_com([0.3, 0.0, 1.0]);
        let magnitude = |t: [f64; 3]| (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        let lean = magnitude(engine_torque(&w.vessels[&v], &mass));
        assert!(lean > 5000.0, "{lean}");
        let mut residuals = Vec::new();
        for _ in 1..=5 {
            let vessel = &w.vessels[&v];
            let acts = actuators(vessel, 0.0, &mass, &w.roster);
            let alloc = crate::attitude::allocate::allocate(&acts, engine_torque(vessel, &mass), &Default::default());
            let g = alloc.parts[&vessel.parts[0].id].gimbal;
            assert!(g.iter().all(|a| a.abs() <= 15f64.to_radians() + 1e-12), "{g:?}");
            w.vessels.get_mut(&v).unwrap().attitude.applied = alloc;
            // The engine's torque at the deflection just applied, exactly.
            residuals.push(magnitude(engine_torque(&w.vessels[&v], &mass)));
        }
        let g = w.vessels[&v].attitude.applied.parts[&w.vessels[&v].parts[0].id].gimbal;
        assert!(g[1].abs() > 5f64.to_radians(), "a large deflection: {g:?}");
        assert!(residuals[0] > 1.0, "linearised about the centre, the first answer misses: {residuals:?}");
        assert!(*residuals.last().unwrap() < 0.01, "{residuals:?}");
    }

    fn wheel_core() -> PartDef {
        PartDef { name: "w".into(), title: "W".into(), dry_mass: 100.0, command: true, wheel: Some(WheelDef { torque_nm: [5000.0, 4000.0, 3000.0], power_w: 100.0 }), ..Default::default() }
    }

    #[test]
    fn ctl_20_wheel_bounds_are_the_rated_torques_about_the_control_axes() {
        let (w, v) = craft(vec![(wheel_core(), [0.0; 3], IDENTITY)]);
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.3, 0.0, 1.0]), &w.roster);
        let axes = control_axes(&w.vessels[&v], &w.roster);
        let wheels: Vec<_> = a.columns.iter().filter(|c| matches!(c.kind, Kind::Wheel { .. })).collect();
        assert_eq!(wheels.len(), 3);
        for (axis, rated) in [5000.0, 4000.0, 3000.0].into_iter().enumerate() {
            let c = wheels.iter().find(|c| c.kind == Kind::Wheel { axis }).unwrap();
            assert_eq!((c.lo, c.hi, c.tier), (-rated, rated, TIER_WHEEL));
            assert_eq!(c.torque, axes[axis]);
            assert_eq!(c.force, [0.0; 3]);
        }
    }

    #[test]
    fn ctl_12_control_axes_follow_the_control_point_and_its_reference() {
        // With no control point: the root's axes.
        let (w, v) = craft(vec![(builtin("rcsBlock"), [0.0; 3], IDENTITY)]);
        assert_eq!(control_axes(&w.vessels[&v], &w.roster), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

        // A core as the root, its reference turned a quarter about +X
        // (protocol): pitch stays X, yaw becomes +Z, roll becomes -Y.
        let mut core = wheel_core();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        core.geometry.control_rotation = Some([s, 0.0, 0.0, s]);
        let (w, v) = craft(vec![(core, [0.0; 3], IDENTITY)]);
        let axes = control_axes(&w.vessels[&v], &w.roster);
        assert!(close(axes[0], [1.0, 0.0, 0.0], 1e-12) && close(axes[1], [0.0, 0.0, 1.0], 1e-12) && close(axes[2], [0.0, -1.0, 0.0], 1e-12), "{axes:?}");

        // A core on a parent, mounted upside down (180 degrees about KSP's
        // X): its axes in the root's are turned with it.
        let (w, v) = craft(vec![(builtin("rcsBlock"), [0.0; 3], IDENTITY), (wheel_core(), [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0])]);
        let axes = control_axes(&w.vessels[&v], &w.roster);
        assert!(close(axes[0], [1.0, 0.0, 0.0], 1e-12) && close(axes[1], [0.0, -1.0, 0.0], 1e-12) && close(axes[2], [0.0, 0.0, -1.0], 1e-12), "{axes:?}");
    }

    #[test]
    fn ctl_5_a_vessel_with_nothing_to_act_has_no_columns() {
        let (w, v) = craft(vec![(builtin("monoTank"), [0.0; 3], IDENTITY)]);
        let a = actuators(&w.vessels[&v], 0.0, &at_com([0.0; 3]), &w.roster);
        assert!(a.columns.is_empty());
        assert_eq!(engine_torque(&w.vessels[&v], &at_com([0.0; 3])), [0.0; 3]);
    }
}
