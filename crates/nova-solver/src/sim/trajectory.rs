//! Local trajectories (spec §6.3): state that belongs to one component and
//! follows a known law. A trajectory is never stepped. It is a closed-form
//! function of absolute time, evaluated when read, and it can say when the
//! value last handed to the flow problem will be out of date.
//!
//! The three primitives:
//!
//! - [`Trajectory::Ramp`]: linear with a clamp (throttle slew, deployment);
//! - [`Trajectory::Approach`]: first-order approach to a target (thermal
//!   lag);
//! - [`Trajectory::Decay`]: exponential decay (radioactive decay).
//!
//! [`Trajectory::next_change`] answers "the flow problem holds `held`; when
//! must it be told again?" That instant becomes an event of the simulation.

/// How far a trajectory may move from the value the flow problem holds
/// before the flow problem is re-solved.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Tolerance {
    /// In the trajectory's own unit.
    Absolute(f64),
    /// As a fraction of the held value (for [`Trajectory::Approach`], of the
    /// larger of the held value and the target).
    Relative(f64),
}

/// Why a trajectory asks for a re-solve.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// The value has moved by the tolerance.
    Moved,
    /// A ramp has reached its clamp. The value is the clamp, exactly, and
    /// the trajectory asks for nothing further.
    Clamped,
    /// An approach or decay is within a thousandth of the tolerance of its
    /// target. The value handed over is the target, exactly, and the
    /// trajectory asks for nothing further.
    Settled,
}

/// A request for a re-solve at `time` with `value`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Change {
    pub time: f64,
    pub value: f64,
    pub kind: ChangeKind,
}

/// Fraction of the tolerance at which an approach is called settled.
const SETTLE: f64 = 1e-3;

/// A closed-form law of absolute time. Every variant is anchored at `t0`
/// with value `v0`; values before `t0` are `v0`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Trajectory {
    /// `clamp(v0 + rate·(t − t0), min, max)`.
    Ramp { t0: f64, v0: f64, rate: f64, min: f64, max: f64 },
    /// `target + (v0 − target)·exp(−(t − t0)/tau)`.
    Approach { t0: f64, v0: f64, target: f64, tau: f64 },
    /// `v0·exp(−(t − t0)/tau)`.
    Decay { t0: f64, v0: f64, tau: f64 },
}

impl Trajectory {
    /// A value that does not change.
    pub fn constant(value: f64) -> Self {
        Trajectory::Ramp { t0: 0.0, v0: value, rate: 0.0, min: value, max: value }
    }

    /// From `from` at time `t0` towards `to` at `speed` units per second
    /// (sign ignored), stopping at `to`.
    pub fn ramp_to(t0: f64, from: f64, to: f64, speed: f64) -> Self {
        let speed = speed.abs();
        let rate = if to >= from { speed } else { -speed };
        Trajectory::Ramp { t0, v0: from, rate, min: from.min(to), max: from.max(to) }
    }

    /// First-order approach from `v0` at `t0` to `target` with time constant
    /// `tau` seconds.
    pub fn approach(t0: f64, v0: f64, target: f64, tau: f64) -> Self {
        Trajectory::Approach { t0, v0, target, tau }
    }

    /// Exponential decay from `v0` at `t0` with the given half-life in
    /// seconds.
    pub fn decay(t0: f64, v0: f64, half_life: f64) -> Self {
        Trajectory::Decay { t0, v0, tau: half_life / std::f64::consts::LN_2 }
    }

    /// The same law restarted at `t` from its value there, heading for a new
    /// target (a new clamp for a ramp, with the old speed). For a mode
    /// change: the throttle is moved again before the slew has finished.
    pub fn retarget(&self, t: f64, target: f64) -> Self {
        let v = self.value(t);
        match *self {
            Trajectory::Ramp { rate, .. } => Trajectory::ramp_to(t, v, target, rate),
            Trajectory::Approach { tau, .. } => Trajectory::approach(t, v, target, tau),
            Trajectory::Decay { tau, .. } => Trajectory::Decay { t0: t, v0: v, tau },
        }
    }

    pub fn is_valid(&self) -> bool {
        match *self {
            Trajectory::Ramp { t0, v0, rate, min, max } => {
                t0.is_finite() && v0.is_finite() && rate.is_finite() && min <= max
            }
            Trajectory::Approach { t0, v0, target, tau } => {
                t0.is_finite() && v0.is_finite() && target.is_finite() && tau > 0.0 && tau.is_finite()
            }
            Trajectory::Decay { t0, v0, tau } => {
                t0.is_finite() && v0.is_finite() && tau > 0.0 && tau.is_finite()
            }
        }
    }

