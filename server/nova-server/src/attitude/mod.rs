//! Attitude control: the types a vessel's control state and the allocator's
//! answers are made of (specs/design/control.md). Vectors are in protocol
//! axes (right-handed, a part's stack axis +Z); a rotation is `[x, y, z, w]`.

use std::collections::BTreeMap;

use crate::world::{Kerbal, PartId, Vessel};

pub mod actuators;
pub mod allocate;
pub mod frame;
pub mod lp;
pub mod mass;
pub mod rest;
pub mod sas;

/// A part's pose relative to the vessel's root, in the root's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
}

impl Default for Pose {
    fn default() -> Self {
        Pose { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }
    }
}

/// What one part is asked to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartSetting {
    /// Radians about the gimbal's x and y.
    pub gimbal: [f64; 2],
    /// N m about the control axes (pitch, yaw, roll), as the wheel's
    /// columns are (`actuators::Kind::Wheel`): not the root's axes.
    pub wheel: [f64; 3],
    /// 0..1 for each nozzle.
    pub rcs: Vec<f64>,
}

/// An answer: a setting for each part that has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Allocation {
    pub parts: BTreeMap<PartId, PartSetting>,
}

/// What the vessel can give each way along each control axis (pitch, yaw,
/// roll; +x right, +y ventral, +z forward). All >= 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Authority {
    pub torque_pos: [f64; 3],
    pub torque_neg: [f64; 3],
    pub force_pos: [f64; 3],
    pub force_neg: [f64; 3],
}

impl PartSetting {
    /// Gimbal centred, wheel at rest, every nozzle shut.
    pub fn is_idle(&self) -> bool {
        self.gimbal.iter().chain(&self.wheel).chain(&self.rcs).all(|x| *x == 0.0)
    }
}

/// How far a setting may drift from what KSP was last told before it is
/// told again. KSP draws the settings (a gimbal's deflection, a plume) and
/// applies none of them: the server's physics applies the allocator's own
/// answer every step (CTL-22). The answer moves a little every step as the
/// centre of mass shifts (CTL-15, CTL-21); sending each of those moves
/// would fill every frame of a steady burn with part outputs while
/// changing nothing KSP could show.
pub const GIMBAL_DEADBAND_RAD: f64 = 1e-5;
/// A wheel's, as a share of its rated torque (its largest axis).
pub const WHEEL_DEADBAND_SHARE: f64 = 1e-3;
/// An RCS nozzle's, in throttle.
pub const RCS_DEADBAND: f64 = 1e-3;

/// Whether `new` is within `band` of `old`; a change to or from exactly
/// zero never is (an actuator starting or stopping is always told).
fn near(new: f64, old: f64, band: f64) -> bool {
    (new == 0.0) == (old == 0.0) && (new - old).abs() <= band
}

/// What KSP is to be told, given the allocator's setting `new` and what it
/// was last told, `told` (no setting is idle): `told` again while `new` is
/// within the deadbands of it, else `new`. `wheel_rated` is the wheel's
/// rated torque on each axis. Both settings are as sent (the wheel's
/// torque in the root's axes).
pub fn to_tell(new: Option<&PartSetting>, told: Option<&PartSetting>, wheel_rated: [f64; 3]) -> Option<PartSetting> {
    let idle = PartSetting::default();
    let (n, t) = (new.unwrap_or(&idle), told.unwrap_or(&idle));
    let wheel_band = WHEEL_DEADBAND_SHARE * wheel_rated.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let rcs_same = n.rcs.len().max(t.rcs.len());
    let rcs_at = |r: &[f64], i: usize| r.get(i).copied().unwrap_or(0.0);
    let same = (0..2).all(|i| near(n.gimbal[i], t.gimbal[i], GIMBAL_DEADBAND_RAD))
        && (0..3).all(|i| near(n.wheel[i], t.wheel[i], wheel_band))
        && (0..rcs_same).all(|i| near(rcs_at(&n.rcs, i), rcs_at(&t.rcs, i), RCS_DEADBAND));
    if same {
        told.cloned()
    } else {
        new.cloned()
    }
}

