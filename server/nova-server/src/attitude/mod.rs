//! Attitude control: the types a vessel's control state and the allocator's
//! answers are made of (specs/design/control.md). Vectors are in protocol
//! axes (right-handed, a part's stack axis +Z); a rotation is `[x, y, z, w]`.

use std::collections::BTreeMap;

use crate::world::PartId;

pub mod actuators;
pub mod allocate;
pub mod mass;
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
/// roll; right, up, forward). All >= 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Authority {
    pub torque_pos: [f64; 3],
    pub torque_neg: [f64; 3],
    pub force_pos: [f64; 3],
    pub force_neg: [f64; 3],
}