    /// The value at absolute time `t`.
    pub fn value(&self, t: f64) -> f64 {
        match *self {
            Trajectory::Ramp { t0, v0, rate, min, max } => {
                if rate == 0.0 {
                    v0.clamp(min, max)
                } else {
                    (v0 + rate * (t - t0).max(0.0)).clamp(min, max)
                }
            }
            Trajectory::Approach { t0, v0, target, tau } => {
                target + (v0 - target) * (-(t - t0).max(0.0) / tau).exp()
            }
            Trajectory::Decay { t0, v0, tau } => v0 * (-(t - t0).max(0.0) / tau).exp(),
        }
    }

    /// The time derivative at `t` (zero at a clamp), for interpolation by a
    /// reader.
    pub fn rate(&self, t: f64) -> f64 {
        match *self {
            Trajectory::Ramp { rate, min, max, .. } => {
                let v = self.value(t);
                if (rate > 0.0 && v >= max) || (rate < 0.0 && v <= min) {
                    0.0
                } else {
                    rate
                }
            }
            Trajectory::Approach { target, tau, .. } => (target - self.value(t)) / tau,
            Trajectory::Decay { tau, .. } => -self.value(t) / tau,
        }
    }

    /// The flow problem holds `held`. The earliest time after `t` at which
    /// it must be given a new value: when the trajectory has moved `tol`
    /// away from `held`, or reaches its clamp, or has settled. `None` if
    /// that never happens.
    ///
    /// Times are computed from the trajectory's anchor, not from `t`, so a
    /// chain of calls does not accumulate error.
    pub fn next_change(&self, t: f64, held: f64, tol: Tolerance) -> Option<Change> {
        match *self {
            Trajectory::Ramp { t0, v0, rate, min, max } => {
                if rate == 0.0 {
                    return None;
                }
                let bound = if rate > 0.0 { max } else { min };
                let v = self.value(t);
                if (rate > 0.0 && v >= bound) || (rate < 0.0 && v <= bound) {
                    // Already at the clamp. If the flow problem has not been
                    // told, tell it now.
                    return (held != bound).then_some(Change {
                        time: t,
                        value: bound,
                        kind: ChangeKind::Clamped,
                    });
                }
                let band = match tol {
                    Tolerance::Absolute(a) => a,
                    Tolerance::Relative(r) => r * held.abs(),
                };
                let t_clamp = t0 + (bound - v0) / rate;
                if !(band > 0.0) {
                    return Some(Change { time: t_clamp.max(t), value: bound, kind: ChangeKind::Clamped });
                }
                let goal = held + band * rate.signum();
                let t_band = t0 + (goal - v0) / rate;
                // A band that ends on the clamp (to rounding) is the clamp.
                if t_clamp <= t_band || (goal - bound).abs() <= 1e-9 * band {
                    Some(Change { time: t_clamp.max(t), value: bound, kind: ChangeKind::Clamped })
                } else {
                    Some(Change { time: t_band.max(t), value: goal, kind: ChangeKind::Moved })
                }
            }
            Trajectory::Approach { t0, v0, target, tau } => {
                let band = match tol {
                    Tolerance::Absolute(a) => a,
                    Tolerance::Relative(r) => r * held.abs().max(target.abs()),
                };
                approach_change(t, held, band, t0, v0, target, tau)
            }
            Trajectory::Decay { t0, v0, tau } => match tol {
                Tolerance::Absolute(a) => approach_change(t, held, a, t0, v0, 0.0, tau),
                Tolerance::Relative(r) => {
                    if v0 == 0.0 {
                        return (held != 0.0).then_some(Change {
                            time: t,
                            value: 0.0,
                            kind: ChangeKind::Settled,
                        });
                    }
                    if !(r > 0.0 && r < 1.0) {
                        return None;
                    }
                    let goal = held * (1.0 - r);
                    if !(goal / v0 > 0.0 && goal / v0 < 1.0) {
                        // The held value is not one the trajectory passes
                        // through from here: refresh at once.
                        let now = self.value(t);
                        return (held != now).then_some(Change {
                            time: t,
                            value: now,
                            kind: ChangeKind::Moved,
                        });
                    }
                    let time = t0 + tau * (v0 / goal).ln();
                    Some(Change { time: time.max(t), value: goal, kind: ChangeKind::Moved })
                }
            },
        }
    }
}