/// Whether two parts' settings ask the same of KSP; no setting is idle.
pub fn same_setting(a: Option<&PartSetting>, b: Option<&PartSetting>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if a == b => true,
        _ => a.is_none_or(PartSetting::is_idle) && b.is_none_or(PartSetting::is_idle),
    }
}

/// The value `alloc` gives a column's variable: its setting less the
/// column's `base` (a gimbal's deflection is counted from the one the
/// column is linearised about); 0 for a part or nozzle it does not set (a
/// gimbal it does not set is centred).
fn column_value(alloc: &Allocation, column: &actuators::Column) -> f64 {
    let setting = alloc.parts.get(&column.part).and_then(|s| match column.kind {
        actuators::Kind::Gimbal { axis } => s.gimbal.get(axis).copied(),
        actuators::Kind::Wheel { axis } => s.wheel.get(axis).copied(),
        actuators::Kind::Nozzle { index } => s.rcs.get(index).copied(),
    });
    setting.filter(|x| x.is_finite()).unwrap_or(0.0) - column.base
}

/// The whole torque `alloc` gives the vessel `acts` is of, root axes: every
/// column's torque at its setting, plus the engines' own (CTL-15).
pub fn allocation_torque(acts: &actuators::Actuators, engine_torque: [f64; 3], alloc: &Allocation) -> [f64; 3] {
    acts.columns.iter().fold(engine_torque, |sum, c| {
        let v = column_value(alloc, c);
        [sum[0] + c.torque[0] * v, sum[1] + c.torque[1] * v, sum[2] + c.torque[2] * v]
    })
}

/// The RCS force `alloc` gives, root axes (CTL-19: only nozzles give force).
pub fn allocation_force(acts: &actuators::Actuators, alloc: &Allocation) -> [f64; 3] {
    acts.columns.iter().fold([0.0; 3], |sum, c| {
        let v = column_value(alloc, c);
        [sum[0] + c.force[0] * v, sum[1] + c.force[1] * v, sum[2] + c.force[2] * v]
    })
}

/// The player's input, sanitised: each axis a number in -1..1, anything
/// else 0. Order: pitch, yaw, roll, then translation along +x (right), +y
/// (ventral: KSP's "down"), +z (forward).
pub fn clamp_input(input: [f64; 6]) -> [f64; 6] {
    input.map(|x| if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 })
}

/// A fraction of the authority on one axis, the way it points (CTL-6).
fn share(fraction: f64, pos: f64, neg: f64) -> f64 {
    if fraction >= 0.0 {
        fraction * pos
    } else {
        fraction * neg
    }
}

