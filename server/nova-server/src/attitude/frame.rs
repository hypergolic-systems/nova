//! A vessel's reference frame (specs/design/control.md CTL-25): what SAS
//! holds against and the navball reads against. *Surface* turns with the
//! body below, *orbit* does not turn. (*Target* waits for targets.)
//!
//! The attitude SAS holds is kept in axes it is fixed in
//! ([`crate::world::Attitude::hold`], `hold_body`): the turning axes of a
//! body in surface, the inertial ones in orbit. On rails in orbit a vessel
//! keeps its rotation against the stars whatever its frame, so there the
//! hold is kept in the inertial axes too, and what SAS had left to turn
//! when the vessel went on rails is what it has left when it comes off.
//! A vessel standing on the ground turns with it whatever its frame, so
//! there the hold is kept in the body's axes (CTL-9).
//! [`settle`] is the one place that moves a hold between axes, always at
//! one instant and through the inertial attitude, so nothing jumps.

use crate::trajectory;
use crate::world::{meridian, quat_about_z, quat_conj, quat_mul, quat_unit, spin, ReferenceFrame, Vessel};

/// Going up past this share of the body's radius above it, a vessel goes
/// to orbit; coming down past the other, to surface (CTL-25; stock's
/// `CelestialBody.navballSwitchRadiusMult` and `navballSwitchRadiusMultLow`).
pub const ORBIT_ABOVE: f64 = 0.06;
pub const SURFACE_BELOW: f64 = 0.055;

/// Axes a hold is fixed in, at an instant: their rotation into the
/// inertial frame and their angular velocity (rad/s, inertial axes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    pub rotation: [f64; 4],
    pub angular_velocity: [f64; 3],
}

impl Axes {
    pub const INERTIAL: Axes = Axes { rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3] };

    /// The axes that turn with `body` at `ut`; the inertial ones for none,
    /// or for a body nobody knows.
    fn of(body: Option<u32>, bodies: &nova_sim::Ephemeris, ut: f64) -> Axes {
        match body.and_then(|b| trajectory::body(bodies, b)) {
            Some(b) => Axes { rotation: quat_about_z(meridian(b, ut)), angular_velocity: [0.0, 0.0, spin(b)] },
            None => Axes::INERTIAL,
        }
    }

    /// The inertial rotation of `q`, given in these axes.
    pub fn out(&self, q: [f64; 4]) -> [f64; 4] {
        quat_mul(self.rotation, q)
    }

    /// The inertial rotation `q` in these axes.
    pub fn within(&self, q: [f64; 4]) -> [f64; 4] {
        quat_mul(quat_conj(self.rotation), q)
    }
}

/// The axes `v`'s hold is fixed in, at `ut`.
pub fn axes(v: &Vessel, bodies: &nova_sim::Ephemeris, ut: f64) -> Axes {
    Axes::of(v.attitude.hold_body, bodies, ut)
}

/// Put `v`'s hold in the axes its frame and its rails ask for, at `ut`:
/// the same attitude, from here on fixed in those.
pub fn settle(v: &mut Vessel, bodies: &nova_sim::Ephemeris, ut: f64) {
    let turns = v.attitude.frame == ReferenceFrame::Surface || v.landed();
    let body = (turns && v.orbit.is_none()).then_some(v.kinematics.body);
    if body == v.attitude.hold_body {
        return;
    }
    let (from, to) = (axes(v, bodies, ut), Axes::of(body, bodies, ut));
    v.attitude.hold = v.attitude.hold.map(|q| quat_unit(to.within(from.out(q))));
    v.attitude.hold_body = body;
}

/// `v` in `frame` from `ut` on (the player's choice).
pub fn choose(v: &mut Vessel, bodies: &nova_sim::Ephemeris, ut: f64, frame: ReferenceFrame) {
    v.attitude.frame = frame;
    settle(v, bodies, ut);
}

/// Bring `v`'s frame in line with how high it is at `ut`: passing from one
/// side of the switch to the other puts it in that side's frame, whatever
/// the player had chosen; between the two limits nothing changes. Whether
/// its frame changed. A vessel on rails is judged where it is at `ut`: a
/// pass low over a body between two ticks of rails warp goes unseen.
pub fn follow_altitude(v: &mut Vessel, bodies: &nova_sim::Ephemeris, ut: f64) -> bool {
    let before = v.attitude.frame;
    let low = v.attitude.low;
    let id = v.orbit.map_or(v.kinematics.body, |o| o.body);
    if let Some(b) = trajectory::body(bodies, id) {
        let (up, down) = (b.radius * (1.0 + ORBIT_ABOVE), b.radius * (1.0 + SURFACE_BELOW));
        // An orbit that stays high needs no working out where on it.
        let stays_high = !low && v.orbit.is_some_and(|o| o.elements.periapsis() > down);
        if !stays_high {
            let p = v.position_at(bodies, ut).1;
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            if low && r > up {
                v.attitude.low = false;
                v.attitude.frame = ReferenceFrame::Orbit;
            } else if !low && r < down {
                v.attitude.low = true;
                v.attitude.frame = ReferenceFrame::Surface;
            }
        }
    }
    settle(v, bodies, ut);
    v.attitude.frame != before
}
