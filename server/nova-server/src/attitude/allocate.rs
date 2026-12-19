//! The allocator (specs/design/control.md CTL-14 to CTL-20) and attitude
//! authority (CTL-5): one small linear program over the vessel's actuator
//! columns ([`Actuators`]), solved in stages on [`lp`](super::lp), each
//! fixing what the one before it decided and starting from the vertex it
//! ended on.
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
//! or zero authority, with a log line; numbers out of range (not finite,
//! or beyond [`LIMIT`]) are refused the same way before a model is built.
//! The same inputs give the same model in the same order, and the solver
//! is plain arithmetic in a fixed order, so the same answer to the bit.

use super::actuators::{Actuators, Column, Kind, TIER_GIMBAL, TIER_RCS, TIER_WHEEL};
use super::lp::{Basis, Lp, INF};
use super::{Allocation, Authority, PartSetting};
use crate::world::PartId;

/// What is asked of the vessel as a whole: N m about the centre of mass and
/// N, root axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Demand {
    pub torque: [f64; 3],
    pub force: [f64; 3],
}

/// The largest magnitude of any number in a problem; anything larger (or
/// not finite) is refused before a model is built.
const LIMIT: f64 = 1e12;

/// How far below the share it found a stage may leave the next: the
/// solver's own tolerance, so a later stage is never infeasible by
/// rounding.
const SLACK: f64 = 1e-9;

/// Stage 3's prices (CTL-18): per N m (or N) a column gives, by tier.
const WHEEL_COST: f64 = 1.0;
const RCS_COST: f64 = 1e3;
/// Per radian of gimbal deflection: centres gimbals nothing asks for.
const GIMBAL_CENTRING: f64 = 1e-6;

