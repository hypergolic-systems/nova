//! SAS on a vessel that stands on the ground (specs/design/control.md
//! CTL-9): one that stands by itself is held as it rests and asks nothing
//! of its wheels; one that stands only because SAS holds it is held.
//!
//! The two look the same while SAS acts: in contact and still, with a
//! torque that does not go away. What tells them apart is whether the
//! vessel moves without that torque, so SAS tries it. Once the vessel has
//! been still for a while ([`STILL_S`]) with no engine pushing, SAS lets
//! its torque go over [`LET_GO_S`] and stays off for [`WATCH_S`]:
//!
//! - The vessel stays: the attitude it has come to rest in is the hold from
//!   there on, with nothing gathered in the integral ([`Phase::Resting`]).
//!   It settles by a little as the torque goes (the ground's give, a leg's
//!   spring), which is allowed for.
//! - It turns by more than [`GIVE`], or is still turning at the end: SAS
//!   takes its whole torque and what its integral had gathered back at
//!   once, on the attitude it was holding. Each refusal doubles the time to
//!   the next trial, so a vessel that needs SAS is tried a handful of times
//!   an hour and not rocked for as long as it stands.
//!
//! SAS lets go only of what it can win back. A vessel held with more than
//! half of what the actuators have is not tried: letting it go could lose
//! it. At all they have it is: a hold with nothing to spare is no hold, so
//! a vessel that is still there stands on the ground, off an attitude SAS
//! cannot turn it to. (One that winds up against the ground passes from
//! the one to the other by itself.) And a vessel whose actuators are weak
//! for its inertia is let go less far than [`GIVE`] ([`Strength::reach`]).
//!
//! Resting is still a hold, on the resting attitude and without the
//! integral: a vessel taken wrongly for one that stands by itself (within
//! about a hundredth of a degree of its balance) is caught as it starts to
//! go. It ends when the vessel leaves the ground, lights an engine, is
//! turned by the player or is moved off its rest by more than [`GIVE`];
//! what follows is the ordinary hold of the same attitude with the same
//! integral (nothing), so nothing jumps.
//!
//! Only contact, the turn and time are looked at, never the contact forces
//! or how stiff the ground is.

use super::sas::angle_between;

/// How long a vessel is still before SAS tries letting go, s; doubled with
/// each refusal.
pub const STILL_S: f64 = 2.0;
/// The most it turns in that time, and in the watch, to be still, rad
/// (0.05 degrees). A vessel rocking on its legs passes this many times over.
pub const STILL: f64 = 8.7e-4;
/// How long SAS takes to let its torque go, s.
pub const LET_GO_S: f64 = 2.0;
/// How long it then stays off, s: a vessel that topples from rest does so
/// at the square root of g over its height, about a second.
pub const WATCH_S: f64 = 2.0;
/// The most a vessel that stands by itself turns as the torque goes, and
/// the most one at rest is moved before SAS holds it in full, rad (0.1
/// degrees).
pub const GIVE: f64 = 1.75e-3;
/// The most refusals counted: a trial about every half hour.
const MOST_REFUSALS: u32 = 10;
/// The most of its authority a hold may take for SAS to try letting go...
const SPARE: f64 = 0.5;
/// ...and from where on it is all of it.
const ALL: f64 = 0.99;

/// What SAS has against what holding the vessel takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// The torque the hold asked for in the last step, as a share of the
    /// authority that way, on the axis where that is greatest.
    pub asked: f64,
    /// How far off its hold the hold law still answers with no more than a
    /// quarter of the authority, rad, on the axis where that is least.
    pub reach: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// SAS holds in full. The vessel has been within [`STILL`] of `from`
    /// for `for_s`; `None` before the first look.
    Holding { from: Option<[f64; 4]>, for_s: f64 },
    /// The torque is going or gone, for `for_s` now, from a vessel that was
    /// at `from` and may turn by `give`; `watched` is where it was when the
    /// torque was gone.
    LettingGo { from: [f64; 4], give: f64, watched: Option<[f64; 4]>, for_s: f64 },
    /// It stands by itself: the hold is its rest.
    Resting,
}

/// Where a vessel's SAS is between holding it and letting it rest. The
/// attitudes in it are in the axes the hold is fixed in
/// ([`crate::world::Attitude::hold_body`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    phase: Phase,
    refusals: u32,
}

impl Default for Rest {
    fn default() -> Rest {
        Rest { phase: Phase::Holding { from: None, for_s: 0.0 }, refusals: 0 }
    }
}

impl Rest {
    /// Whether SAS gathers its integral.
    pub fn gathers(&self) -> bool {
        matches!(self.phase, Phase::Holding { .. })
    }

    /// The share of its torque SAS gives.
    pub fn share(&self) -> f64 {
        match self.phase {
            Phase::LettingGo { for_s, .. } => (1.0 - for_s / LET_GO_S).max(0.0),
            _ => 1.0,
        }
    }

