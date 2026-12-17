//! The allocator (specs/design/control.md CTL-14 to CTL-20) and attitude
//! authority (CTL-5): one small linear program over the vessel's actuator
//! columns ([`Actuators`]), solved on HiGHS in stages, each fixing what the
//! one before it decided.
//!
//! 0. *Cancel* (CTL-15): with gimbals and wheels only, the engines' own
//!    torque is brought as near zero as it can be (least sum of absolute
//!    components). What is left, `e0`, stays: nothing later cancels it, and
//!    RCS never does.
//! 1. *Torque* (CTL-17): with every column, the largest share `s_t` in
//!    `[0, 1]` of the torque asked for such that the whole torque is
//!    `e0 + s_t · demand.torque`. The share scales the demand along its own
//!    direction, so a saturated turn keeps its axis.
//! 2. *Force* (CTL-16, CTL-17): with that torque held, the least stray force
//!    (force not along the demand), then the largest share `s_f` of the
//!    force asked for with no more stray force than that.
//! 3. *Cost* (CTL-18): with all of that held, the cheapest settings:
//!    gimbals cost nothing (bar a trace that centres them when nothing asks
//!    for them), wheels 1 per N m they give, RCS 1000 per N m or N.
//!
//! Authority is the same problem asked another way: from `e0`, the most
//! torque along each control axis each way with none about the other two
//! and no net force, and the most force along each translation axis with
//! none across it and the torque held at `e0`.
//!
//! Every solve that fails gives the zero allocation (every actuator idle)
//! or zero authority, with a log line; numbers HiGHS cannot take (not
//! finite, or beyond [`LIMIT`]) are refused the same way before a model is
//! built. The same inputs give the same model in the same order, and a
//! one-thread HiGHS solves it the same way every time.

use nova_highs::{ColIdx, Highs, RowIdx, Sense, INFINITY};

use super::actuators::{Actuators, Kind, TIER_GIMBAL, TIER_RCS, TIER_WHEEL};
use super::{Allocation, Authority, PartSetting};

/// What is asked of the vessel as a whole: N m about the centre of mass and
/// N, root axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Demand {
    pub torque: [f64; 3],
    pub force: [f64; 3],
}

/// The largest magnitude of any number given to HiGHS; anything larger (or
/// not finite) is refused before a model is built. HiGHS itself refuses
/// matrix values from 1e15 and takes bounds from 1e20 as infinite.
const LIMIT: f64 = 1e12;

/// Coefficients at or below this are left out of a row: HiGHS drops them
/// with a warning, which `add_row` would take for a failure.
const TINY: f64 = 1e-9;

/// How far below the share it found a stage may leave the next: the
/// solver's own tolerance, so a later stage is never infeasible by
/// rounding.
const SLACK: f64 = 1e-9;

/// Stage 3's prices (CTL-18): per N m (or N) a column gives, by tier.
const WHEEL_COST: f64 = 1.0;
const RCS_COST: f64 = 1e3;
/// Per radian of gimbal deflection: centres gimbals nothing asks for.
const GIMBAL_CENTRING: f64 = 1e-6;

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn sane(v: f64) -> bool {
    v.is_finite() && v.abs() <= LIMIT
}

/// Whether every number of the problem is one HiGHS can take.
fn sane_problem(acts: &Actuators, vectors: &[[f64; 3]]) -> bool {
    acts.columns.iter().all(|c| c.torque.iter().chain(&c.force).chain([&c.lo, &c.hi]).all(|&v| sane(v)) && c.lo <= c.hi)
        && acts.columns.iter().filter(|c| c.tier == TIER_WHEEL).all(|c| c.lo.abs().max(c.hi.abs()) > 0.0)
        && acts.wheel_supply.values().all(|&v| sane(v) && v >= 0.0)
        && vectors.iter().flatten().all(|&v| sane(v))
}

/// The LP shared by every stage. Rows, for each component `i`:
///
/// - torque: `Σ torque_ij x_j + t_coef_i · s_t - tp_i + tn_i = b_i`
/// - force:  `Σ force_ij x_j + f_coef_i · s_f - fp_i + fn_i = 0`
///
/// `tp - tn` is the residual torque of stage 0 (`T_eng + Σ torque x` with
/// `b = -T_eng`); `fp - fn` the stray force of stage 2. Each stage only
/// changes bounds and costs.
struct Model {
    h: Highs,
    x: Vec<ColIdx>,
    /// `a_j >= |base_j + x_j|`, the size of the setting, for gimbal and
    /// wheel columns (stage 3's cost; a wheel's `base` is 0).
    abs: Vec<Option<ColIdx>>,
    s_t: ColIdx,
    s_f: ColIdx,
    tp: [ColIdx; 3],
    tn: [ColIdx; 3],
    fp: [ColIdx; 3],
    fn_: [ColIdx; 3],
    t_rows: [RowIdx; 3],
    f_rows: [RowIdx; 3],
}

fn row(h: &mut Highs, lo: f64, hi: f64, coeffs: &[(ColIdx, f64)]) -> RowIdx {
    let kept: Vec<(ColIdx, f64)> = coeffs.iter().copied().filter(|(_, v)| v.abs() > TINY).collect();
    h.add_row(lo, hi, &kept)
}