fn approach_change(
    t: f64,
    held: f64,
    band: f64,
    t0: f64,
    v0: f64,
    target: f64,
    tau: f64,
) -> Option<Change> {
    let start = v0 - target;
    if start == 0.0 {
        return (held != target).then_some(Change { time: t, value: target, kind: ChangeKind::Settled });
    }
    if held == target {
        return None;
    }
    // Distance from the target is `|start|·exp(−(t − t0)/tau)`, falling.
    let gap = (held - target).abs();
    if band > 0.0 && gap > band {
        // The value that is `band` closer to the target than `held`.
        let goal_gap = gap - band;
        if goal_gap < start.abs() {
            let time = t0 + tau * (start.abs() / goal_gap).ln();
            let value = target + goal_gap * start.signum();
            return Some(Change { time: time.max(t), value, kind: ChangeKind::Moved });
        }
        // The held value is further out than the trajectory ever was (it
        // was held from before a retarget): refresh at once.
        let now = target + start * (-(t - t0).max(0.0) / tau).exp();
        return Some(Change { time: t, value: now, kind: ChangeKind::Moved });
    }
    // The target is within the band (or there is no band): one last change,
    // to the target itself, once the trajectory is as good as there.
    let floor = if band > 0.0 { band * SETTLE } else { gap * SETTLE };
    let time = if start.abs() > floor { t0 + tau * (start.abs() / floor).ln() } else { t };
    Some(Change { time: time.max(t), value: target, kind: ChangeKind::Settled })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_reaches_its_clamp_exactly() {
        let r = Trajectory::ramp_to(10.0, 0.2, 1.0, 0.1);
        assert_eq!(r.value(5.0), 0.2);
        assert!((r.value(12.0) - 0.4).abs() < 1e-15);
        assert_eq!(r.value(100.0), 1.0);
        let c = r.next_change(10.0, 0.2, Tolerance::Absolute(0.25)).unwrap();
        assert_eq!(c.kind, ChangeKind::Moved);
        assert!((c.time - 12.5).abs() < 1e-12 && (c.value - 0.45).abs() < 1e-15);
        let c = r.next_change(17.0, 0.9, Tolerance::Absolute(0.25)).unwrap();
        assert_eq!((c.kind, c.value), (ChangeKind::Clamped, 1.0));
        assert!((c.time - 18.0).abs() < 1e-12);
        assert_eq!(r.next_change(18.0, 1.0, Tolerance::Absolute(0.25)), None);
        assert_eq!(r.rate(11.0), 0.1);
        assert_eq!(r.rate(30.0), 0.0);
    }

    #[test]
    fn approach_moves_by_the_band_then_settles_on_the_target() {
        let a = Trajectory::approach(0.0, 300.0, 100.0, 50.0);
        let mut held = 300.0;
        let mut t = 0.0;
        let mut kinds = Vec::new();
        while let Some(c) = a.next_change(t, held, Tolerance::Absolute(40.0)) {
            assert!(c.time >= t);
            // The trajectory really is at the promised value then.
            if c.kind == ChangeKind::Moved {
                assert!((a.value(c.time) - c.value).abs() < 1e-9, "{c:?}");
                assert!((held - c.value - 40.0).abs() < 1e-9);
            }
            t = c.time;
            held = c.value;
            kinds.push(c.kind);
        }
        assert_eq!(held, 100.0);
        assert_eq!(kinds.last(), Some(&ChangeKind::Settled));
        assert_eq!(kinds.len(), 5, "{kinds:?}");
        assert!((a.value(t) - 100.0).abs() <= 40.0 * 1.001e-3);
    }

    #[test]
    fn decay_asks_at_equal_intervals_for_a_relative_tolerance() {
        let half_life = 1000.0;
        let d = Trajectory::decay(0.0, 8.0, half_life);
        assert!((d.value(half_life) - 4.0).abs() < 1e-12);
        let c1 = d.next_change(0.0, 8.0, Tolerance::Relative(0.5)).unwrap();
        assert!((c1.time - half_life).abs() < 1e-9 && (c1.value - 4.0).abs() < 1e-12);
        let c2 = d.next_change(c1.time, c1.value, Tolerance::Relative(0.5)).unwrap();
        assert!((c2.time - 2.0 * half_life).abs() < 1e-9);
        assert!((d.rate(0.0) + 8.0 * std::f64::consts::LN_2 / half_life).abs() < 1e-15);
    }

    #[test]
    fn retarget_continues_from_the_current_value() {
        let r = Trajectory::ramp_to(0.0, 0.0, 1.0, 0.1);
        let back = r.retarget(4.0, 0.0);
        assert!((back.value(4.0) - 0.4).abs() < 1e-15);
        assert!((back.value(6.0) - 0.2).abs() < 1e-15);
        assert_eq!(back.value(60.0), 0.0);
    }
}