    pub fn name(&self) -> &'static str {
        match self.phase {
            Phase::Holding { .. } => "holding",
            Phase::LettingGo { .. } => "letting_go",
            Phase::Resting => "resting",
        }
    }

    /// One step of `dt` for a vessel at `now` that SAS holds at `hold`,
    /// `stands` if it is on the ground with no engine pushing. A vessel
    /// that comes to rest has `hold` and `integral` made its rest's.
    pub fn step(&mut self, stands: bool, strength: &Strength, now: [f64; 4], hold: &mut Option<[f64; 4]>, integral: &mut [f64; 3], dt: f64) {
        let Some(target) = hold.filter(|_| stands) else {
            *self = Rest::default();
            return;
        };
        let refused = Rest { phase: Phase::Holding { from: Some(now), for_s: 0.0 }, refusals: (self.refusals + 1).min(MOST_REFUSALS) };
        match &mut self.phase {
            Phase::Holding { from, for_s } => {
                let from = *from.get_or_insert(now);
                *for_s += dt;
                if angle_between(from, now) > STILL {
                    self.phase = Phase::Holding { from: Some(now), for_s: 0.0 };
                } else if *for_s >= STILL_S * f64::from(1u32 << self.refusals) {
                    if strength.asked >= ALL {
                        self.phase = Phase::LettingGo { from: now, give: GIVE, watched: None, for_s: 0.0 };
                    } else if strength.asked <= SPARE {
                        self.phase = Phase::LettingGo { from: now, give: strength.reach.min(GIVE), watched: None, for_s: 0.0 };
                    }
                }
            }
            Phase::LettingGo { from, give, watched, for_s } => {
                *for_s += dt;
                if *for_s >= LET_GO_S {
                    let watched = *watched.get_or_insert(now);
                    if angle_between(watched, now) > STILL {
                        *self = refused;
                        return;
                    }
                }
                if angle_between(*from, now) > *give {
                    *self = refused;
                } else if *for_s >= LET_GO_S + WATCH_S {
                    *hold = Some(now);
                    *integral = [0.0; 3];
                    self.phase = Phase::Resting;
                }
            }
            Phase::Resting => {
                if angle_between(target, now) > GIVE {
                    *self = refused;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.02;
    const AMPLE: Strength = Strength { asked: 0.1, reach: 1.0 };

    fn at(angle: f64) -> [f64; 4] {
        [(angle / 2.0).sin(), 0.0, 0.0, (angle / 2.0).cos()]
    }

    /// A vessel that keeps still, and one that goes as soon as SAS gives
    /// less than half: the first rests where it is and stays so; the second
    /// is given its torque back within the step it is seen to go, keeps
    /// what it was held at, and is tried ever more rarely.
    #[test]
    fn ctl_9_rests_what_stands_and_holds_what_falls() {
        let (mut rest, mut hold, mut integral) = (Rest::default(), Some(at(0.01)), [1.0; 3]);
        for _ in 0..(10.0 / DT) as usize {
            rest.step(true, &AMPLE, at(0.0), &mut hold, &mut integral, DT);
        }
        assert_eq!((rest.name(), rest.share(), rest.gathers()), ("resting", 1.0, false));
        assert_eq!((hold, integral), (Some(at(0.0)), [0.0; 3]));

        let (mut rest, mut hold, mut integral) = (Rest::default(), Some(at(0.01)), [1.0; 3]);
        let (mut lean, mut trials) = (0.0f64, 0);
        for _ in 0..(3600.0 / DT) as usize {
            let was = rest.name();
            rest.step(true, &AMPLE, at(lean), &mut hold, &mut integral, DT);
            trials += usize::from(was == "holding" && rest.name() == "letting_go");
            assert_ne!(rest.name(), "resting");
            lean = if rest.share() < 0.5 { lean + 0.01 * DT } else { 0.0 };
            assert!(lean <= GIVE + 0.01 * DT, "gone {lean} rad and not caught");
        }
        assert_eq!((hold, integral), (Some(at(0.01)), [1.0; 3]));
        assert!((2..=12).contains(&trials), "{trials} trials in an hour");
    }

    /// SAS does not let go of what it might not win back.
    #[test]
    fn ctl_9_lets_go_only_of_what_it_can_win_back() {
        let hour = |strength: Strength, falls: bool| {
            let (mut rest, mut hold, mut integral) = (Rest::default(), Some(at(0.0)), [0.0; 3]);
            let (mut lean, mut most, mut least_share) = (0.0f64, 0.0f64, 1.0f64);
            for _ in 0..(3600.0 / DT) as usize {
                rest.step(true, &strength, at(lean), &mut hold, &mut integral, DT);
                least_share = least_share.min(rest.share());
                lean = if falls && rest.share() < 0.5 { lean + 0.001 * DT } else { 0.0 };
                most = most.max(lean);
            }
            (rest.name(), least_share, most)
        };
        // Held with most of what there is: never tried. With all of it: the
        // ground holds it, and it rests.
        assert_eq!(hour(Strength { asked: 0.7, reach: 1.0 }, false), ("holding", 1.0, 0.0));
        assert_eq!(hour(Strength { asked: 1.0, reach: 1e-5 }, false).0, "resting");
        // Weak for its inertia: caught within its reach.
        let (_, tried, most) = hour(Strength { asked: 0.1, reach: 2e-4 }, true);
        assert!(tried < 0.5 && most < 2.5e-4, "let go to {tried}, gone {most} rad");
    }

    /// Rocking, off the ground or under thrust, SAS holds in full.
    #[test]
    fn ctl_9_a_moving_vessel_is_held_in_full() {
        let (mut rest, mut hold, mut integral) = (Rest::default(), Some(at(0.0)), [0.0; 3]);
        for i in 0..5000 {
            let t = i as f64 * DT;
            rest.step(true, &AMPLE, at(0.002 * (4.0 * t).sin()), &mut hold, &mut integral, DT);
            assert_eq!((rest.name(), rest.share()), ("holding", 1.0));
        }
        for _ in 0..5000 {
            rest.step(false, &AMPLE, at(0.0), &mut hold, &mut integral, DT);
            assert_eq!((rest.name(), rest.share()), ("holding", 1.0));
        }
    }
}
