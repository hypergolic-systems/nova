//! What the runner decides by itself: when to stage, and how fast to let the
//! clock run. Pure.

/// How long a stage may take to show its thrust, s. The server lights an
/// engine in the tick its stage fires, so this is long past any hope; and it
/// is before the autopilot gives up on the engines (5 s), whose fault would
/// say less of what went wrong.
pub const LIGHTS_WITHIN_S: f64 = 3.0;

/// A stage that has less than this share of a burn left in it is not begun
/// on: the burn would be timed by the thrust of a stage that gives next to
/// none of it. What is thrown away is at most this share of the burn, and
/// the run's result says how much it was.
pub const NEARLY_DRY: f64 = 0.05;

/// Real time begins this long before what is warped to, s: the vessel is off
/// its rails and pointed again by then.
pub const REAL_TIME_S: f64 = 10.0;

/// What the engines lit now still give, by the server's figures (which leave
/// out whether anybody can command them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lit {
    /// m/s, to the moment the next stage would fire: when the tanks it drops
    /// are dry, whatever an engine above them that is lit as well has left.
    pub delta_v: f64,
    /// What they give the vessel at full throttle now, m/s².
    pub acceleration: f64,
}

/// What is left to burn in a stage that gives no thrust, m/s: `None` if it
/// is dry. No thrust is not the same as no propellant: a vessel nobody can
/// command, or one whose simulation failed, has none either, and staging
/// would throw away what it holds.
///
/// Dry is with less than one `tick` (s) of full thrust left. The server
/// burns and is flown in whole ticks, so less than that is not something a
/// burn could have been given; and it is far above what rounding leaves in
/// the figures, which are worked out to the event that empties the tank.
///
/// With engines of two stages lit together it speaks for the lower one's
/// tanks alone. That is the question here: those are what staging drops, and
/// the engine above keeps its own.
pub fn unburnt(lit: Option<Lit>, tick: f64) -> Option<f64> {
    lit.filter(|l| l.delta_v > l.acceleration * tick).map(|l| l.delta_v)
}

/// Stages once for each stage run dry, and says when that did not help.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stager {
    /// When it staged, until thrust has been seen since.
    fired: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    Nothing,
    Stage,
    /// It staged, and nothing burns.
    NothingLit,
}

impl Stager {
    /// What to do at `ut`. `thrust`: the vessel has thrust to give. `next`:
    /// the next stage is wanted. Once it has staged, only thrust ends the
    /// wait for the new engine: that `next` is no longer said may be only
    /// that the burn is just beginning, and the autopilot takes a moment to
    /// miss the thrust.
    pub fn step(&mut self, ut: f64, thrust: bool, next: bool) -> Now {
        if thrust {
            self.fired = None;
        }
        match self.fired {
            Some(at) if ut - at > LIGHTS_WITHIN_S => Now::NothingLit,
            Some(_) => Now::Nothing,
            None if next => {
                self.fired = Some(ut);
                Now::Stage
            }
            None => Now::Nothing,
        }
    }
}

/// How many stages to fire so that something burns, from the thrust each
/// gives as it fires: up to and with the first that gives any (a decoupler
/// may have a stage of its own below its engine's). `None` if none does:
/// what is left (a parachute) is not for this.
pub fn stages_to_fire(thrusts: &[f64]) -> Option<usize> {
    thrusts.iter().position(|t| *t > 0.0).map(|i| i + 1)
}

/// Whether to stage before a burn of `needed` m/s: the stage that burns now
/// has `left` m/s, `None` if none is lit, and `more` says whether another
/// can take over.
pub fn stage_first(left: Option<f64>, needed: f64, more: bool) -> bool {
    more && left.is_none_or(|left| left < NEARLY_DRY * needed)
}

/// The rates a player has (KSP's), above real time those that put vessels on
/// rails.
const RATES: [f64; 8] = [1.0, 5.0, 10.0, 50.0, 100.0, 1_000.0, 10_000.0, 100_000.0];
/// The slowest rate that puts a vessel on rails; below it the server's
/// physics runs faster.
pub const SLOWEST_ON_RAILS: f64 = 10.0;
/// A tick covers at most this share of the time left, so that none passes
/// the end, and the clock slows step by step on the way there.
const SHARE: f64 = 0.05;

