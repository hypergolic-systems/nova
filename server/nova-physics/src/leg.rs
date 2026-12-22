//! A landing leg's strut (specs/design/landing-legs.md): what slides along
//! one line in a housing that is part of the vessel's rigid body, with a
//! foot at its end.
//!
//! The strut has no mass of its own in the motion: what the ground does to
//! the foot the leg passes on to the body whole, and along its axis that is
//! what its spring, its damper and its stop give at that speed. So the
//! strut's speed is one more unknown of the vessel's one contact problem
//! (`contact`), whose function gets for each leg the integral of that force
//! over the speed: the force only rises with the speed, so the function
//! stays convex, all legs and all other points are solved at once, and the
//! leg takes energy out or stores it but never makes any.
//!
//! Positions of the strut are how far it is up its axis from fully
//! extended, m: `short` where it would be with no load (0 once the leg is
//! out, more while its motor has it on the way), `up` where it is.

use crate::V3;

/// Over how much of its first travel a strut takes up its preload, m: what
/// a housing's stop gives, and what keeps the force one that rises.
const SEAT_M: f64 = 0.005;

/// A leg of a part, in the part's frame, with where it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct LegSpec {
    /// The middle of the foot's sole with the leg out and unloaded.
    pub foot: V3,
    /// The way the foot is pushed in, unit.
    pub up: V3,
    /// Convex hull of what slides, where it is with the leg out and
    /// unloaded, the foot's sole its lowest point.
    pub strut: Vec<V3>,
    /// Convex hulls of what does not, once the leg has swung out. (The
    /// part's own are those of the leg folded.)
    pub housing: Vec<Vec<V3>>,
    /// How far the strut can be pushed in.
    pub travel_m: f64,
    /// Its spring is held in at this load: under less the strut stays out.
    /// Beyond it the spring gives by its stiffness.
    pub preload_n: f64,
    pub spring_n_m: f64,
    /// Damping of the strut going in, and coming out.
    pub damping_in_n_s_m: f64,
    pub damping_out_n_s_m: f64,
    /// The most the leg bears along its axis, and how far beyond its travel
    /// its stop gives at that before it breaks.
    pub strength_n: f64,
    pub stop_m: f64,
    /// It has swung out and stands on what it meets; else it is folded, as
    /// the part's own hulls are.
    pub out: bool,
    pub short_m: f64,
    pub up_m: f64,
}

/// What a leg's motor does in the next step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegDrive {
    pub part: usize,
    pub out: bool,
    /// Where the strut would be with no load at the step's start, and how
    /// fast that moves (negative: extending).
    pub short_m: f64,
    pub rate_m_s: f64,
    /// How far in its foot may be found by the ground as it swings out, m:
    /// what the motor can press the spring by. With less room than that the
    /// leg does not come out.
    pub give_m: f64,
}

/// What a leg did in the last step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LegReport {
    pub part: usize,
    pub out: bool,
    pub up_m: f64,
    /// What it bore along its axis, the step's mean.
    pub load_n: f64,
    /// Its foot (or its strut) is on the ground.
    pub down: bool,
    /// What the ground did to its foot over the step, world, N.
    pub force: V3,
}

/// A leg on its vessel, body axes.
#[derive(Clone, Debug)]
pub(crate) struct Leg {
    pub part: usize,
    pub spec: LegSpec,
    pub foot: V3,
    pub axis: V3,
    pub out: bool,
    pub short: f64,
    pub rate: f64,
    pub up: f64,
    /// It is against another vessel: a solid part, for as long.
    pub held: bool,
    /// Where it was at the substep's start.
    start: f64,
    /// What the ground gave the foot in the step: the impulse, N·s, and its
    /// moment about the foot, N·m·s, body axes.
    pub impulse: V3,
    pub moment: V3,
    pub down: bool,
}

impl Leg {
    pub fn new(part: usize, spec: LegSpec, pose: (V3, crate::Q)) -> Leg {
        let axis = (pose.1 * spec.up).normalize_or_zero();
        let foot = pose.0 + pose.1 * spec.foot;
        let (out, short, up) = (spec.out, spec.short_m, spec.up_m);
        Leg { part, spec, foot, axis, out, short, rate: 0.0, up, held: false, start: up, impulse: V3::ZERO, moment: V3::ZERO, down: false }
    }

    /// Its strut moves by itself in a step.
    pub fn slides(&self) -> bool {
        self.out && !self.held
    }

