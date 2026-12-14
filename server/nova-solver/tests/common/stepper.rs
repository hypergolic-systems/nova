//! A reference time stepper, independent of `nova_solver::sim`: solve from
//! scratch with the oracle, step every level to the next boundary or
//! scheduled change, snap, repeat. It keeps no segments, forecasts nothing
//! beyond the next step, accumulates levels by addition, and re-solves the
//! whole problem every step.
#![allow(dead_code)]

use nova_solver::{Problem, ProcessId, Solution};

pub struct Stepper {
    pub problem: Problem,
    pub t: f64,
    /// `(time, process, demand)`, sorted by time.
    pub schedule: Vec<(f64, ProcessId, f64)>,
    next: usize,
    pub steps: usize,
    pub last: Option<Solution>,
}

impl Stepper {
    pub fn new(problem: &Problem, t: f64, mut schedule: Vec<(f64, ProcessId, f64)>) -> Self {
        schedule.sort_by(|a, b| a.0.total_cmp(&b.0));
        Stepper { problem: problem.clone(), t, schedule, next: 0, steps: 0, last: None }
    }

    fn apply_due(&mut self) {
        while let Some(&(at, p, d)) = self.schedule.get(self.next) {
            if at > self.t + 1e-9 {
                break;
            }
            self.problem.processes[p.0].demand = d;
            self.next += 1;
        }
    }

    pub fn advance_to(&mut self, t_end: f64) {
        loop {
            self.apply_due();
            let solution = nova_solver::solve(&self.problem).expect("oracle solves");
            self.steps += 1;
            assert!(self.steps < 100_000, "reference stepper does not terminate");
            let mut dt = t_end - self.t;
            if let Some(&(at, _, _)) = self.schedule.get(self.next) {
                dt = dt.min(at - self.t);
            }
            let net: Vec<f64> = (0..self.problem.stores.len())
                .map(|i| if self.problem.stores[i].vent { 0.0 } else { solution.charge[i] - solution.discharge[i] })
                .collect();
            for (s, &n) in self.problem.stores.iter().zip(&net) {
                if n < 0.0 && s.level > 0.0 {
                    dt = dt.min(s.level / -n);
                } else if n > 0.0 && s.level < s.capacity {
                    dt = dt.min((s.capacity - s.level) / n);
                }
            }
            let dt = dt.max(0.0);
            let slack = dt * 1e-9 + 1e-9;
            for (s, &n) in self.problem.stores.iter_mut().zip(&net) {
                if n < 0.0 && s.level > 0.0 {
                    s.level = if s.level / -n <= dt + slack { 0.0 } else { (s.level + n * dt).max(0.0) };
                } else if n > 0.0 && s.level < s.capacity {
                    s.level = if (s.capacity - s.level) / n <= dt + slack {
                        s.capacity
                    } else {
                        (s.level + n * dt).min(s.capacity)
                    };
                }
            }
            self.t += dt;
            self.last = Some(solution);
            if self.t >= t_end - 1e-12 * t_end.abs() {
                self.t = t_end;
                self.apply_due();
                return;
            }
        }
    }
}