/// Attitude control for one vessel over one physics step (control.md CTL-1
/// to CTL-6, CTL-9, CTL-10, CTL-14 to CTL-21), worked out in the step it
/// acts in (architecture D23): no answer is in flight and nothing is
/// predicted.
///
/// `input` is the player's for the vessel being flown (`None` for any
/// other), `[pitch, yaw, roll, x, y, z]` (translation along +x right, +y
/// ventral, +z forward) each -1..1 as a fraction of the vessel's authority
/// that way (already zero where CMD-5 drops it). `dt` is the step.
/// `frame`: the axes the vessel's hold is fixed in, at `ut`
/// ([`frame::axes`], CTL-25).
/// `external`: every other torque the server computes on the vessel, root
/// axes, as a function of its state and centre of mass (the aerodynamic
/// moment, [`crate::aero::prediction_torque`]; `&|_, _| [0.0; 3]` for
/// none). With SAS on, what `external` gives at the vessel's state now is
/// foreseen, and SAS takes it out (CTL-10, [`sas::sas_torque`]); with SAS
/// off nothing counters it. The state is the rigid vessel's
/// (`vessel.kinematics`): its rotation and the angular velocity its
/// angular momentum gives.
///
/// Its authority is stored in `attitude.authority` (zero when it is not
/// controlled). It is worked out again only when the actuators it comes
/// from have moved by more than 2 % since it last was
/// ([`allocate::KeptAuthority::stands_for`], `attitude.authority_kept`).
/// `None`: the vessel is not controlled (out of control, or not flown with
/// SAS off), and every actuator is to be idle. With no time passed (`dt`
/// 0) the answer applied stands.
#[allow(clippy::too_many_arguments)]
pub fn control_vessel(
    vessel: &mut Vessel,
    roster: &[Kerbal],
    kerbal_kg: f64,
    input: Option<&[f64; 6]>,
    ut: f64,
    dt: f64,
    frame: &frame::Axes,
    external: &dyn Fn(&sas::State, [f64; 3]) -> [f64; 3],
) -> Option<Allocation> {
    control_vessel_with(vessel, roster, kerbal_kg, input, ut, dt, frame, external, None)
}

/// As [`control_vessel`], with the vessel's mass properties (root axes)
/// given: those of the body the server's physics holds it as, so that the
/// thrust lines the gimbals aim and the torques the allocation counts are
/// about the centre of mass the physics turns it about (CTL-15, CTL-21).
/// `None` works them out from its parts ([`mass::mass_props`]).
#[allow(clippy::too_many_arguments)]
pub fn control_vessel_with(
    vessel: &mut Vessel,
    roster: &[Kerbal],
    kerbal_kg: f64,
    input: Option<&[f64; 6]>,
    ut: f64,
    dt: f64,
    frame: &frame::Axes,
    external: &dyn Fn(&sas::State, [f64; 3]) -> [f64; 3],
    mass: Option<mass::MassProps>,
) -> Option<Allocation> {
    control_vessel_explained(vessel, roster, kerbal_kg, input, ut, dt, frame, external, mass, None)
}

/// What SAS did in a step (the replay's trace).
#[derive(Clone, Debug, PartialEq)]
pub struct SasExplained {
    /// `hold` (every rotation axis let go: the target held) or `steady`
    /// (the player turning: the axes without input stopped).
    pub mode: &'static str,
    /// Whether it holds the vessel, is letting it go to see whether it
    /// stands by itself, or has it at rest on the ground ([`rest`]).
    pub rest: &'static str,
    /// The attitude held, root's rotation, inertial.
    pub target: Option<[f64; 4]>,
    /// The turn from the vessel's attitude to `target`, a rotation vector
    /// in root axes, rad.
    pub error: Option<[f64; 3]>,
    /// The aerodynamic moment it foresaw and took out, root axes, N m.
    pub foreseen: [f64; 3],
}

/// What one step's allocation was worked out from and how (the replay's
/// trace): root axes, about the centre of mass.
#[derive(Clone, Debug, PartialEq)]
pub struct Explained {
    pub mass: mass::MassProps,
    pub actuators: actuators::Actuators,
    pub engine_torque: [f64; 3],
    pub demand: allocate::Demand,
    pub levels: Vec<allocate::Level>,
    /// `None` with SAS off.
    pub sas: Option<SasExplained>,
}

