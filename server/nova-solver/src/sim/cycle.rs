//! Cycle skipping (spec §6.5): when a vessel's external conditions repeat
//! with a period and its state repeats with them, or moves by a constant
//! amount each period, pass over whole periods in one step.
//!
//! ## When it applies
//!
//! Periodicity is not guessed. It is taken from the periodic schedules the
//! caller registered ([`Sim::schedule_periodic`]): skipping is considered
//! only when every periodic schedule has the same period `P`, and only up
//! to the *horizon* — the end of the advance call, the next one-off
//! scheduled action, or the next trajectory event, whichever is first.
//! Watches (and so hysteresis controllers) are part of the pattern and do
//! not limit the horizon.
//!
//! ## Detection
//!
//! Period boundaries are placed at the phase furthest from every periodic
//! action, so that no scheduled action sits on a boundary. Each period is
//! then simulated in full, event by event, and recorded. Two consecutive
//! periods *match* when
//!
//! 1. they have the same events: the same causes in the same order, at the
//!    same time within the period (to [`TIME_MATCH`]·P), setting the same
//!    rates and activities (to [`RATE_MATCH`], relative);
//! 2. the discrete state at their ends is equal: every demand, condition,
//!    limit and held trajectory value, and which stores sit on a boundary;
//! 3. every store's change over the period is the same in both, to
//!    [`LEVEL_MATCH`] of its capacity.
//!
//! ## Why a matched pattern continues
//!
//! Activities depend on levels only through which stores are empty or
//! full. Store rates depend on levels through the split (R5), which is
//! proportional. So the pattern continues exactly as long as no store
//! changes side of a boundary or a watched level, *and* the splits do not
//! move. For each connected part of each resource, one of these must hold
//! or the part blocks the skip:
//!
//! - no store in it drifts (its state repeats: the same split every
//!   period);
//! - exactly one store in it moved at all during the period (nothing to
//!   split);
//! - no store in it charged, and at every solve in the period the
//!   discharging stores drained in exact proportion to their levels (then
//!   their ratios are the same every period, and so is the split); or the
//!   mirror image for charging and free capacity;
//! - stores in it both charged and discharged, always in proportion, and
//!   every store that moved started and ended the period at the same fill fraction
//!   (then both splits are in proportion to capacity and the fractions
//!   stay equal).
//!
//! A part whose stores both charge and discharge from unequal fill
//! fractions and drift is the case this does not handle: there the change
//! per period is not constant (the fractions converge), detection sees
//! that, and the span is simulated event by event.
//!
//! Stores that were set exactly during the period (emptied, filled, or
//! stopped at a watched level) are *pinned*: their state is reset each
//! period, their change per period is taken as exactly zero, and they
//! carry no error forward. Every other store moves by its measured change
//! per period.
//!
//! ## How far
//!
//! A drifting store limits the number of periods: its recorded low and
//! high water marks, moved by `n` periods of drift, must stay clear of
//! zero, of capacity, and of every watched level on it. A watch on a total
//! ([`Sim::watch_total`]) limits it the same way, the total's marks taken
//! as the sums of its members' and its drift as the sum of theirs; whether
//! such a watch is spent is part of the discrete state that must repeat. One period of
//! margin is kept. The periods beyond are simulated event by event, which
//! is where a tank that runs out in period 40 of 1,000 is caught: periods
//! 3 to about 38 are skipped, the rest are simulated until the pattern
//! that follows has been seen twice, and skipping resumes on that.
//!
//! ## Tolerance (invariant 13)
//!
//! A skip of `n` periods moves each unpinned store by `n` times a drift
//! that is measured over one simulated period. The measurement is good to
//! the rounding of the event times, about `rate × ulp(t)`, so after `n`
//! periods a store can differ from event-by-event simulation by about
//! `n × ulp(t) × rate` (a few 1e-8 of capacity for a year of orbits), and
//! by construction by no more than `n ×` [`LEVEL_MATCH`] `× capacity`. The
//! tests hold the difference to 1e-6 of capacity and report what is seen.

use super::*;