impl Model {
    /// The model with `s_t`, `s_f`, the residuals and the nozzles at zero:
    /// ready for stage 0. `t_coef` and `f_coef` are `-demand` (or minus a
    /// direction for authority).
    fn new(acts: &Actuators, engine_torque: [f64; 3], t_coef: [f64; 3], f_coef: [f64; 3], with_abs: bool) -> Model {
        let mut h = Highs::new();
        let x: Vec<ColIdx> = acts.columns.iter().map(|c| h.add_column(0.0, c.lo, c.hi)).collect();
        let abs: Vec<Option<ColIdx>> = acts
            .columns
            .iter()
            .zip(&x)
            .map(|(c, &xj)| {
                // A wheel limited by its supply needs them for its row.
                let limited = c.tier == TIER_WHEEL && acts.wheel_supply.contains_key(&c.part);
                // `a >= |base + x|`: the setting's size, not its change, so
                // a gimbal is centred, not merely held, when nothing asks.
                ((with_abs && c.tier != TIER_RCS) || limited).then(|| {
                    let a = h.add_column(0.0, 0.0, (c.lo + c.base).abs().max((c.hi + c.base).abs()));
                    row(&mut h, c.base, INFINITY, &[(a, 1.0), (xj, -1.0)]);
                    row(&mut h, -c.base, INFINITY, &[(a, 1.0), (xj, 1.0)]);
                    a
                })
            })
            .collect();
        // A wheel short of power: its axes together within its supply
        // (POW-22), `Σ |x_j| / rated_j <= supply`.
        for (part, supply) in &acts.wheel_supply {
            let coeffs: Vec<(ColIdx, f64)> = acts
                .columns
                .iter()
                .zip(&abs)
                .filter(|(c, _)| c.tier == TIER_WHEEL && c.part == *part)
                .filter_map(|(c, a)| Some(((*a)?, 1.0 / c.lo.abs().max(c.hi.abs()))))
                .collect();
            if !coeffs.is_empty() {
                row(&mut h, -INFINITY, *supply, &coeffs);
            }
        }
        let s_t = h.add_column(0.0, 0.0, 0.0);
        let s_f = h.add_column(0.0, 0.0, 0.0);
        let tp = [0; 3].map(|_| h.add_column(1.0, 0.0, INFINITY));
        let tn = [0; 3].map(|_| h.add_column(1.0, 0.0, INFINITY));
        let fp = [0; 3].map(|_| h.add_column(0.0, 0.0, 0.0));
        let fn_ = [0; 3].map(|_| h.add_column(0.0, 0.0, 0.0));
        let t_rows = [0, 1, 2].map(|i| {
            let mut coeffs: Vec<(ColIdx, f64)> = acts.columns.iter().zip(&x).map(|(c, &xj)| (xj, c.torque[i])).collect();
            coeffs.extend([(s_t, t_coef[i]), (tp[i], -1.0), (tn[i], 1.0)]);
            row(&mut h, -engine_torque[i], -engine_torque[i], &coeffs)
        });
        let f_rows = [0, 1, 2].map(|i| {
            let mut coeffs: Vec<(ColIdx, f64)> = acts.columns.iter().zip(&x).map(|(c, &xj)| (xj, c.force[i])).collect();
            coeffs.extend([(s_f, f_coef[i]), (fp[i], -1.0), (fn_[i], 1.0)]);
            row(&mut h, 0.0, 0.0, &coeffs)
        });
        for (c, &xj) in acts.columns.iter().zip(&x) {
            if c.tier == TIER_RCS {
                h.set_col_bounds(xj, 0.0, 0.0);
            }
        }
        h.set_sense(Sense::Minimize);
        Model { h, x, abs, s_t, s_f, tp, tn, fp, fn_, t_rows, f_rows }
    }

    fn solve(&mut self, stage: &str) -> Option<Vec<f64>> {
        match self.h.try_solve() {
            Ok(v) => Some(v),
            Err(e) => {
                log::warn!(target: "attitude", "allocator stage {stage}: {e:?}");
                None
            }
        }
    }

    /// Stage 0 (CTL-15): gimbals and wheels bring the engines' torque as
    /// near zero as they can. Afterwards the whole torque is held at what
    /// is left plus `s_t` times the demand, the nozzles are free and the
    /// residual columns are fixed at zero. Returns what is left, `e0`.
    fn cancel(&mut self, acts: &Actuators, engine_torque: [f64; 3]) -> Option<[f64; 3]> {
        let v = self.solve("cancel")?;
        let e0 = [0, 1, 2].map(|i| v[self.tp[i].raw() as usize] - v[self.tn[i].raw() as usize]);
        for i in 0..3 {
            let b = e0[i] - engine_torque[i];
            self.h.set_row_bounds(self.t_rows[i], b, b);
            for c in [self.tp[i], self.tn[i]] {
                self.h.set_col_cost(c, 0.0);
                self.h.set_col_bounds(c, 0.0, 0.0);
            }
        }
        for (c, &xj) in acts.columns.iter().zip(&self.x) {
            if c.tier == TIER_RCS {
                self.h.set_col_bounds(xj, c.lo, c.hi);
            }
        }
        Some(e0)
    }

    /// Maximise `col` from zero up to `hi`; returns its value.
    fn maximise(&mut self, col: ColIdx, hi: f64, stage: &str) -> Option<f64> {
        self.h.set_col_bounds(col, 0.0, hi);
        self.h.set_col_cost(col, -1.0);
        let v = self.solve(stage)?;
        self.h.set_col_cost(col, 0.0);
        Some(v[col.raw() as usize].clamp(0.0, hi))
    }

    /// Hold `col` at the value a stage found, less the solver's tolerance.
    fn hold(&mut self, col: ColIdx, value: f64) {
        self.h.set_col_bounds(col, (value - SLACK).max(0.0), value);
    }

