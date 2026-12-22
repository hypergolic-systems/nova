//! Maneuver planning.

/// A change of velocity at a moment on an orbit, in the orbit's own
/// directions there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Maneuver {
    /// UT, s.
    pub ut: f64,
    /// Along the velocity, m/s.
    pub prograde: f64,
    /// Along the orbit's angular momentum, m/s.
    pub normal: f64,
    /// In the orbit's plane, square to the velocity, away from the body,
    /// m/s.
    pub radial: f64,
}