/// Two events are at the same phase if within this fraction of the period.
pub const TIME_MATCH: f64 = 1e-9;
/// Two rates or activities are the same if within this, relative.
pub const RATE_MATCH: f64 = 1e-9;
/// Two periods change a store by the same amount if within this fraction
/// of its capacity.
pub const LEVEL_MATCH: f64 = 1e-10;
/// Drain or fill rates count as proportional to level (or free capacity)
/// if the fractional rates agree to this, relative.
const PROPORTIONAL: f64 = 1e-9;

/// One fully simulated period.
pub(super) struct Recorder {
    start: f64,
    level_start: Vec<f64>,
    level_end: Vec<f64>,
    vented_start: Vec<f64>,
    vented_end: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    /// Set exactly during the period.
    pinned: Vec<bool>,
    charged: Vec<bool>,
    discharged: Vec<bool>,
    /// Per part: a solve at which discharge (0) or charge (1) was not
    /// proportional.
    uneven: [Vec<bool>; 2],
    events: Vec<Event>,
    demands: Vec<f64>,
    conditions: Vec<f64>,
    limits: Vec<f64>,
    held: Vec<f64>,
    boundary: Vec<(bool, bool)>,
    /// Which watches on a total are spent (fired, not yet turned back).
    spent: Vec<bool>,
}

impl Recorder {
    fn start(sim: &Sim) -> Recorder {
        let ns = sim.seg.len();
        let levels: Vec<f64> = (0..ns).map(|i| sim.level_at_unchecked(i, sim.now)).collect();
        let mut rec = Recorder {
            start: sim.now,
            lo: levels.clone(),
            hi: levels.clone(),
            level_start: levels,
            level_end: Vec::new(),
            vented_start: (0..ns).map(|i| sim.vented(StoreId(i))).collect(),
            vented_end: Vec::new(),
            pinned: vec![false; ns],
            charged: vec![false; ns],
            discharged: vec![false; ns],
            uneven: [vec![false; sim.solver.parts()], vec![false; sim.solver.parts()]],
            events: Vec::new(),
            demands: Vec::new(),
            conditions: Vec::new(),
            limits: Vec::new(),
            held: Vec::new(),
            boundary: Vec::new(),
            spent: Vec::new(),
        };
        rec.rates(sim);
        rec
    }

    pub(super) fn level(&mut self, i: usize, level: f64) {
        self.lo[i] = self.lo[i].min(level);
        self.hi[i] = self.hi[i].max(level);
    }

    pub(super) fn pin(&mut self, i: usize) {
        self.pinned[i] = true;
    }

    pub(super) fn event(&mut self, event: &Event) {
        self.events.push(event.clone());
    }

    /// Note the rates in force (at the start and after every solve).
    pub(super) fn rates(&mut self, sim: &Sim) {
        let parts = sim.solver.parts();
        // Smallest and largest fractional rate per part, each direction.
        let mut span = [vec![(f64::INFINITY, 0.0f64); parts], vec![(f64::INFINITY, 0.0f64); parts]];
        for i in 0..sim.seg.len() {
            if sim.vent[i] {
                continue;
            }
            let s = &sim.seg[i];
            let part = sim.solver.part_of_store(StoreId(i));
            let level = sim.level_at_unchecked(i, sim.now);
            for (k, rate, weight) in [(0, s.discharge, level), (1, s.charge, sim.cap[i] - level)] {
                if rate > 0.0 {
                    if k == 0 {
                        self.discharged[i] = true;
                    } else {
                        self.charged[i] = true;
                    }
                    let f = if weight > 0.0 { rate / weight } else { f64::INFINITY };
                    let e = &mut span[k][part];
                    e.0 = e.0.min(f);
                    e.1 = e.1.max(f);
                }
            }
        }
        for k in 0..2 {
            for part in 0..parts {
                let (lo, hi) = span[k][part];
                if hi > lo * (1.0 + PROPORTIONAL) {
                    self.uneven[k][part] = true;
                }
            }
        }
    }