    /// Let the stray force go free (stage 1: rotation first).
    fn free_force(&mut self) {
        for c in self.fp.iter().chain(&self.fn_) {
            self.h.set_col_bounds(*c, 0.0, INFINITY);
        }
    }

    /// Stage 2: the least stray force, then the largest share of the force
    /// asked for with no more stray force than that.
    fn force(&mut self, scale: f64) -> Option<()> {
        self.free_force();
        for c in self.fp.iter().chain(&self.fn_) {
            self.h.set_col_cost(*c, 1.0);
        }
        self.h.set_col_bounds(self.s_f, 0.0, 1.0);
        let v = self.solve("stray force")?;
        let stray: f64 = self.fp.iter().chain(&self.fn_).map(|c| v[c.raw() as usize]).sum();
        let mut budget: Vec<(ColIdx, f64)> = Vec::new();
        for c in self.fp.iter().chain(&self.fn_) {
            self.h.set_col_cost(*c, 0.0);
            budget.push((*c, 1.0));
        }
        row(&mut self.h, 0.0, stray + SLACK * (scale + stray), &budget);
        let s_f = self.maximise(self.s_f, 1.0, "force")?;
        self.hold(self.s_f, s_f);
        Some(())
    }
}

/// The settings for every actuator in `acts` at `values` (one per column,
/// clamped to its bounds, a gimbal's counted from its `base`), every part
/// with a column present. A wheel's
/// torque is N m about the control axes, as its columns are.
fn settings(acts: &Actuators, values: impl Fn(usize) -> f64) -> Allocation {
    let mut out = Allocation::default();
    for (j, c) in acts.columns.iter().enumerate() {
        let v = values(j);
        // Clamp to the bounds the solver held to its tolerance; `+ 0.0` makes
        // a negative zero positive.
        let v = if v.is_finite() { v.clamp(c.lo, c.hi) + 0.0 } else { 0.0 };
        let v = if v.abs() <= 1e-12 * c.lo.abs().max(c.hi.abs()) { 0.0 } else { v };
        let s = out.parts.entry(c.part).or_insert_with(PartSetting::default);
        match c.kind {
            // The variable is the change from the deflection last sent.
            Kind::Gimbal { axis } => {
                let d = c.base + v;
                s.gimbal[axis.min(1)] = if d.abs() <= 1e-12 * c.lo.abs().max(c.hi.abs()) { 0.0 } else { d + 0.0 };
            }
            Kind::Wheel { axis } => s.wheel[axis.min(2)] = v,
            Kind::Nozzle { index } => {
                if s.rcs.len() <= index {
                    s.rcs.resize(index + 1, 0.0);
                }
                s.rcs[index] = v;
            }
        }
    }
    out
}

/// Every actuator idle: gimbals centred, wheels at rest, nozzles shut.
fn idle(acts: &Actuators) -> Allocation {
    settings(acts, |j| -acts.columns[j].base)
}

/// How hard each actuator works to give `demand` (CTL-14 to CTL-20), the
/// engines' own torque `engine_torque` cancelled first by gimbals and wheels
/// (CTL-15). Root axes; both vectors about `acts`' centre of mass.
pub fn allocate(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand) -> Allocation {
    if acts.columns.is_empty() {
        return Allocation::default();
    }
    if !sane_problem(acts, &[engine_torque, demand.torque, demand.force]) {
        log::warn!(target: "attitude", "allocator refused a problem with numbers out of range");
        return idle(acts);
    }
    solve_allocation(acts, engine_torque, demand).unwrap_or_else(|| idle(acts))
}

fn solve_allocation(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand) -> Option<Allocation> {
    let neg = |v: [f64; 3]| v.map(|x| -x);
    let mut m = Model::new(acts, engine_torque, neg(demand.torque), neg(demand.force), true);
    m.cancel(acts, engine_torque)?;

    // Stage 1: rotation first, stray force left free for now.
    m.free_force();
    let s_t = m.maximise(m.s_t, 1.0, "torque")?;
    m.hold(m.s_t, s_t);

    // Stage 2.
    let force_scale = 1.0 + norm(demand.force) + acts.columns.iter().map(|c| norm(c.force) * c.lo.abs().max(c.hi.abs())).sum::<f64>();
    m.force(force_scale)?;

    // Stage 3: the cheapest way (CTL-18).
    for (j, c) in acts.columns.iter().enumerate() {
        match c.tier {
            TIER_GIMBAL => m.h.set_col_cost(m.abs[j]?, GIMBAL_CENTRING),
            TIER_WHEEL => m.h.set_col_cost(m.abs[j]?, WHEEL_COST * norm(c.torque)),
            _ => m.h.set_col_cost(m.x[j], RCS_COST * (norm(c.torque) + norm(c.force))),
        }
    }
    let v = m.solve("cost")?;
    Some(settings(acts, |j| v[m.x[j].raw() as usize]))
}

