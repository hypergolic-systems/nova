//! The pilot: an [`Aim`](crate::Aim) made stick and throttle.

use crate::flight::{Aim, Command};
use crate::state::VesselState;

/// Turns the vessel's thrust to where it is wanted, allowing for the delay
/// before an input acts.
#[derive(Clone, Debug, Default)]
pub struct Pilot {}

impl Pilot {
    pub fn new() -> Pilot {
        Pilot::default()
    }

    /// `state` as it will be `delay` seconds on, under the commands already
    /// given: what the next command will act on, and what guidance is to be
    /// asked about.
    pub fn ahead(&self, state: &VesselState, delay: f64) -> VesselState {
        let _ = delay;
        *state
    }

    /// The command that serves `aim` in `state` (as [`Pilot::ahead`] gives
    /// it).
    pub fn fly(&mut self, state: &VesselState, aim: &Aim) -> Command {
        let _ = (state, aim);
        Command::HANDS_OFF
    }
}