    fn finish(&mut self, sim: &Sim) {
        let ns = sim.seg.len();
        self.level_end = (0..ns).map(|i| sim.level_at_unchecked(i, sim.now)).collect();
        for i in 0..ns {
            let level = self.level_end[i];
            self.level(i, level);
        }
        self.vented_end = (0..ns).map(|i| sim.vented(StoreId(i))).collect();
        let problem = sim.solver.problem();
        self.demands = problem.processes.iter().map(|p| p.demand).collect();
        self.demands.extend(&sim.base);
        self.conditions = sim.conditions.iter().map(|c| c.value).collect();
        self.limits = problem.limits.iter().map(|l| l.max).collect();
        self.held = sim.drivers.iter().map(|d| d.held).collect();
        self.boundary =
            (0..ns).map(|i| (self.level_end[i] == 0.0, self.level_end[i] == sim.cap[i])).collect();
        self.spent = sim.watches.iter().map(|w| w.spent).collect();
    }
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= RATE_MATCH * a.abs().max(b.abs())
}

fn same_events(a: &Recorder, b: &Recorder, period: f64) -> bool {
    if a.events.len() != b.events.len() {
        return false;
    }
    let slack = TIME_MATCH * period + 2.0 * window(b.start + period);
    a.events.iter().zip(&b.events).all(|(x, y)| {
        ((x.time - a.start) - (y.time - b.start)).abs() <= slack
            && x.causes == y.causes
            && x.stores.len() == y.stores.len()
            && x.processes.len() == y.processes.len()
            && x.stores.iter().zip(&y.stores).all(|(s, r)| {
                s.store == r.store && close(s.discharge, r.discharge) && close(s.charge, r.charge)
            })
            && x.processes.iter().zip(&y.processes).all(|(p, q)| {
                p.process == q.process && p.demand == q.demand && close(p.activity, q.activity)
            })
    })
}

struct Plan {
    periods: u64,
    /// Change per period of each store's level, and of each vent's total.
    delta: Vec<f64>,
    vented: Vec<f64>,
}

impl Sim {
    /// The period shared by every periodic schedule, if there is one.
    fn common_period(&self) -> Option<f64> {
        let mut period = None;
        for s in self.schedules.iter().filter(|s| s.alive) {
            if let When::Periodic { period: p, .. } = s.when {
                match period {
                    None => period = Some(p),
                    Some(q) if q == p => {}
                    Some(_) => return None,
                }
            }
        }
        period
    }

    /// The time of the next thing that is not part of a periodic pattern.
    fn next_aperiodic(&self) -> f64 {
        let mut t = f64::INFINITY;
        for s in self.schedules.iter().filter(|s| s.alive) {
            if let When::Once(at) = s.when {
                t = t.min(at);
            }
        }
        for d in &self.drivers {
            if let Some(c) = d.next {
                t = t.min(c.time);
            }
        }
        t
    }

    /// An offset from now, within one period, that is as far as possible
    /// from every periodic action.
    fn quiet_phase(&self, period: f64) -> f64 {
        let mut phases: Vec<f64> = self
            .schedules
            .iter()
            .filter(|s| s.alive && matches!(s.when, When::Periodic { .. }))
            .map(|s| (s.time() - self.now).rem_euclid(period))
            .collect();
        phases.sort_by(f64::total_cmp);
        let mut best = (0.0f64, 0.0f64);
        for (k, &p) in phases.iter().enumerate() {
            let next = if k + 1 < phases.len() { phases[k + 1] } else { phases[0] + period };
            if next - p > best.0 {
                best = (next - p, p + 0.5 * (next - p));
            }
        }
        best.1.rem_euclid(period)
    }