/// The vessel's attitude authority (CTL-5): from what is left once gimbals
/// and wheels have cancelled the engines' own torque (CTL-15), the most
/// torque about each control axis (`axes`: pitch, yaw, roll, unit vectors in
/// root axes) each way with no torque about the other two and no net force,
/// and the most force along each (right, up, forward) each way with none
/// across it and no torque beyond that leftover. Only RCS gives force
/// (CTL-19). Zero where nothing can act.
pub fn authority(acts: &Actuators, engine_torque: [f64; 3], axes: &[[f64; 3]; 3]) -> Authority {
    let mut out = Authority::default();
    if acts.columns.is_empty() {
        return out;
    }
    if !sane_problem(acts, &[engine_torque, axes[0], axes[1], axes[2]]) {
        log::warn!(target: "attitude", "authority refused a problem with numbers out of range");
        return out;
    }
    let mut m = Model::new(acts, engine_torque, [0.0; 3], [0.0; 3], false);
    if m.cancel(acts, engine_torque).is_none() {
        return out;
    }
    for a in 0..3 {
        for (sign, torque, force) in [(1.0, &mut out.torque_pos[a], &mut out.force_pos[a]), (-1.0, &mut out.torque_neg[a], &mut out.force_neg[a])] {
            for i in 0..3 {
                m.h.set_coefficient(m.t_rows[i], m.s_t, -sign * axes[a][i]);
                m.h.set_coefficient(m.f_rows[i], m.s_f, -sign * axes[a][i]);
            }
            *torque = m.maximise(m.s_t, INFINITY, "torque authority").unwrap_or(0.0);
            m.h.set_col_bounds(m.s_t, 0.0, 0.0);
            *force = m.maximise(m.s_f, INFINITY, "force authority").unwrap_or(0.0);
            m.h.set_col_bounds(m.s_f, 0.0, 0.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attitude::actuators::Column;
    use nova_solver::gen::Rng;

    const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }
    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
        [a[0] * s, a[1] * s, a[2] * s]
    }
    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn norm(a: [f64; 3]) -> f64 {
        dot(a, a).sqrt()
    }
    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }
    fn angle(a: [f64; 3], b: [f64; 3]) -> f64 {
        // atan2 keeps small angles accurate.
        norm(cross(a, b)).atan2(dot(a, b))
    }

    /// The value the allocation gives a column's variable.
    fn value(alloc: &Allocation, c: &Column) -> f64 {
        let Some(s) = alloc.parts.get(&c.part) else { return 0.0 };
        match c.kind {
            Kind::Gimbal { axis } => s.gimbal[axis],
            Kind::Wheel { axis } => s.wheel[axis],
            Kind::Nozzle { index } => s.rcs.get(index).copied().unwrap_or(0.0),
        }
    }

    /// The vessel's whole torque (engines' own included) and its force.
    fn net(acts: &Actuators, engine_torque: [f64; 3], alloc: &Allocation) -> ([f64; 3], [f64; 3]) {
        acts.columns.iter().fold((engine_torque, [0.0; 3]), |(t, f), c| {
            let x = value(alloc, c);
            (add(t, scale(c.torque, x)), add(f, scale(c.force, x)))
        })
    }

    fn tier_values(acts: &Actuators, alloc: &Allocation, tier: u8) -> Vec<f64> {
        acts.columns.iter().filter(|c| c.tier == tier).map(|c| value(alloc, c)).collect()
    }

    /// The largest torque and force any column can give, for tolerances.
    fn torque_scale(acts: &Actuators, engine_torque: [f64; 3]) -> f64 {
        1.0 + norm(engine_torque) + acts.columns.iter().map(|c| norm(c.torque) * c.lo.abs().max(c.hi.abs())).sum::<f64>()
    }
    fn force_scale(acts: &Actuators) -> f64 {
        1.0 + acts.columns.iter().map(|c| norm(c.force) * c.lo.abs().max(c.hi.abs())).sum::<f64>()
    }

    fn gimbal(part: u32, axis: usize, torque: [f64; 3], range: f64) -> Column {
        Column { part, kind: Kind::Gimbal { axis }, torque, force: [0.0; 3], lo: -range, hi: range, base: 0.0, tier: TIER_GIMBAL }
    }
    fn wheels(part: u32, rated: f64, axes: &[[f64; 3]; 3]) -> Vec<Column> {
        (0..3).map(|axis| Column { part, kind: Kind::Wheel { axis }, torque: axes[axis], force: [0.0; 3], lo: -rated, hi: rated, base: 0.0, tier: TIER_WHEEL }).collect()
    }
    fn nozzle(part: u32, index: usize, at: [f64; 3], thrust: [f64; 3]) -> Column {
        Column { part, kind: Kind::Nozzle { index }, torque: cross(at, thrust), force: thrust, lo: 0.0, hi: 1.0, base: 0.0, tier: TIER_RCS }
    }

    /// Four RCS blocks around the stack axis at radius 1 m, each with four
    /// nozzles of `thrust` N (two tangential, two along the stack), plus two
    /// blocks on the stack axis pushing sideways: every torque and force
    /// can be made both ways, and the layout is symmetric about the centre
    /// of mass at the origin.
    fn symmetric_rcs(first_part: u32, thrust: f64) -> Vec<Column> {
        let mut out = Vec::new();
        let blocks: [([f64; 3], [f64; 3]); 4] =
            [([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]), ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]), ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0])];
        for (b, (at, tangent)) in blocks.into_iter().enumerate() {
            let part = first_part + b as u32;
            for (index, d) in [tangent, scale(tangent, -1.0), [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]].into_iter().enumerate() {
                out.push(nozzle(part, index, at, scale(d, thrust)));
            }
        }
        // Radial pushes at the top and bottom of the stack.
        for (b, z) in [1.0, -1.0].into_iter().enumerate() {
            let part = first_part + 4 + b as u32;
            for (index, d) in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]].into_iter().enumerate() {
                out.push(nozzle(part, index, [0.0, 0.0, z], scale(d, thrust)));
            }
        }
        out
    }

    fn unit(rng: &mut Rng) -> [f64; 3] {
        loop {
            let v = [rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)];
            let n = norm(v);
            if n > 0.1 && n <= 1.0 {
                return scale(v, 1.0 / n);
            }
        }
    }

    /// Control axes turned at random: an orthonormal right-handed frame.
    fn random_axes(rng: &mut Rng) -> [[f64; 3]; 3] {
        let a = unit(rng);
        let b = loop {
            let v = unit(rng);
            let p = sub(v, scale(a, dot(a, v)));
            if norm(p) > 0.1 {
                break scale(p, 1.0 / norm(p));
            }
        };
        [a, b, cross(a, b)]
    }

    struct Craft {
        acts: Actuators,
        engine_torque: [f64; 3],
        axes: [[f64; 3]; 3],
    }

    /// A random vessel: up to two gimballed engines (and their lean), up to
    /// two wheels about random control axes, and RCS: either the symmetric
    /// layout or up to four blocks of nozzles pointing anywhere.
    fn random_craft(rng: &mut Rng) -> Craft {
        let axes = if rng.chance(0.5) { IDENTITY } else { random_axes(rng) };
        let mut columns = Vec::new();
        let mut part = 1;
        let engines = rng.range(0, 2);
        for _ in 0..engines {
            let range = rng.uniform(0.02, 0.15);
            for axis in 0..2 {
                columns.push(gimbal(part, axis, scale(unit(rng), rng.uniform(1e3, 3e4)), range));
            }
            part += 1;
        }
        for _ in 0..rng.range(0, 2) {
            columns.extend(wheels(part, rng.uniform(5.0, 50.0), &axes));
            part += 1;
        }
        if rng.chance(0.4) {
            columns.extend(symmetric_rcs(part, rng.uniform(100.0, 1000.0)));
        } else {
            for _ in 0..rng.range(0, 4) {
                let at = scale(unit(rng), rng.uniform(0.5, 3.0));
                let thrust = rng.uniform(100.0, 1000.0);
                for index in 0..rng.range(1, 4) {
                    columns.push(nozzle(part, index, at, scale(unit(rng), thrust)));
                }
                part += 1;
            }
        }
        let engine_torque = if engines > 0 { scale(unit(rng), rng.uniform(0.0, 800.0)) } else { [0.0; 3] };
        Craft { acts: Actuators { columns, ..Default::default() }, engine_torque, axes }
    }

    /// What is left of the engines' lean once gimbals and wheels have
    /// cancelled what they can: the whole torque under no demand.
    fn residual(c: &Craft) -> [f64; 3] {
        net(&c.acts, c.engine_torque, &allocate(&c.acts, c.engine_torque, &Demand::default())).0
    }

    /// A point inside the authority polytope: `Σ|c_a| = fraction` over the
    /// six extreme points of the authority on each axis, each way.
    fn within(rng: &mut Rng, auth: &Authority, axes: &[[f64; 3]; 3], fraction: f64, torque: bool) -> [f64; 3] {
        let w: Vec<f64> = (0..3).map(|_| rng.uniform(-1.0, 1.0)).collect();
        let total: f64 = w.iter().map(|x| x.abs()).sum::<f64>().max(1e-9);
        (0..3).fold([0.0; 3], |sum, a| {
            let c = w[a] / total * fraction;
            let (pos, neg) = if torque { (auth.torque_pos[a], auth.torque_neg[a]) } else { (auth.force_pos[a], auth.force_neg[a]) };
            let reach = if c >= 0.0 { pos } else { neg };
            add(sum, scale(axes[a], c * reach))
        })
    }

    #[test]
    fn ctl_16_within_authority_whole_torque_matches() {
        let mut rng = Rng::new(0xC716);
        let mut checked = 0;
        for _ in 0..300 {
            let c = random_craft(&mut rng);
            let auth = authority(&c.acts, c.engine_torque, &c.axes);
            let e0 = residual(&c);
            let demand = Demand { torque: within(&mut rng, &auth, &c.axes, 0.5, true), force: [0.0; 3] };
            let (t, f) = net(&c.acts, c.engine_torque, &allocate(&c.acts, c.engine_torque, &demand));
            let ts = torque_scale(&c.acts, c.engine_torque);
            assert!(norm(sub(t, add(e0, demand.torque))) <= 1e-6 * ts, "torque {t:?} vs {:?}", add(e0, demand.torque));
            assert!(norm(f) <= 1e-6 * force_scale(&c.acts), "stray force {f:?}");
            if norm(demand.torque) > 1.0 {
                checked += 1;
            }
            // And a translation within authority, with no torque asked.
            let demand = Demand { torque: [0.0; 3], force: within(&mut rng, &auth, &c.axes, 0.5, false) };
            let (t, f) = net(&c.acts, c.engine_torque, &allocate(&c.acts, c.engine_torque, &demand));
            assert!(norm(sub(t, e0)) <= 1e-6 * ts, "stray torque {:?}", sub(t, e0));
            assert!(norm(sub(f, demand.force)) <= 1e-6 * force_scale(&c.acts), "force {f:?} vs {:?}", demand.force);
        }
        assert!(checked > 100, "only {checked} cases asked for torque");
    }

    #[test]
    fn ctl_15_no_demand_cancels_with_gimbal_and_wheels_not_rcs() {
        // An engine leaning 500 N m about x and y; a gimbal that can cancel
        // all of it about x and a wheel the rest about y.
        let mut columns = vec![gimbal(1, 0, [-1e4, 0.0, 0.0], 0.1), gimbal(1, 1, [0.0, 0.0, 2e3], 0.1)];
        columns.extend(wheels(2, 600.0, &IDENTITY));
        columns.extend(symmetric_rcs(3, 500.0));
        let acts = Actuators { columns, ..Default::default() };
        let lean = [500.0, 500.0, 0.0];
        let alloc = allocate(&acts, lean, &Demand::default());
        let (t, f) = net(&acts, lean, &alloc);
        assert!(norm(t) <= 1e-6 * torque_scale(&acts, lean), "{t:?}");
        assert!(norm(f) <= 1e-9, "{f:?}");
        assert!(tier_values(&acts, &alloc, TIER_RCS).iter().all(|&x| x == 0.0), "{alloc:?}");
        // The gimbal takes what it can of x before the wheel does.
        assert!((value(&alloc, &acts.columns[0]) - 0.05).abs() < 1e-9, "{alloc:?}");
        assert!(value(&alloc, &acts.columns[2]).abs() < 1e-6, "{alloc:?}");
    }

    #[test]
    fn ctl_15_uncancellable_lean_left_for_sas() {
        let acts = Actuators { columns: symmetric_rcs(1, 500.0), ..Default::default() };
        let lean = [300.0, -200.0, 50.0];
        let alloc = allocate(&acts, lean, &Demand::default());
        assert!(tier_values(&acts, &alloc, TIER_RCS).iter().all(|&x| x == 0.0), "{alloc:?}");
        assert_eq!(net(&acts, lean, &alloc).0, lean);
        // The lean is left, so authority is the RCS's alone, both ways.
        let auth = authority(&acts, lean, &IDENTITY);
        assert!(auth.torque_pos.iter().chain(&auth.torque_neg).all(|&t| t > 0.0), "{auth:?}");
    }

    #[test]
    fn ctl_17_saturated_keeps_direction() {
        let mut rng = Rng::new(0xC717);
        let mut torques = 0;
        let mut forces = 0;
        for _ in 0..300 {
            let c = random_craft(&mut rng);
            let auth = authority(&c.acts, c.engine_torque, &c.axes);
            let e0 = residual(&c);
            let ask = scale(unit(&mut rng), 10.0 * auth.torque_pos.iter().chain(&auth.torque_neg).fold(1.0f64, |m, &x| m.max(x)));
            let (t, _) = net(&c.acts, c.engine_torque, &allocate(&c.acts, c.engine_torque, &Demand { torque: ask, force: [0.0; 3] }));
            let given = sub(t, e0);
            if norm(given) > 1e-3 * torque_scale(&c.acts, c.engine_torque) {
                torques += 1;
                assert!(angle(given, ask) < 1e-6, "torque {given:?} off {ask:?} by {}", angle(given, ask));
            }
            let ask = scale(unit(&mut rng), 10.0 * auth.force_pos.iter().chain(&auth.force_neg).fold(1.0f64, |m, &x| m.max(x)));
            let (t, f) = net(&c.acts, c.engine_torque, &allocate(&c.acts, c.engine_torque, &Demand { torque: [0.0; 3], force: ask }));
            if norm(f) > 1e-3 * force_scale(&c.acts) {
                forces += 1;
                assert!(angle(f, ask) < 1e-6, "force {f:?} off {ask:?} by {}", angle(f, ask));
                assert!(norm(sub(t, e0)) <= 1e-6 * torque_scale(&c.acts, c.engine_torque), "stray torque {:?}", sub(t, e0));
            }
        }
        assert!(torques > 100 && forces > 50, "{torques} torques, {forces} forces checked");
    }

    #[test]
    fn ctl_17_rotation_before_translation() {
        let mut rng = Rng::new(0xC7171);
        for _ in 0..100 {
            let acts = Actuators { columns: symmetric_rcs(1, rng.uniform(100.0, 1000.0)), ..Default::default() };
            let torque = scale(unit(&mut rng), 1e5);
            let force = scale(unit(&mut rng), 1e5);
            let both = net(&acts, [0.0; 3], &allocate(&acts, [0.0; 3], &Demand { torque, force }));
            let alone = net(&acts, [0.0; 3], &allocate(&acts, [0.0; 3], &Demand { torque, force: [0.0; 3] }));
            assert!(norm(alone.0) > 0.0);
            assert!(norm(both.0) >= norm(alone.0) * (1.0 - 1e-6), "{} < {}", norm(both.0), norm(alone.0));
        }
    }

    #[test]
    fn ctl_18_a_wheel_before_rcs() {
        let mut columns = wheels(1, 100.0, &IDENTITY);
        columns.extend(symmetric_rcs(2, 500.0));
        let acts = Actuators { columns, ..Default::default() };
        let demand = Demand { torque: [60.0, -30.0, 40.0], force: [0.0; 3] };
        let alloc = allocate(&acts, [0.0; 3], &demand);
        assert!(tier_values(&acts, &alloc, TIER_RCS).iter().all(|&x| x == 0.0), "{alloc:?}");
        assert!(norm(sub(net(&acts, [0.0; 3], &alloc).0, demand.torque)) < 1e-6);
    }

    #[test]
    fn pow_22_a_wheel_short_of_power_gives_its_supply_over_its_axes_together() {
        // POW-22: with its store empty a wheel gives, over its three axes
        // together, no more than the bus keeps up; one axis alone keeps its
        // rated bound; the authority on an axis is the supply's share.
        let supply = 0.4;
        let mut acts = Actuators { columns: wheels(1, 100.0, &IDENTITY), ..Default::default() };
        acts.wheel_supply.insert(1, supply);
        let wheel_share = |alloc: &Allocation| alloc.parts[&1].wheel.iter().map(|t| t.abs() / 100.0).sum::<f64>();
        let alloc = allocate(&acts, [0.0; 3], &Demand { torque: [100.0, -100.0, 100.0], force: [0.0; 3] });
        assert!(wheel_share(&alloc) <= supply + 1e-9, "{alloc:?}");
        assert!(wheel_share(&alloc) >= supply - 1e-6, "all it has: {alloc:?}");
        // The direction asked for is kept (CTL-17).
        let w = alloc.parts[&1].wheel;
        assert!((w[0] + w[1]).abs() < 1e-6 && (w[0] - w[2]).abs() < 1e-6 && w[0] > 0.0, "{w:?}");
        let auth = authority(&acts, [0.0; 3], &IDENTITY);
        for a in 0..3 {
            assert!((auth.torque_pos[a] - supply * 100.0).abs() < 1e-6 && (auth.torque_neg[a] - supply * 100.0).abs() < 1e-6, "{auth:?}");
        }
        // Charged: every axis at its rating at once.
        acts.wheel_supply.clear();
        let alloc = allocate(&acts, [0.0; 3], &Demand { torque: [100.0, -100.0, 100.0], force: [0.0; 3] });
        assert!((wheel_share(&alloc) - 3.0).abs() < 1e-6, "{alloc:?}");
        // Nothing from the bus: nothing.
        acts.wheel_supply.insert(1, 0.0);
        let alloc = allocate(&acts, [0.0; 3], &Demand { torque: [100.0, 0.0, 0.0], force: [0.0; 3] });
        assert!(wheel_share(&alloc) <= 1e-9, "{alloc:?}");
    }

    /// A gimbal linearised about `base`, the deflection last sent.
    fn gimbal_at(part: u32, torque: [f64; 3], range: f64, base: f64) -> Column {
        Column { lo: -range - base, hi: range - base, base, ..gimbal(part, 0, torque, range) }
    }

    #[test]
    fn redundant_gimbals_nothing_asks_for_return_to_centre() {
        // Two gimbals on one axis, the second twice as strong. A demand
        // beyond the second alone moves both off centre; once it goes, with
        // each linearised about where it was sent, both centre again
        // (GIMBAL_CENTRING is on the deflection, not on its change).
        let (t1, t2, range) = ([1e4, 0.0, 0.0], [2e4, 0.0, 0.0], 0.1);
        let acts = Actuators { columns: vec![gimbal_at(1, t1, range, 0.0), gimbal_at(2, t2, range, 0.0)], ..Default::default() };
        let first = allocate(&acts, [0.0; 3], &Demand { torque: [2500.0, 0.0, 0.0], force: [0.0; 3] });
        let sent = [first.parts[&1].gimbal[0], first.parts[&2].gimbal[0]];
        assert!(sent.iter().all(|d| d.abs() > 1e-3), "both off centre: {sent:?}");
        // The engines' torque now includes what those deflections give.
        let lean = add(scale(t1, sent[0]), scale(t2, sent[1]));
        let acts = Actuators { columns: vec![gimbal_at(1, t1, range, sent[0]), gimbal_at(2, t2, range, sent[1])], ..Default::default() };
        let second = allocate(&acts, lean, &Demand::default());
        for part in [1, 2] {
            let g = second.parts[&part].gimbal;
            assert!(g.iter().all(|d| d.abs() < 1e-9), "gimbal {part} still at {g:?}");
        }
    }

    #[test]
    fn ctl_18_a_gimbal_before_wheels_and_rcs() {
        let mut columns = vec![gimbal(1, 0, [1e4, 0.0, 0.0], 0.1), gimbal(1, 1, [0.0, 1e4, 0.0], 0.1)];
        columns.extend(wheels(2, 100.0, &IDENTITY));
        columns.extend(symmetric_rcs(3, 500.0));
        let acts = Actuators { columns, ..Default::default() };
        let demand = Demand { torque: [600.0, -300.0, 0.0], force: [0.0; 3] };
        let alloc = allocate(&acts, [0.0; 3], &demand);
        assert!(tier_values(&acts, &alloc, TIER_WHEEL).iter().all(|&x| x == 0.0), "{alloc:?}");
        assert!(tier_values(&acts, &alloc, TIER_RCS).iter().all(|&x| x == 0.0), "{alloc:?}");
        assert!(norm(sub(net(&acts, [0.0; 3], &alloc).0, demand.torque)) < 1e-6);
    }

    #[test]
    fn ctl_16_pure_translation_no_torque() {
        let acts = Actuators { columns: symmetric_rcs(1, 500.0), ..Default::default() };
        for force in [[300.0, 0.0, 0.0], [0.0, -700.0, 200.0], [100.0, 100.0, 900.0]] {
            let alloc = allocate(&acts, [0.0; 3], &Demand { torque: [0.0; 3], force });
            let (t, f) = net(&acts, [0.0; 3], &alloc);
            assert!(norm(t) <= 1e-6, "{t:?}");
            assert!(norm(sub(f, force)) <= 1e-6 * force_scale(&acts), "{f:?}");
        }
    }

    #[test]
    fn ctl_19_gimbals_give_no_force() {
        let acts = Actuators { columns: vec![gimbal(1, 0, [1e4, 0.0, 0.0], 0.1), gimbal(1, 1, [0.0, 1e4, 0.0], 0.1)], ..Default::default() };
        let auth = authority(&acts, [0.0; 3], &IDENTITY);
        assert_eq!((auth.force_pos, auth.force_neg), ([0.0; 3], [0.0; 3]));
        assert!((auth.torque_pos[0] - 1e3).abs() < 1e-6 && (auth.torque_neg[1] - 1e3).abs() < 1e-6, "{auth:?}");
        assert!(auth.torque_pos[2].abs() < 1e-9, "{auth:?}");
    }

    #[test]
    fn ctl_20_bounds_hold() {
        let mut rng = Rng::new(0xC720);
        for _ in 0..1000 {
            let c = random_craft(&mut rng);
            let demand = Demand { torque: scale(unit(&mut rng), rng.uniform(0.0, 2e4)), force: scale(unit(&mut rng), rng.uniform(0.0, 5e3)) };
            let alloc = allocate(&c.acts, c.engine_torque, &demand);
            for col in &c.acts.columns {
                let x = value(&alloc, col);
                assert!(x.is_finite() && col.lo <= x && x <= col.hi, "{col:?} = {x}");
            }
            for setting in alloc.parts.values() {
                assert!(setting.gimbal.iter().chain(&setting.wheel).chain(&setting.rcs).all(|x| x.is_finite()));
            }
        }
    }

    #[test]
    fn ctl_5_authority_counts_after_the_cancelling() {
        // A gimbal giving 1000 N m each way about x, cancelling a lean of
        // 400 N m about +x: 1400 N m is left toward +x (the lean helping) and
        // 600 N m toward -x.
        let acts = Actuators { columns: vec![gimbal(1, 0, [-1e4, 0.0, 0.0], 0.1)], ..Default::default() };
        let auth = authority(&acts, [400.0, 0.0, 0.0], &IDENTITY);
        assert!((auth.torque_pos[0] - 1400.0).abs() < 1e-6, "{auth:?}");
        assert!((auth.torque_neg[0] - 600.0).abs() < 1e-6, "{auth:?}");
        // Asked for exactly that, the vessel gives it.
        let alloc = allocate(&acts, [400.0, 0.0, 0.0], &Demand { torque: [-600.0, 0.0, 0.0], force: [0.0; 3] });
        let (t, _) = net(&acts, [400.0, 0.0, 0.0], &alloc);
        assert!(norm(sub(t, [-600.0, 0.0, 0.0])) < 1e-6 * torque_scale(&acts, [400.0, 0.0, 0.0]), "{t:?} {alloc:?}");
    }

    #[test]
    fn ctl_5_authority_follows_the_control_axes() {
        let mut rng = Rng::new(0xC705);
        let axes = random_axes(&mut rng);
        let mut columns = wheels(1, 50.0, &axes);
        columns.extend(symmetric_rcs(2, 400.0));
        let acts = Actuators { columns, ..Default::default() };
        let auth = authority(&acts, [0.0; 3], &axes);
        for a in 0..3 {
            for t in [auth.torque_pos[a], auth.torque_neg[a]] {
                assert!(t > 50.0, "{auth:?}");
            }
            for f in [auth.force_pos[a], auth.force_neg[a]] {
                assert!(f > 0.0, "{auth:?}");
            }
            // Asking for the authority on one axis gives all of it on that
            // axis and nothing on the others.
            let ask = scale(axes[a], auth.torque_pos[a]);
            let (t, f) = net(&acts, [0.0; 3], &allocate(&acts, [0.0; 3], &Demand { torque: ask, force: [0.0; 3] }));
            assert!(norm(sub(t, ask)) < 1e-6 * torque_scale(&acts, [0.0; 3]), "{t:?} vs {ask:?}");
            assert!(norm(f) < 1e-6 * force_scale(&acts), "{f:?}");
        }
    }

    #[test]
    fn ctl_5_no_actuators() {
        let acts = Actuators::default();
        let alloc = allocate(&acts, [100.0, 0.0, 0.0], &Demand { torque: [1.0, 2.0, 3.0], force: [4.0, 5.0, 6.0] });
        assert!(alloc.parts.is_empty());
        assert_eq!(authority(&acts, [100.0, 0.0, 0.0], &IDENTITY), Authority::default());
    }

    #[test]
    fn hostile_numbers_give_zero_not_a_panic() {
        let acts = Actuators { columns: symmetric_rcs(1, 500.0), ..Default::default() };
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300] {
            let alloc = allocate(&acts, [0.0; 3], &Demand { torque: [bad, 0.0, 0.0], force: [0.0; 3] });
            assert!(alloc.parts.values().all(|s| s.rcs.iter().all(|&x| x == 0.0)), "{alloc:?}");
            let auth = authority(&acts, [bad, 0.0, 0.0], &IDENTITY);
            assert_eq!(auth, Authority::default());
            let mut broken = acts.clone();
            broken.columns[0].torque[1] = bad;
            let alloc = allocate(&broken, [0.0; 3], &Demand { torque: [10.0, 0.0, 0.0], force: [0.0; 3] });
            assert!(alloc.parts.values().all(|s| s.rcs.iter().all(|&x| x == 0.0)), "{alloc:?}");
        }
    }

    #[test]
    fn deterministic() {
        let mut rng = Rng::new(0xD37);
        for _ in 0..50 {
            let c = random_craft(&mut rng);
            let demand = Demand { torque: scale(unit(&mut rng), rng.uniform(0.0, 2e4)), force: scale(unit(&mut rng), rng.uniform(0.0, 5e3)) };
            let a = format!("{:?}{:?}", allocate(&c.acts, c.engine_torque, &demand), authority(&c.acts, c.engine_torque, &c.axes));
            let b = format!("{:?}{:?}", allocate(&c.acts, c.engine_torque, &demand), authority(&c.acts, c.engine_torque, &c.axes));
            assert_eq!(a, b);
        }
    }
}