/// Stage 3's price of a column's setting, per unit of its size (CTL-18).
fn price(c: &Column) -> f64 {
    match c.tier {
        TIER_GIMBAL => GIMBAL_CENTRING,
        TIER_WHEEL => WHEEL_COST * norm(c.torque),
        _ => RCS_COST * (norm(c.torque) + norm(c.force)),
    }
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn sane(v: f64) -> bool {
    v.is_finite() && v.abs() <= LIMIT
}

/// Whether every number of the problem is in range.
fn sane_problem(acts: &Actuators, vectors: &[[f64; 3]]) -> bool {
    acts.columns.iter().all(|c| c.torque.iter().chain(&c.force).chain([&c.lo, &c.hi, &c.base]).all(|&v| sane(v)) && c.lo <= c.hi)
        && acts.columns.iter().filter(|c| c.tier == TIER_WHEEL).all(|c| c.lo.abs().max(c.hi.abs()) > 0.0)
        && acts.wheel_supply.values().all(|&v| sane(v) && v >= 0.0)
        && vectors.iter().flatten().all(|&v| sane(v))
}

const T_ROWS: [usize; 3] = [0, 1, 2];
const F_ROWS: [usize; 3] = [3, 4, 5];
/// `Σ (fp + fn) - budget = 0`: stage 2's limit on stray force.
const BUDGET_ROW: usize = 6;

/// The LP shared by every stage. Each actuator column's setting `d = base +
/// x` is split into `p - n`, `p, n >= 0`, so that `p + n` is its size
/// (stage 3's cost, and a wheel's draw on its supply). Rows, for each
/// component `i`:
///
/// - torque: `Σ torque_ij (p_j - n_j) + t_coef_i · s_t - tp_i + tn_i
///   = -T_eng_i + Σ torque_ij base_j`
/// - force:  `Σ force_ij (p_j - n_j) + f_coef_i · s_f - fp_i + fn_i
///   = Σ force_ij base_j`
///
/// and then `Σ (fp + fn) - budget = 0` (stage 2's limit on stray force)
/// and, for each wheel short of power, `Σ (p_j + n_j) / rated_j - use = 0`
/// with `use` at most its supply (POW-22).
///
/// `tp - tn` is the residual torque of stage 0; `fp - fn` the stray force of
/// stage 2. Each stage only changes bounds and costs.
struct Model {
    lp: Lp,
    p: Vec<usize>,
    n: Vec<usize>,
    /// Each column's bounds on `p` and `n`.
    bounds: Vec<[(f64, f64); 2]>,
    s_t: usize,
    s_f: usize,
    tp: [usize; 3],
    tn: [usize; 3],
    fp: [usize; 3],
    fn_: [usize; 3],
    budget: usize,
}

impl Model {
    /// The model with `s_t`, `s_f`, the stray force and the nozzles at zero:
    /// ready for stage 0. `t_coef` and `f_coef` are `-demand` (or minus a
    /// direction for authority). `every_wheel`: a supply row for every
    /// wheel, unlimited where it has no supply, so that the model's shape
    /// does not change as wheels' stores empty and fill.
    fn new(acts: &Actuators, engine_torque: [f64; 3], t_coef: [f64; 3], f_coef: [f64; 3], every_wheel: bool) -> Model {
        // A wheel short of power (POW-22) has a row of its own:
        // `Σ (p_j + n_j) / rated_j - use = 0`, `use <= supply`.
        let mut limited: Vec<(PartId, f64)> = Vec::new();
        for c in acts.columns.iter().filter(|c| c.tier == TIER_WHEEL) {
            let supply = acts.wheel_supply.get(&c.part).copied();
            if (every_wheel || supply.is_some()) && !limited.iter().any(|(p, _)| *p == c.part) {
                limited.push((c.part, supply.unwrap_or(INF)));
            }
        }
        let mut lp = Lp::new(BUDGET_ROW + 1 + limited.len());
        for i in 0..3 {
            let base_t: f64 = acts.columns.iter().map(|c| c.torque[i] * c.base).sum();
            let base_f: f64 = acts.columns.iter().map(|c| c.force[i] * c.base).sum();
            lp.set_rhs(T_ROWS[i], base_t - engine_torque[i]);
            lp.set_rhs(F_ROWS[i], base_f);
        }
        let (mut p, mut n, mut bounds) = (Vec::new(), Vec::new(), Vec::new());
        for c in &acts.columns {
            let (lo, hi) = (c.lo + c.base, c.hi + c.base);
            let b = [(lo.max(0.0), hi.max(0.0)), ((-hi).max(0.0), (-lo).max(0.0))];
            let supply_row = limited.iter().position(|(part, _)| c.tier == TIER_WHEEL && *part == c.part).map(|k| BUDGET_ROW + 1 + k);
            for (sign, (lo, hi), out) in [(1.0, b[0], &mut p), (-1.0, b[1], &mut n)] {
                let mut coeffs: Vec<(usize, f64)> = (0..3).flat_map(|i| [(T_ROWS[i], sign * c.torque[i]), (F_ROWS[i], sign * c.force[i])]).collect();
                if let Some(row) = supply_row {
                    coeffs.push((row, 1.0 / c.lo.abs().max(c.hi.abs())));
                }
                // Nozzles start shut (stage 0 has no RCS).
                let (lo, hi) = if c.tier == TIER_RCS { (0.0, 0.0) } else { (lo, hi) };
                let j = lp.add_col(0.0, lo, hi, &coeffs);
                // Every stage looks first at what stage 3 finds cheapest,
                // so that it has less to undo.
                lp.set_weight(j, 1.0 / (1.0 + price(c)));
                out.push(j);
            }
            bounds.push(b);
        }
        for (k, (_, supply)) in limited.iter().enumerate() {
            lp.add_col(0.0, 0.0, *supply, &[(BUDGET_ROW + 1 + k, -1.0)]);
        }
        let s_t = lp.add_col(0.0, 0.0, 0.0, &T_ROWS.map(|r| (r, t_coef[r])));
        let s_f = lp.add_col(0.0, 0.0, 0.0, &[0, 1, 2].map(|i| (F_ROWS[i], f_coef[i])));
        let tp = T_ROWS.map(|r| lp.add_col(1.0, 0.0, INF, &[(r, -1.0)]));
        let tn = T_ROWS.map(|r| lp.add_col(1.0, 0.0, INF, &[(r, 1.0)]));
        let fp = F_ROWS.map(|r| lp.add_col(0.0, 0.0, 0.0, &[(r, -1.0), (BUDGET_ROW, 1.0)]));
        let fn_ = F_ROWS.map(|r| lp.add_col(0.0, 0.0, 0.0, &[(r, 1.0), (BUDGET_ROW, 1.0)]));
        let budget = lp.add_col(0.0, 0.0, INF, &[(BUDGET_ROW, -1.0)]);
        Model { lp, p, n, bounds, s_t, s_f, tp, tn, fp, fn_, budget }
    }

    fn solve(&mut self, stage: &str) -> Option<()> {
        match self.lp.solve() {
            Ok(()) => Some(()),
            Err(e) => {
                log::warn!(target: "attitude", "allocator stage {stage}: {e:?}");
                None
            }
        }
    }

    /// Stage 0 (CTL-15): gimbals and wheels bring the engines' torque as
    /// near zero as they can. Afterwards what is left is held (the residual
    /// columns fixed where they ended), so the whole torque is that plus
    /// `s_t` times the demand, and the nozzles are free.
    fn cancel(&mut self, acts: &Actuators) -> Option<()> {
        self.solve("cancel")?;
        for c in self.tp.into_iter().chain(self.tn) {
            let v = self.lp.value(c);
            self.lp.set_cost(c, 0.0);
            self.lp.set_bounds(c, v, v);
        }
        for (j, c) in acts.columns.iter().enumerate() {
            if c.tier == TIER_RCS {
                let [(plo, phi), (nlo, nhi)] = self.bounds[j];
                self.lp.set_bounds(self.p[j], plo, phi);
                self.lp.set_bounds(self.n[j], nlo, nhi);
            }
        }
        Some(())
    }

    /// Maximise `col` from zero up to `hi`; returns its value.
    fn maximise(&mut self, col: usize, hi: f64, stage: &str) -> Option<f64> {
        self.maximise_from(col, hi, stage, None)
    }

    /// [`Model::maximise`], starting from the first of `starts` that is
    /// feasible (any start: from the basis the last solve left).
    fn maximise_from(&mut self, col: usize, hi: f64, stage: &str, starts: Option<&[&Basis]>) -> Option<f64> {
        self.lp.set_bounds(col, 0.0, hi);
        self.lp.set_cost(col, -1.0);
        let solved = match starts {
            Some(starts) => self.lp.solve_from(starts),
            None => self.lp.solve(),
        };
        self.lp.set_cost(col, 0.0);
        if let Err(e) = solved {
            log::warn!(target: "attitude", "allocator stage {stage}: {e:?}");
            return None;
        }
        Some(self.lp.value(col).clamp(0.0, hi))
    }

    /// Hold `col` at the value a stage found, less the solver's tolerance.
    fn hold(&mut self, col: usize, value: f64) {
        self.lp.set_bounds(col, (value - SLACK).max(0.0), value);
    }

    /// Let the stray force go free (stage 1: rotation first).
    fn free_force(&mut self) {
        for c in self.fp.into_iter().chain(self.fn_) {
            self.lp.set_bounds(c, 0.0, INF);
        }
    }

    /// Stage 2: the least stray force, then the largest share of the force
    /// asked for with no more stray force than that. Returns the stray
    /// force.
    fn force(&mut self, scale: f64) -> Option<f64> {
        self.free_force();
        for c in self.fp.into_iter().chain(self.fn_) {
            self.lp.set_cost(c, 1.0);
        }
        self.lp.set_bounds(self.s_f, 0.0, 1.0);
        self.solve("stray force")?;
        let stray: f64 = self.fp.iter().chain(&self.fn_).map(|&c| self.lp.value(c)).sum();
        for c in self.fp.into_iter().chain(self.fn_) {
            self.lp.set_cost(c, 0.0);
        }
        self.lp.set_bounds(self.budget, 0.0, stray + SLACK * (scale + stray));
        let s_f = self.maximise(self.s_f, 1.0, "force")?;
        self.hold(self.s_f, s_f);
        Some(stray)
    }

    /// Column `j`'s variable: its setting less its `base`.
    fn variable(&self, acts: &Actuators, j: usize) -> f64 {
        self.lp.value(self.p[j]) - self.lp.value(self.n[j]) - acts.columns[j].base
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

/// One level of the lexicographic program as it was solved (the replay's
/// trace): `lean` (the engines' torque left uncancelled, the sum of its
/// components' magnitudes, N m), `torque` (the share of the torque asked
/// for), `force` (the share of the force asked for; `stray` the least force
/// not along it, N), `cost` (the cheapest settings' price).
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub level: &'static str,
    pub objective: f64,
    pub stray: Option<f64>,
}

/// How hard each actuator works to give `demand` (CTL-14 to CTL-20), the
/// engines' own torque `engine_torque` cancelled first by gimbals and wheels
/// (CTL-15). Root axes; both vectors about `acts`' centre of mass.
pub fn allocate(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand) -> Allocation {
    allocate_explained(acts, engine_torque, demand, None)
}

/// [`allocate`], each level it solved pushed onto `levels` when asked for
/// (none for a problem refused or a level that failed, and the ones after
/// it). The answer is the same either way.
pub fn allocate_explained(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand, levels: Option<&mut Vec<Level>>) -> Allocation {
    if acts.columns.is_empty() {
        return Allocation::default();
    }
    if !sane_problem(acts, &[engine_torque, demand.torque, demand.force]) {
        log::warn!(target: "attitude", "allocator refused a problem with numbers out of range");
        return idle(acts);
    }
    solve_allocation(acts, engine_torque, demand, levels).unwrap_or_else(|| idle(acts))
}

fn solve_allocation(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand, mut levels: Option<&mut Vec<Level>>) -> Option<Allocation> {
    let neg = |v: [f64; 3]| v.map(|x| -x);
    let mut m = Model::new(acts, engine_torque, neg(demand.torque), neg(demand.force), false);
    m.cancel(acts)?;
    // Each level for the trace, worked out only when it is asked for.
    macro_rules! level {
        ($level:expr, $objective:expr, $stray:expr) => {
            if let Some(l) = levels.as_deref_mut() {
                l.push(Level { level: $level, objective: $objective, stray: $stray });
            }
        };
    }
    level!("lean", m.tp.iter().chain(&m.tn).map(|&c| m.lp.value(c)).sum(), None);

    // Stage 1: rotation first, stray force left free for now.
    m.free_force();
    let s_t = m.maximise(m.s_t, 1.0, "torque")?;
    m.hold(m.s_t, s_t);
    level!("torque", s_t, None);

    // Stage 2.
    let force_scale = 1.0 + norm(demand.force) + acts.columns.iter().map(|c| norm(c.force) * c.lo.abs().max(c.hi.abs())).sum::<f64>();
    let stray = m.force(force_scale)?;
    level!("force", m.lp.value(m.s_f), Some(stray));

    // Stage 3: the cheapest way (CTL-18), on each setting's size.
    for (j, c) in acts.columns.iter().enumerate() {
        let cost = price(c);
        m.lp.set_cost(m.p[j], cost);
        m.lp.set_cost(m.n[j], cost);
    }
    m.solve("cost")?;
    level!("cost", m.lp.objective(), None);
    Some(settings(acts, |j| m.variable(acts, j)))
}

/// The vessel's attitude authority (CTL-5): from what is left once gimbals
/// and wheels have cancelled the engines' own torque (CTL-15), the most
/// torque about each control axis (`axes`: pitch, yaw, roll, unit vectors in
/// root axes) each way with no torque about the other two and no net force,
/// and the most force along each (+x right, +y ventral, +z forward) each way with none
/// across it and no torque beyond that leftover. Only RCS gives force
/// (CTL-19). Zero where nothing can act.
pub fn authority(acts: &Actuators, engine_torque: [f64; 3], axes: &[[f64; 3]; 3]) -> Authority {
    authority_from(acts, engine_torque, axes, &[]).authority
}

/// What [`authority_from`] worked out.
struct Worked {
    authority: Authority,
    /// The basis each of the twelve programs ended on.
    bases: Vec<Basis>,
    /// Which of the twelve failed (in [`Authority::slot`] order); a failed
    /// one is zero in `authority`. All of them when the problem was refused
    /// or the cancelling failed; none when nothing can act.
    failed: [bool; 12],
}

impl Authority {
    /// The twelve figures in the order [`authority_from`] works them out:
    /// per axis, torque that way, force that way, torque the other way,
    /// force the other way.
    fn slot(&mut self, k: usize) -> &mut f64 {
        let (a, rest) = (k / 4, k % 4);
        match rest {
            0 => &mut self.torque_pos[a],
            1 => &mut self.force_pos[a],
            2 => &mut self.torque_neg[a],
            _ => &mut self.force_neg[a],
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Programs of [`authority_from`] made to fail, by [`Authority::slot`]
    /// index, for tests.
    static FAIL_PROGRAMS: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

/// [`authority`], each of its twelve programs started from the basis of
/// the same program in `previous` where that is feasible, else from the
/// vertex the cancelling ended on.
fn authority_from(acts: &Actuators, engine_torque: [f64; 3], axes: &[[f64; 3]; 3], previous: &[Basis]) -> Worked {
    let mut out = Worked { authority: Authority::default(), bases: Vec::new(), failed: [false; 12] };
    if acts.columns.is_empty() {
        return out;
    }
    out.failed = [true; 12];
    if !sane_problem(acts, &[engine_torque, axes[0], axes[1], axes[2]]) {
        log::warn!(target: "attitude", "authority refused a problem with numbers out of range");
        return out;
    }
    let mut m = Model::new(acts, engine_torque, [0.0; 3], [0.0; 3], true);
    if m.cancel(acts).is_none() {
        return out;
    }
    let cancelled: Basis = m.lp.basis();
    for k in 0..12 {
        let (a, sign) = (k / 4, if k % 4 < 2 { 1.0 } else { -1.0 });
        for i in 0..3 {
            m.lp.set_coef(T_ROWS[i], m.s_t, -sign * axes[a][i]);
            m.lp.set_coef(F_ROWS[i], m.s_f, -sign * axes[a][i]);
        }
        let (col, stage) = if k % 2 == 0 { (m.s_t, "torque authority") } else { (m.s_f, "force authority") };
        let starts: Vec<&Basis> = previous.get(k).into_iter().chain([&cancelled]).collect();
        let found = m.maximise_from(col, INF, stage, Some(&starts));
        #[cfg(test)]
        let found = found.filter(|_| FAIL_PROGRAMS.with(|f| f.get()) & (1 << k) == 0);
        out.failed[k] = found.is_none();
        *out.authority.slot(k) = found.unwrap_or(0.0);
        out.bases.push(m.lp.basis());
        m.lp.set_bounds(col, 0.0, 0.0);
    }
    out
}

/// How far a number behind a vessel's authority may move before the
/// authority is worked out again: the 2 % its topic is resent for.
const AUTHORITY_DRIFT: f64 = 0.02;

/// One column of [`AuthorityInputs`]: part, kind, torque, force, and the
/// bounds of its whole setting (`base` added back, so a gimbal moving
/// within its range does not move them).
type InputColumn = (PartId, Kind, [f64; 3], [f64; 3], f64, f64);

/// What a vessel's authority is worked out from: [`authority`]'s inputs,
/// as the problem sees them.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthorityInputs {
    columns: Vec<InputColumn>,
    supply: Vec<(PartId, f64)>,
    /// The engines' torque as the problem sees it: less what the gimbals'
    /// deflections give (`Σ torque · base`).
    engine: [f64; 3],
    axes: [[f64; 3]; 3],
}

impl AuthorityInputs {
    pub fn new(acts: &Actuators, engine_torque: [f64; 3], axes: &[[f64; 3]; 3]) -> AuthorityInputs {
        let mut engine = engine_torque;
        for c in &acts.columns {
            for (e, t) in engine.iter_mut().zip(c.torque) {
                *e -= t * c.base;
            }
        }
        AuthorityInputs {
            columns: acts.columns.iter().map(|c| (c.part, c.kind, c.torque, c.force, c.lo + c.base, c.hi + c.base)).collect(),
            supply: acts.wheel_supply.iter().map(|(p, s)| (*p, *s)).collect(),
            engine,
            axes: *axes,
        }
    }

    /// The same actuators and axes, and no number moved by more than
    /// [`AUTHORITY_DRIFT`] of its size. A torque or force is measured against
    /// the largest any column gives, too (a nozzle firing nearly through the
    /// centre of mass gives almost none, and its share of the authority is
    /// as small), and the engines' torque against the most torque any one
    /// column can give.
    fn near(&self, now: &AuthorityInputs) -> bool {
        let largest = |f: fn(&InputColumn) -> [f64; 3]| self.columns.iter().chain(&now.columns).map(|c| norm(f(c))).fold(0.0f64, f64::max);
        let (torque_floor, force_floor) = (0.01 * largest(|c| c.2), 0.01 * largest(|c| c.3));
        let reach = self.columns.iter().chain(&now.columns).map(|c| norm(c.2) * c.4.abs().max(c.5.abs())).fold(0.0f64, f64::max);
        self.columns.len() == now.columns.len()
            && self.columns.iter().zip(&now.columns).all(|(a, b)| {
                a.0 == b.0
                    && a.1 == b.1
                    && near3(a.2, b.2, torque_floor)
                    && near3(a.3, b.3, force_floor)
                    && near(a.4, b.4, 0.0)
                    && near(a.5, b.5, 0.0)
            })
            && self.supply.len() == now.supply.len()
            && self.supply.iter().zip(&now.supply).all(|(a, b)| a.0 == b.0 && near(a.1, b.1, 0.0))
            && near3(self.engine, now.engine, reach)
            && (0..3).all(|a| near3(self.axes[a], now.axes[a], 1.0))
    }
}

fn near(a: f64, b: f64, floor: f64) -> bool {
    (a - b).abs() <= AUTHORITY_DRIFT * a.abs().max(b.abs()).max(floor)
}

fn near3(a: [f64; 3], b: [f64; 3], floor: f64) -> bool {
    norm([a[0] - b[0], a[1] - b[1], a[2] - b[2]]) <= AUTHORITY_DRIFT * norm(a).max(norm(b)).max(floor)
}

/// An authority, what it was worked out from, and the bases its programs
/// ended on (to start from when it is worked out again). Frame state, never
/// saved.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptAuthority {
    pub authority: Authority,
    inputs: AuthorityInputs,
    bases: Vec<Basis>,
    /// Some program failed: the figure it should have given is the one
    /// kept before (or zero), and the next frame works it out again.
    incomplete: bool,
}

impl KeptAuthority {
    /// The authority for `inputs` (made from the same `acts`, `engine_torque`
    /// and `axes`), from `previous`'s bases where they serve. A figure whose
    /// program fails keeps `previous`'s (zero without one).
    pub fn work_out(acts: &Actuators, engine_torque: [f64; 3], axes: &[[f64; 3]; 3], inputs: AuthorityInputs, previous: Option<&KeptAuthority>) -> KeptAuthority {
        let mut worked = authority_from(acts, engine_torque, axes, previous.map_or(&[], |p| &p.bases));
        if let Some(p) = previous {
            let mut before = p.authority;
            for k in (0..12).filter(|&k| worked.failed[k]) {
                *worked.authority.slot(k) = *before.slot(k);
            }
        }
        let incomplete = worked.failed.iter().any(|f| *f);
        KeptAuthority { authority: worked.authority, inputs, bases: worked.bases, incomplete }
    }

    /// Whether this authority stands for `now`: every program succeeded and
    /// nothing moved beyond [`AuthorityInputs::near`].
    pub fn stands_for(&self, now: &AuthorityInputs) -> bool {
        !self.incomplete && self.inputs.near(now)
    }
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
    fn ctl_5_a_failed_program_is_not_kept() {
        // A program that fails keeps the figure worked out before (zero
        // with none), and the next frame works it out again: an axis is
        // never left dead on a vessel that does not change.
        let mut columns = wheels(1, 50.0, &IDENTITY);
        columns.extend(symmetric_rcs(2, 400.0));
        let acts = Actuators { columns, ..Default::default() };
        let inputs = || AuthorityInputs::new(&acts, [0.0; 3], &IDENTITY);
        let good = authority(&acts, [0.0; 3], &IDENTITY);
        assert!(good.torque_pos[0] > 0.0 && good.force_neg[2] > 0.0, "{good:?}");
        let fail = |mask: u16| FAIL_PROGRAMS.with(|f| f.set(mask));

        // Pitch up (slot 0) and backward force (slot 11) fail, nothing kept.
        fail(1 | 1 << 11);
        let first = KeptAuthority::work_out(&acts, [0.0; 3], &IDENTITY, inputs(), None);
        fail(0);
        assert_eq!((first.authority.torque_pos[0], first.authority.force_neg[2]), (0.0, 0.0));
        assert_eq!(first.authority.torque_neg, good.torque_neg);
        assert!(!first.stands_for(&inputs()), "worked out again next frame");

        // The next frame recovers both.
        let second = KeptAuthority::work_out(&acts, [0.0; 3], &IDENTITY, inputs(), Some(&first));
        assert_eq!(second.authority, good);
        assert!(second.stands_for(&inputs()));

        // Failing again with a good one kept: the kept figure stands in.
        fail(1);
        let third = KeptAuthority::work_out(&acts, [0.0; 3], &IDENTITY, inputs(), Some(&second));
        fail(0);
        assert_eq!(third.authority, good);
        assert!(!third.stands_for(&inputs()));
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