    /// Advance towards `t_end`, skipping periods where the pattern allows.
    /// Leaves the remainder (less than a few periods) to the caller.
    /// Returns `false` if `sink` requested an early stop.
    pub(super) fn advance_cycles(
        &mut self,
        t_end: f64,
        sink: &mut dyn FnMut(&Event) -> bool,
        out: &mut Advance,
    ) -> Result<bool, SimError> {
        loop {
            if self.now >= t_end {
                return Ok(true);
            }
            let Some(period) = self.common_period() else { return Ok(true) };
            let horizon = t_end.min(self.next_aperiodic());
            if horizon - self.now < 4.0 * period {
                if horizon >= t_end {
                    return Ok(true);
                }
                // Too close to something aperiodic: simulate past it.
                if !self.run_until(horizon.max(self.now), sink, out)? {
                    return Ok(false);
                }
                if self.next_aperiodic() <= self.now {
                    // It did not go away (it cannot, but do not spin).
                    return Ok(true);
                }
                continue;
            }
            let origin = self.now + self.quiet_phase(period);
            if !self.run_until(origin, sink, out)? {
                return Ok(false);
            }
            let mut index = 0u64;
            let mut previous: Option<Recorder> = None;
            loop {
                let horizon = t_end.min(self.next_aperiodic());
                let end = origin + (index + 1) as f64 * period;
                // Worth recording only if a period could then be skipped.
                if end + period > horizon {
                    break;
                }
                self.rec = Some(Recorder::start(self));
                let result = self.run_until(end, sink, out);
                let mut rec = self.rec.take().expect("recorder in place");
                if !result? {
                    return Ok(false);
                }
                rec.finish(self);
                self.stats.recorded_periods += 1;
                index += 1;
                if let Some(prev) = &previous {
                    let room = ((horizon - self.now) / period).floor();
                    if let Some(plan) = self.plan(prev, &rec, period, room) {
                        index += plan.periods;
                        let to = origin + index as f64 * period;
                        let event = self.skip(&plan, to, period);
                        out.skipped_periods += plan.periods;
                        if !sink(&event) {
                            return Ok(false);
                        }
                    }
                }
                previous = Some(rec);
            }
        }
    }