/// [`control_vessel_with`], and, when `explain` is given and the step's
/// answer is worked out (not one that stands, nor none), what it was
/// worked out from. The answer is the same either way.
#[allow(clippy::too_many_arguments)]
pub fn control_vessel_explained(
    vessel: &mut Vessel,
    roster: &[Kerbal],
    kerbal_kg: f64,
    input: Option<&[f64; 6]>,
    ut: f64,
    dt: f64,
    frame: &frame::Axes,
    external: &dyn Fn(&sas::State, [f64; 3]) -> [f64; 3],
    mass: Option<mass::MassProps>,
    explain: Option<&mut Option<Explained>>,
) -> Option<Allocation> {
    if !vessel.in_control(roster) || (input.is_none() && !vessel.attitude.sas) {
        vessel.attitude.authority = Authority::default();
        vessel.attitude.authority_kept = None;
        return None;
    }
    // A new control point turns the control axes: the loop's memory is of
    // the old ones.
    let from = vessel.control_point(roster);
    if from != vessel.attitude.controlled_from {
        vessel.attitude.controlled_from = from;
        vessel.attitude.integral = [0.0; 3];
    }
    actuators::note_wheel_stores(vessel, ut);
    let mass = mass.unwrap_or_else(|| mass::mass_props(vessel, ut, kerbal_kg));
    let acts = actuators::actuators(vessel, ut, &mass, roster);
    let engine = actuators::engine_torque(vessel, &mass);
    let axes = actuators::control_axes(vessel, roster);
    // Worked out again only when what it is worked out from has moved
    // (CTL-5; the 2 % its topic is resent for), from where it was last.
    let inputs = allocate::AuthorityInputs::new(&acts, engine, &axes);
    let kept = &mut vessel.attitude.authority_kept;
    if !kept.as_ref().is_some_and(|k| k.stands_for(&inputs)) {
        *kept = Some(allocate::KeptAuthority::work_out(&acts, engine, &axes, inputs, kept.as_ref()));
    }
    let authority = kept.as_ref().map(|k| k.authority).unwrap_or_default();
    vessel.attitude.authority = authority;
    if !(dt.is_finite() && dt > 0.0) {
        return Some(vessel.attitude.applied.clone());
    }

    let now = sas::State { rotation: vessel.kinematics.rotation, angular_velocity: vessel.kinematics.angular_velocity };
    let input = clamp_input(input.copied().unwrap_or([0.0; 6]));
    let mut sas_seen = None;
    let mut torque = if vessel.attitude.sas {
        let foreseen = external(&now, mass.com);
        let stands = vessel.landed() && sas::released(&input) && !vessel.parts.iter().any(|p| p.thrust_fraction > 0.0);
        let a = &mut vessel.attitude;
        let strength = sas::strength(a.sas_torque, &mass, &authority, &axes, dt);
        a.rest.step(stands, &strength, frame.within(now.rotation), &mut a.hold, &mut a.integral, dt);
        let mut kept = a.integral;
        let integral = if a.rest.gathers() { &mut a.integral } else { &mut kept };
        let share = a.rest.share();
        let torque = sas::sas_torque(&mut a.hold, integral, frame, &now, &input, &mass, &authority, &axes, dt, foreseen);
        a.sas_torque = torque;
        let torque = torque.map(|t| t * share);
        if explain.is_some() {
            let mode = if sas::released(&input) { "hold" } else { "steady" };
            let target = a.hold.map(|q| frame.out(q));
            sas_seen = Some(SasExplained { mode, rest: a.rest.name(), target, error: target.map(|t| sas::error(&now, t)), foreseen });
        }
        torque
    } else {
        [0.0; 3]
    };
    let mut force = [0.0; 3];
    for (i, axis) in axes.iter().enumerate() {
        let t = share(input[i], authority.torque_pos[i], authority.torque_neg[i]);
        let f = share(input[3 + i], authority.force_pos[i], authority.force_neg[i]);
        for k in 0..3 {
            torque[k] += t * axis[k];
            force[k] += f * axis[k];
        }
    }
    let demand = allocate::Demand { torque, force };
    let Some(explain) = explain else { return Some(allocate::allocate(&acts, engine, &demand)) };
    let mut levels = Vec::new();
    let allocation = allocate::allocate_explained(&acts, engine, &demand, Some(&mut levels));
    *explain = Some(Explained { mass, actuators: acts, engine_torque: engine, demand, levels, sas: sas_seen });
    Some(allocation)
}
