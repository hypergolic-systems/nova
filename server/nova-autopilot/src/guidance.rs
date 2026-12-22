//! Guidance: where the thrust should point, and how much there should be.
//! It knows nothing of how the vessel is turned.

use crate::flight::{Aim, Doing, Limits, Program, Status};
use crate::state::VesselState;

/// Flies a list of [`Program`]s, as an [`Aim`] for each state.
#[derive(Clone, Debug)]
pub struct Guidance {
    flight: Vec<Program>,
    limits: Limits,
    status: Status,
}

impl Guidance {
    pub fn new(flight: Vec<Program>, limits: Limits) -> Guidance {
        let status = Status {
            program: 0,
            doing: Doing::Nothing,
            finished: false,
            fault: None,
            height: 0.0,
            climbing: 0.0,
            sideways: 0.0,
            lean: 0.0,
            off_place: 0.0,
            touchdown: None,
        };
        Guidance { flight, limits, status }
    }

    /// What is wanted of the vessel in `state`.
    pub fn step(&mut self, state: &VesselState) -> Aim {
        let _ = (state, &self.flight, &self.limits);
        Aim::HandsOff
    }

    pub fn status(&self) -> &Status {
        &self.status
    }
}