    /// If `b` repeats `a`, how many periods can be skipped and by how much
    /// each store moves per period.
    fn plan(&self, a: &Recorder, b: &Recorder, period: f64, room: f64) -> Option<Plan> {
        if !(room >= 1.0) || !same_events(a, b, period) {
            return None;
        }
        if a.demands != b.demands
            || a.conditions != b.conditions
            || a.limits != b.limits
            || a.held != b.held
            || a.boundary != b.boundary
            || a.spent != b.spent
        {
            return None;
        }
        let ns = self.seg.len();
        let mut delta = vec![0.0f64; ns];
        let mut drifting = vec![false; ns];
        for i in 0..ns {
            if self.vent[i] {
                continue;
            }
            // The second term is the rounding of event times: a store that
            // sweeps its capacity in a period gains about `capacity ×
            // ulp(now) / period` of noise per period.
            let tol = self.cap[i] * (LEVEL_MATCH + 16.0 * f64::EPSILON * (self.now.abs() / period));
            let d = b.level_end[i] - b.level_start[i];
            let before = a.level_end[i] - a.level_start[i];
            if (d - before).abs() > tol {
                return None;
            }
            if b.pinned[i] || !(b.charged[i] || b.discharged[i]) {
                // Reset every period, or never moved.
                if d.abs() > 10.0 * tol {
                    return None;
                }
                continue;
            }
            delta[i] = d;
            drifting[i] = d.abs() > tol;
        }

        // Splits must not depend on the levels that drift.
        let parts = self.solver.parts();
        let mut movers = vec![0usize; parts];
        let mut any = [vec![false; parts], vec![false; parts]];
        // Smallest and largest fill fraction among each part's movers, at
        // the start and at the end of the period.
        let mut fill = vec![(f64::INFINITY, f64::NEG_INFINITY); parts];
        let mut fill_end = vec![(f64::INFINITY, f64::NEG_INFINITY); parts];
        for i in 0..ns {
            if self.vent[i] || !(b.charged[i] || b.discharged[i]) {
                continue;
            }
            let part = self.solver.part_of_store(StoreId(i));
            movers[part] += 1;
            any[0][part] |= b.discharged[i];
            any[1][part] |= b.charged[i];
            let f = b.level_start[i] / self.cap[i];
            fill[part] = (fill[part].0.min(f), fill[part].1.max(f));
            let f = b.level_end[i] / self.cap[i];
            fill_end[part] = (fill_end[part].0.min(f), fill_end[part].1.max(f));
        }
        for i in (0..ns).filter(|&i| drifting[i]) {
            let part = self.solver.part_of_store(StoreId(i));
            let alone = movers[part] == 1;
            let even = !b.uneven[0][part] && !b.uneven[1][part];
            let drain_only = !any[1][part] && even;
            let fill_only = !any[0][part] && even;
            let level = fill[part].1 - fill[part].0 <= PROPORTIONAL
                && fill_end[part].1 - fill_end[part].0 <= PROPORTIONAL;
            if !(alone || drain_only || fill_only || (even && level)) {
                return None;
            }
        }

        // How many periods before a drifting store meets a boundary or a
        // watched level.
        let mut periods = room;
        for i in 0..ns {
            let d = delta[i];
            if d == 0.0 {
                continue;
            }
            let (lo, hi) = (b.lo[i], b.hi[i]);
            let mut below = 0.0f64;
            let mut above = self.cap[i];
            for &w in &self.watches_of_store[i] {
                let watch = &self.watches[w];
                if !watch.alive || !watch.members.is_empty() {
                    continue;
                }
                if watch.level < lo {
                    below = below.max(watch.level);
                } else if watch.level > hi {
                    above = above.min(watch.level);
                } else {
                    // Inside the range the store already sweeps.
                    return None;
                }
            }
            let n = if d < 0.0 { (lo - below) / -d } else { (above - hi) / d };
            // One period of margin, and never onto the limit itself.
            periods = periods.min((n - 1.0).floor());
        }
        // A watch on a total: the total moves by the sum of its members'
        // drifts each period, and must stay clear of the watched level.
        // The total's own low and high water marks are not recorded; the
        // sums of its members' marks bound them.
        for watch in self.watches.iter().filter(|w| w.alive && !w.members.is_empty()) {
            let d: f64 = watch.members.iter().map(|&i| delta[i]).sum();
            if d == 0.0 {
                // The total repeats exactly: so does the watch's firing.
                continue;
            }
            let lo: f64 = watch.members.iter().map(|&i| b.lo[i]).sum();
            let hi: f64 = watch.members.iter().map(|&i| b.hi[i]).sum();
            let n = if watch.level < lo && d < 0.0 {
                (lo - watch.level) / -d
            } else if watch.level > hi && d > 0.0 {
                (watch.level - hi) / d
            } else if watch.level < lo || watch.level > hi {
                // Drifting away from it.
                continue;
            } else {
                return None;
            };
            periods = periods.min((n - 1.0).floor());
        }
        if !(periods >= 1.0) {
            return None;
        }
        let vented = (0..ns).map(|i| b.vented_end[i] - b.vented_start[i]).collect();
        Some(Plan { periods: periods as u64, delta, vented })
    }

    /// Move the clock to `to`, `plan.periods` periods on.
    fn skip(&mut self, plan: &Plan, to: f64, period: f64) -> Event {
        let n = plan.periods as f64;
        let mut stores = Vec::new();
        for i in 0..self.seg.len() {
            if self.vent[i] {
                let charge = self.seg[i].charge;
                self.vented[i] += charge * (self.now - self.seg[i].t0) + n * plan.vented[i];
                self.seg[i].t0 = to;
                continue;
            }
            let moving = self.seg[i].net() != 0.0;
            if !moving && plan.delta[i] == 0.0 {
                continue;
            }
            let level =
                (self.level_at_unchecked(i, self.now) + n * plan.delta[i]).clamp(0.0, self.cap[i]);
            self.reanchor(i, to, level);
            if plan.delta[i] != 0.0 {
                stores.push(StoreChange {
                    store: StoreId(i),
                    level,
                    discharge: self.seg[i].discharge,
                    charge: self.seg[i].charge,
                });
            }
        }
        for s in self.schedules.iter_mut().filter(|s| s.alive) {
            if let When::Periodic { k, .. } = &mut s.when {
                *k += plan.periods;
            }
        }
        self.rebuild_heap();
        self.now = to;
        self.stats.skipped_periods += plan.periods;
        self.stats.skips += 1;
        Event {
            time: to,
            causes: vec![Cause::CycleSkip { periods: plan.periods, period }],
            stores,
            processes: Vec::new(),
        }
    }
}