/// The rate to run at with `left` s to go, in steps of `tick` s.
pub fn rate(left: f64, tick: f64) -> f64 {
    RATES.into_iter().filter(|r| r * tick <= SHARE * left).fold(1.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: f64 = 0.02;

    /// `spent` goes on for some steps after a stage: it is fired once.
    #[test]
    fn a_dry_stage_is_fired_once_and_the_next_one_again() {
        let mut s = Stager::default();
        assert_eq!(s.step(0.0, true, false), Now::Nothing);
        assert_eq!(s.step(1.0, false, true), Now::Stage);
        for i in 1..20 {
            assert_eq!(s.step(1.0 + i as f64 * TICK, false, true), Now::Nothing);
        }
        assert_eq!(s.step(1.4, true, false), Now::Nothing);
        assert_eq!(s.step(9.0, false, true), Now::Stage);
    }

    #[test]
    fn a_stage_that_lights_nothing_is_said_to() {
        let mut s = Stager::default();
        assert_eq!(s.step(1.0, false, true), Now::Stage);
        let mut ut = 1.0;
        let said = loop {
            ut += TICK;
            match s.step(ut, false, true) {
                Now::Nothing => assert!(ut < 60.0, "it waits for ever"),
                other => break other,
            }
        };
        assert_eq!(said, Now::NothingLit);
        assert!((ut - 1.0 - LIGHTS_WITHIN_S).abs() <= 2.0 * TICK, "after {} s", ut - 1.0);
    }

    /// Fired while the vessel waits to burn, and the burn begins before the
    /// 3 s are over: for a moment nobody misses the thrust, and then it is
    /// missed. The stage after it must not be fired for that.
    #[test]
    fn a_stage_that_lights_nothing_as_a_burn_begins_is_not_followed_by_another() {
        let mut s = Stager::default();
        assert_eq!(s.step(1.0, false, true), Now::Stage);
        let mut ut = 1.0;
        while ut < 1.0 + LIGHTS_WITHIN_S {
            ut += TICK;
            let missed = !(2.0..2.3).contains(&ut);
            let said = s.step(ut, false, missed);
            assert!(said != Now::Stage, "it staged again at {ut:.2} s");
        }
        assert_eq!(s.step(ut + TICK, false, true), Now::NothingLit);
    }

    /// A stage fired early, with thrust still there: the next one is lit at
    /// once, and may be fired past in its turn.
    #[test]
    fn a_stage_dropped_nearly_dry_is_fired_once() {
        let mut s = Stager::default();
        assert_eq!(s.step(1.0, true, true), Now::Stage);
        assert_eq!(s.step(1.02, true, false), Now::Nothing);
        assert_eq!(s.step(9.0, false, true), Now::Stage);
    }

    /// 20 m/s² for a tick of 0.02 s is 0.4 m/s.
    #[test]
    fn a_stage_without_thrust_is_dry_only_with_nothing_left() {
        let lit = |delta_v| Some(Lit { delta_v, acceleration: 20.0 });
        assert_eq!(unburnt(None, TICK), None, "nothing lit has anything to burn");
        assert_eq!(unburnt(lit(0.39), TICK), None);
        assert_eq!(unburnt(lit(0.41), TICK), Some(0.41));
        assert_eq!(unburnt(lit(2_000.0), TICK), Some(2_000.0));
    }

    #[test]
    fn stages_are_fired_down_to_the_next_engine_and_no_further() {
        assert_eq!(stages_to_fire(&[200e3, 60e3]), Some(1));
        assert_eq!(stages_to_fire(&[0.0, 60e3, 60e3]), Some(2));
        assert_eq!(stages_to_fire(&[0.0]), None, "a parachute is not fired for want of thrust");
        assert_eq!(stages_to_fire(&[]), None);
    }

    #[test]
    fn a_burn_is_not_begun_on_a_stage_nearly_dry() {
        assert!(stage_first(None, 800.0, true), "nothing is lit");
        assert!(stage_first(Some(30.0), 800.0, true));
        assert!(!stage_first(Some(100.0), 800.0, true));
        assert!(!stage_first(Some(30.0), 40.0, true), "it is enough for most of this one");
        assert!(!stage_first(Some(30.0), 800.0, false), "there is nothing better");
    }

    /// However far off, the clock ends at the moment, not past it by more
    /// than a tick of real time, and in few ticks (the last here is as long
    /// as the Mun takes for 28 rounds, longer than any coast of a mission).
    #[test]
    fn a_warp_ends_where_it_is_asked_to() {
        for far in [0.5, 7.0, 300.0, 6.0e3, 4.0e5, 4.0e6] {
            let (mut left, mut ticks): (f64, usize) = (far, 0);
            while left > 0.0 {
                left -= rate(left, TICK) * TICK;
                ticks += 1;
            }
            assert!(left > -TICK - 1e-9, "{far} s: passed by {} s", -left);
            assert!(ticks < 5_000, "{far} s took {ticks} ticks");
        }
    }
}