    /// Where its strut is, from where it is drawn (fully extended).
    pub fn shift(&self) -> V3 {
        if self.out {
            self.axis * self.up
        } else {
            V3::ZERO
        }
    }

    pub fn begin_step(&mut self) {
        (self.impulse, self.moment, self.down) = (V3::ZERO, V3::ZERO, false);
        self.start = self.up;
    }

    /// The furthest up its travel lets the strut go when it would stand at
    /// `short` with no load. (On its way out it starts drawn in further
    /// than its travel: solid until the motor has it within.)
    fn top(&self, short: f64) -> f64 {
        self.spec.travel_m.max(short)
    }

    /// Pressed through its stop.
    pub fn through(&self) -> bool {
        self.out && self.up > self.top(self.short) + self.spec.stop_m
    }

    /// A substep of `h` begins.
    pub fn begin(&mut self) {
        self.start = self.up;
    }

    /// It is over.
    pub fn end(&mut self, h: f64) {
        self.short = (self.short + self.rate * h).max(0.0);
    }

    /// The strut in the substep now begun, for a vessel of `stiff` (what a
    /// rigid constraint gives, N·s for each m/s).
    pub fn slide(&self, h: f64, stiff: f64) -> Slide {
        let short = (self.short + self.rate * h).max(0.0);
        let rate = (short - self.short) / h;
        Slide {
            h,
            stiff,
            preload: self.spec.preload_n,
            spring: self.spec.spring_n_m,
            damping: (self.spec.damping_in_n_s_m, self.spec.damping_out_n_s_m),
            strength: self.spec.strength_n,
            pressed: self.start - self.short,
            rate,
            least: (short - self.start) / h,
            // Past its travel it has given way and does not spring back.
            most: (self.top(short) - self.start).max(0.0) / h,
            speed: 0.0,
        }
    }

    /// How fast it moves with nothing on its foot.
    pub fn free(&self, h: f64) -> f64 {
        self.slide(h, 0.0).free()
    }

    /// The substep's end for a strut that moved at `speed` in it.
    pub fn moved(&mut self, speed: f64, h: f64) {
        self.up = (self.start + speed * h).max((self.short + self.rate * h).max(0.0));
    }

    /// The step with nothing on the foot, over `n` substeps of `h`.
    pub fn relax(&mut self, h: f64, n: usize) {
        for _ in 0..n {
            self.begin();
            if self.slides() {
                self.moved(self.free(h), h);
            }
            self.end(h);
        }
    }

    pub fn load_n(&self, dt: f64) -> f64 {
        self.impulse.dot(self.axis) / dt
    }
}

/// A strut's speed up its axis as an unknown of the contact problem.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slide {
    h: f64,
    stiff: f64,
    preload: f64,
    spring: f64,
    damping: (f64, f64),
    strength: f64,
    /// How far its spring is pressed at the substep's start, m.
    pressed: f64,
    /// How fast where it would be with no load moves.
    rate: f64,
    /// Its bounds: out to its length, in to its stop.
    least: f64,
    most: f64,
    pub speed: f64,
}

impl Slide {
    fn free(&self) -> f64 {
        let (h, out, x) = (self.h, self.damping.1, self.pressed.max(0.0));
        let mut y = -(self.preload + self.spring * x) / (self.spring * h + out).max(1e-300);
        if x + h * y < SEAT_M {
            let k = self.spring + self.preload / SEAT_M;
            y = -k * x / (k * h + out).max(1e-300);
        }
        (self.rate + y).max(self.least)
    }

    /// The impulse the leg resists with at `speed` over the substep, and how
    /// it rises with the speed.
    pub fn resists(&self, speed: f64) -> (f64, f64) {
        let y = speed - self.rate;
        let c = if y > 0.0 { self.damping.0 } else { self.damping.1 };
        let mut force = (self.spring * (self.pressed + self.h * y) + c * y) * self.h;
        let mut rise = (self.spring * self.h + c) * self.h;
        let seated = (self.pressed + self.h * y) / SEAT_M;
        if seated > 0.0 {
            force += self.preload * self.h * seated.min(1.0);
            if seated < 1.0 {
                rise += self.preload / SEAT_M * self.h * self.h;
            }
        }
        let past = speed - self.most;
        if past > 0.0 {
            force += self.stiff * past;
            rise += self.stiff;
        }
        if force > self.strength * self.h {
            (force, rise) = (self.strength * self.h, 0.0);
        }
        let short = self.least - speed;
        if short > 0.0 {
            force -= self.stiff * short;
            rise += self.stiff;
        }
        (force, rise)
    }
}
