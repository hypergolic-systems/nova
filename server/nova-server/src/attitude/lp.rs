//! A small dense linear program, `minimise c·x subject to A x = b,
//! lo <= x <= hi`, solved by the bounded primal simplex method with the
//! basis inverse kept explicitly: the allocator's solver
//! ([`super::allocate`]).
//!
//! The allocator's problems have a handful of rows (torque, force, a few
//! limits) and a few hundred columns, and are solved in stages that each
//! change only bounds and costs. For that shape a general solver's fixed
//! cost per run is most of the time; this one keeps the basis between
//! stages, so a stage starts from the vertex the last one ended on and
//! usually takes a few pivots.
//!
//! Every loop runs in a fixed order over plain `f64` arithmetic, so the same
//! calls give the same bits. A basis that is no longer feasible after a
//! change (or that will not factor) is dropped and the problem is started
//! again from an artificial basis (phase 1). Degenerate stalling switches
//! pricing to Bland's rule; an iteration cap ends anything else.

/// Unbounded, as a bound.
pub const INF: f64 = f64::INFINITY;


/// Reduced costs within this (relative to the sizes they were computed
/// from) are taken as zero.
const DUAL_TOL: f64 = 1e-11;
/// Pivot elements below this share of the largest in the column are not
/// pivoted on.
const PIVOT_TOL: f64 = 1e-9;
/// How far past a bound (relative to its size) a basic variable may be
/// left: Harris's ratio test, and the feasibility check of a warm basis.
const PRIMAL_TOL: f64 = 1e-9;
/// Pivots between refactorisations of the basis inverse.
const REFACTOR_EVERY: usize = 32;
/// Pivots after which a solve's answer is worked out from a fresh inverse.
const REFINE_AFTER: usize = 8;
/// Degenerate pivots in a row before pricing switches to Bland's rule.
const STALL: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Lower,
    Upper,
    /// Nonbasic and free: held at zero.
    Zero,
    Basic,
}

/// Why a solve gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Infeasible,
    Unbounded,
    /// The iteration cap was reached.
    Stalled,
}

/// A basis to start from: which column is basic in each row, and at which
/// bound each other one stands. Any program of the same shape can start
/// from it if it is feasible there.
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    head: Vec<usize>,
    at: Vec<At>,
}

#[derive(Clone, Debug)]
pub struct Lp {
    m: usize,
    /// Structural columns; the `m` artificial columns follow them once a
    /// solve has started.
    n: usize,
    b: Vec<f64>,
    /// Column-major: column `j` is `a[j * m..(j + 1) * m]`.
    a: Vec<f64>,
    c: Vec<f64>,
    /// Pricing's preference among columns (1 unless set): which of the
    /// improving columns enters first. It changes the path, never the
    /// optimum.
    weight: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    x: Vec<f64>,
    at: Vec<At>,
    /// The basic column of each row (`m` entries once there is a basis).
    head: Vec<usize>,
    /// Row-major `m × m`.
    binv: Vec<f64>,
    /// Whether `binv` is the inverse of the basis `head` names.
    binv_valid: bool,
    /// The matrix row by row (`m × total`), for pricing: long runs the
    /// compiler can vectorise. Rebuilt when columns are added.
    rows: Vec<f64>,
    /// Each column's size (sum of magnitudes), for its reduced cost's
    /// tolerance; kept with `rows`.
    size: Vec<f64>,
}

impl Lp {
    /// An empty program of `m` rows, every right-hand side zero.
    pub fn new(m: usize) -> Lp {
        Lp { m, n: 0, b: vec![0.0; m], a: Vec::new(), c: Vec::new(), weight: Vec::new(), lo: Vec::new(), hi: Vec::new(), x: Vec::new(), at: Vec::new(), head: Vec::new(), binv: Vec::new(), binv_valid: false, rows: Vec::new(), size: Vec::new() }
    }

    pub fn set_rhs(&mut self, row: usize, value: f64) {
        self.b[row] = value;
    }

    /// Append a structural column; only before the first solve.
    pub fn add_col(&mut self, cost: f64, lo: f64, hi: f64, coeffs: &[(usize, f64)]) -> usize {
        debug_assert!(self.head.is_empty(), "columns are added before the first solve");
        let j = self.n;
        self.a.extend(std::iter::repeat_n(0.0, self.m));
        for &(row, v) in coeffs {
            self.a[j * self.m + row] += v;
        }
        self.c.push(cost);
        self.weight.push(1.0);
        self.lo.push(lo);
        self.hi.push(hi);
        self.x.push(0.0);
        self.at.push(At::Lower);
        self.n += 1;
        j
    }

    pub fn set_bounds(&mut self, j: usize, lo: f64, hi: f64) {
        self.lo[j] = lo;
        self.hi[j] = hi;
    }

    pub fn set_cost(&mut self, j: usize, cost: f64) {
        self.c[j] = cost;
    }

    /// How strongly pricing prefers column `j` (> 0; default 1).
    pub fn set_weight(&mut self, j: usize, weight: f64) {
        self.weight[j] = weight;
    }

    pub fn set_coef(&mut self, row: usize, j: usize, value: f64) {
        self.a[j * self.m + row] = value;
        if !self.rows.is_empty() {
            let total = self.total();
            self.rows[row * total + j] = value;
            self.size[j] = self.col(j).iter().map(|v| v.abs()).sum();
        }
        if self.at.get(j) == Some(&At::Basic) {
            self.binv_valid = false;
        }
    }

    /// The value of a structural column at the last solve.
    pub fn value(&self, j: usize) -> f64 {
        self.x[j]
    }

    /// The objective at the last solve: each structural column's cost
    /// times its value.
    pub fn objective(&self) -> f64 {
        (0..self.n).map(|j| self.c[j] * self.x[j]).sum()
    }

    /// The current basis, to start a later solve from.
    pub fn basis(&self) -> Basis {
        Basis { head: self.head.clone(), at: self.at.clone() }
    }

    fn total(&self) -> usize {
        self.c.len()
    }

    fn col(&self, j: usize) -> &[f64] {
        &self.a[j * self.m..(j + 1) * self.m]
    }

    /// Solve from the basis left by the last solve, or from scratch.
    pub fn solve(&mut self) -> Result<(), Failure> {
        let ready = !self.head.is_empty() && self.warm();
        self.finish(ready)
    }

    /// Solve from the first of `starts` that is of this program's shape and
    /// feasible in it now, or from scratch.
    pub fn solve_from(&mut self, starts: &[&Basis]) -> Result<(), Failure> {
        let ready = !self.head.is_empty() && starts.iter().any(|b| self.adopt(b) && self.warm());
        self.finish(ready)
    }

    fn adopt(&mut self, basis: &Basis) -> bool {
        let fits = basis.head.len() == self.m && basis.at.len() == self.total();
        if fits {
            if self.head != basis.head {
                self.binv_valid = false;
            }
            self.head.clone_from(&basis.head);
            self.at.clone_from(&basis.at);
        }
        fits
    }

    fn finish(&mut self, ready: bool) -> Result<(), Failure> {
        if !ready {
            self.phase_one()?;
        }
        let cost = self.c.clone();
        self.iterate(&cost)
    }

    /// Put each nonbasic column at its bound, refactor and recompute the
    /// basic values. Whether the basis is still feasible.
    fn warm(&mut self) -> bool {
        for j in 0..self.total() {
            if self.at[j] != At::Basic {
                self.place(j);
            }
        }
        if !self.binv_valid && !self.refactor() {
            return false;
        }
        self.basic_values();
        self.head.iter().all(|&k| self.x[k] >= self.lo[k] - tol(self.lo[k]) && self.x[k] <= self.hi[k] + tol(self.hi[k]))
    }

    /// A nonbasic column at the bound its status names, or the nearest one
    /// there is.
    fn place(&mut self, j: usize) {
        let (lo, hi) = (self.lo[j], self.hi[j]);
        let at = match self.at[j] {
            At::Upper if hi.is_finite() => At::Upper,
            _ if lo.is_finite() => At::Lower,
            _ if hi.is_finite() => At::Upper,
            _ => At::Zero,
        };
        self.at[j] = at;
        self.x[j] = match at {
            At::Lower => lo,
            At::Upper => hi,
            _ => 0.0,
        };
    }

    /// Start again: every structural column nonbasic at a bound, and an
    /// artificial column per row carrying what is left of its right-hand
    /// side; then minimise the artificials' sum. They are fixed at zero
    /// afterwards.
    fn phase_one(&mut self) -> Result<(), Failure> {
        let (m, n) = (self.m, self.n);
        self.a.truncate(n * m);
        self.c.truncate(n);
        self.weight.truncate(n);
        self.lo.truncate(n);
        self.hi.truncate(n);
        self.x.truncate(n);
        self.at.truncate(n);
        for j in 0..n {
            self.at[j] = At::Lower;
            self.place(j);
        }
        let mut residual = self.b.clone();
        for j in 0..n {
            let xj = self.x[j];
            if xj != 0.0 {
                for (r, &v) in residual.iter_mut().zip(self.col(j)) {
                    *r -= v * xj;
                }
            }
        }
        self.head.clear();
        self.rows.clear();
        self.binv = vec![0.0; m * m];
        self.binv_valid = true;
        for (i, &r) in residual.iter().enumerate() {
            let sign = if r >= 0.0 { 1.0 } else { -1.0 };
            let j = self.c.len();
            self.a.extend((0..m).map(|k| if k == i { sign } else { 0.0 }));
            self.c.push(0.0);
            self.weight.push(1.0);
            self.lo.push(0.0);
            self.hi.push(INF);
            self.x.push(r.abs());
            self.at.push(At::Basic);
            self.head.push(j);
            self.binv[i * m + i] = sign;
        }
        let mut cost = vec![0.0; self.total()];
        cost[n..].fill(1.0);
        let solved = self.iterate(&cost);
        let scale = 1.0 + self.b.iter().fold(0.0f64, |s, v| s.max(v.abs()));
        let left: f64 = (n..self.total()).map(|j| self.x[j]).sum();
        // Fixed whatever came of it, so that no later solve can use them.
        for j in n..self.total() {
            self.lo[j] = 0.0;
            self.hi[j] = 0.0;
            if self.at[j] != At::Basic {
                self.x[j] = 0.0;
                self.at[j] = At::Lower;
            }
        }
        solved?;
        if left > PRIMAL_TOL * scale {
            return Err(Failure::Infeasible);
        }
        Ok(())
    }

    /// The basis inverse from scratch (Gauss-Jordan, partial pivoting).
    /// False if the basis is singular.
    fn refactor(&mut self) -> bool {
        let m = self.m;
        self.binv_valid = false;
        if self.head.len() != m {
            return false;
        }
        // [B | I], row-major, width 2m.
        let w = 2 * m;
        let mut t = vec![0.0; m * w];
        for (i, &k) in self.head.iter().enumerate() {
            for r in 0..m {
                t[r * w + i] = self.a[k * m + r];
            }
        }
        for r in 0..m {
            t[r * w + m + r] = 1.0;
        }
        let scale = t.iter().fold(0.0f64, |s, v| s.max(v.abs())).max(1e-300);
        for col in 0..m {
            let (p, big) = (col..m).map(|r| (r, t[r * w + col].abs())).fold((col, -1.0), |best, cur| if cur.1 > best.1 { cur } else { best });
            if big <= 1e-13 * scale {
                return false;
            }
            if p != col {
                for k in 0..w {
                    t.swap(p * w + k, col * w + k);
                }
            }
            let inv = 1.0 / t[col * w + col];
            for k in 0..w {
                t[col * w + k] *= inv;
            }
            for r in 0..m {
                let f = t[r * w + col];
                if r != col && f != 0.0 {
                    for k in 0..w {
                        t[r * w + k] -= f * t[col * w + k];
                    }
                }
            }
        }
        self.binv.resize(m * m, 0.0);
        for r in 0..m {
            self.binv[r * m..(r + 1) * m].copy_from_slice(&t[r * w + m..(r + 1) * w]);
        }
        self.binv_valid = true;
        true
    }

    /// The basic values from the nonbasic ones: `x_B = B⁻¹ (b - N x_N)`.
    fn basic_values(&mut self) {
        let m = self.m;
        let mut rhs = self.b.clone();
        for j in 0..self.total() {
            let xj = self.x[j];
            if self.at[j] != At::Basic && xj != 0.0 {
                for (r, &v) in rhs.iter_mut().zip(self.col(j)) {
                    *r -= v * xj;
                }
            }
        }
        for i in 0..m {
            let row = &self.binv[i * m..(i + 1) * m];
            self.x[self.head[i]] = row.iter().zip(&rhs).map(|(a, b)| a * b).sum();
        }
    }

    /// Primal simplex on `cost` from a feasible basis.
    fn iterate(&mut self, cost: &[f64]) -> Result<(), Failure> {
        let (m, total) = (self.m, self.total());
        if self.rows.is_empty() {
            self.rows = vec![0.0; m * total];
            self.size = vec![0.0; total];
            for j in 0..total {
                for (k, &v) in self.a[j * m..(j + 1) * m].iter().enumerate() {
                    self.rows[k * total + j] = v;
                    self.size[j] += v.abs();
                }
            }
        }
        // Lent out for the loop, which changes the basis but not the matrix.
        let rows = std::mem::take(&mut self.rows);
        let size = std::mem::take(&mut self.size);
        let result = self.pivot_until_optimal(cost, &rows, &size);
        self.rows = rows;
        self.size = size;
        result
    }

    fn pivot_until_optimal(&mut self, cost: &[f64], rows: &[f64], size: &[f64]) -> Result<(), Failure> {
        let m = self.m;
        let total = self.total();
        let cap = 50 * (total + m) + 100;
        let mut y = vec![0.0; m];
        let mut alpha = vec![0.0; m];
        let mut degenerate = 0;
        let mut since_refactor = 0;
        // Columns that can move at all; bounds do not change in here.
        let active: Vec<usize> = (0..total).filter(|&j| self.lo[j] != self.hi[j]).collect();
        let mut d = vec![0.0; total];
        let mut dtol = vec![0.0; total];
        // Reduced costs change with the basis only: a bound flip keeps them.
        let mut stale = true;
        for _ in 0..cap {
            if stale {
                // Duals: y = c_B B⁻¹.
                y.fill(0.0);
                for (i, &k) in self.head.iter().enumerate() {
                    let ck = cost[k];
                    if ck != 0.0 {
                        for (yk, &v) in y.iter_mut().zip(&self.binv[i * m..(i + 1) * m]) {
                            *yk += ck * v;
                        }
                    }
                }
                // d = c - Aᵀ y, every column (basic ones come to zero).
                d.copy_from_slice(cost);
                for (k, &yk) in y.iter().enumerate() {
                    if yk != 0.0 {
                        for (dj, &v) in d.iter_mut().zip(&rows[k * total..(k + 1) * total]) {
                            *dj -= yk * v;
                        }
                    }
                }
                let ymax = y.iter().fold(0.0f64, |s, v| s.max(v.abs()));
                for &j in &active {
                    dtol[j] = DUAL_TOL * (1.0 + cost[j].abs() + ymax * size[j]);
                }
                stale = false;
            }
            // Pricing: the largest weighted reduced cost (Dantzig's rule),
            // the first eligible column (Bland's) while stalled.
            let bland = degenerate >= STALL;
            let mut entering: Option<(usize, f64, f64)> = None;
            for &j in &active {
                let (dj, tol) = (d[j], dtol[j]);
                let dir = match self.at[j] {
                    At::Basic => continue,
                    At::Lower if dj < -tol => 1.0,
                    At::Upper if dj > tol => -1.0,
                    At::Zero if dj.abs() > tol => -dj.signum(),
                    _ => continue,
                };
                let score = dj.abs() * self.weight[j];
                if entering.is_none_or(|(_, _, best)| score > best) {
                    entering = Some((j, dir, score));
                    if bland {
                        break;
                    }
                }
            }
            let Some((q, dir, _)) = entering else {
                // The values again from the inverse, refactored first after
                // many updates.
                if since_refactor >= REFINE_AFTER {
                    if self.refactor() {
                        self.basic_values();
                    }
                } else if since_refactor > 0 {
                    self.basic_values();
                }
                return Ok(());
            };

            // alpha = B⁻¹ a_q; basic i moves at -dir · alpha_i per unit step.
            let aq = &self.a[q * m..(q + 1) * m];
            for (i, ai) in alpha.iter_mut().enumerate() {
                *ai = self.binv[i * m..(i + 1) * m].iter().zip(aq).map(|(a, b)| a * b).sum();
            }
            let amax = alpha.iter().fold(0.0f64, |s, v| s.max(v.abs()));
            let ptol = PIVOT_TOL * amax;

            // Harris's ratio test: the longest step with every basic within
            // its bounds plus tolerance, then among the rows that bind
            // within it the largest pivot.
            let limit = |i: usize, slack: bool| -> Option<f64> {
                if alpha[i].abs() <= ptol || alpha[i] == 0.0 {
                    return None;
                }
                let k = self.head[i];
                let rate = -dir * alpha[i];
                let room = if rate < 0.0 {
                    self.x[k] - self.lo[k] + if slack { tol(self.lo[k]) } else { 0.0 }
                } else {
                    self.hi[k] - self.x[k] + if slack { tol(self.hi[k]) } else { 0.0 }
                };
                room.is_finite().then(|| room.max(0.0) / rate.abs())
            };
            let bound = (0..m).filter_map(|i| limit(i, true)).fold(INF, f64::min);
            let mut leave: Option<(usize, f64)> = None;
            for i in 0..m {
                if let Some(t) = limit(i, false) {
                    if t <= bound {
                        let better = match leave {
                            None => true,
                            Some((r, _)) if bland => self.head[i] < self.head[r],
                            Some((r, _)) => alpha[i].abs() > alpha[r].abs(),
                        };
                        if better {
                            leave = Some((i, t));
                        }
                    }
                }
            }
            let range = self.hi[q] - self.lo[q];
            let flip = range.is_finite() && leave.is_none_or(|(_, t)| range <= t);
            if leave.is_none() && !flip {
                return Err(Failure::Unbounded);
            }
            let theta = if flip { range } else { leave.map_or(0.0, |(_, t)| t) };

            self.x[q] += dir * theta;
            for i in 0..m {
                let k = self.head[i];
                self.x[k] -= dir * theta * alpha[i];
            }
            if flip {
                self.at[q] = if dir > 0.0 { At::Upper } else { At::Lower };
                self.x[q] = if dir > 0.0 { self.hi[q] } else { self.lo[q] };
            } else if let Some((r, _)) = leave {
                let k = self.head[r];
                let falls = -dir * alpha[r] < 0.0;
                self.at[k] = if falls { At::Lower } else { At::Upper };
                self.x[k] = if falls { self.lo[k] } else { self.hi[k] };
                self.at[q] = At::Basic;
                self.head[r] = q;
                stale = true;
                // B⁻¹ for the new basis: eliminate column q but in row r.
                let inv = 1.0 / alpha[r];
                for v in &mut self.binv[r * m..(r + 1) * m] {
                    *v *= inv;
                }
                for i in 0..m {
                    let f = alpha[i];
                    if i != r && f != 0.0 {
                        for k in 0..m {
                            self.binv[i * m + k] -= f * self.binv[r * m + k];
                        }
                    }
                }
                since_refactor += 1;
                if since_refactor >= REFACTOR_EVERY {
                    if !self.refactor() {
                        return Err(Failure::Stalled);
                    }
                    self.basic_values();
                    since_refactor = 0;
                }
            }
            degenerate = if theta == 0.0 { degenerate + 1 } else { 0 };
        }
        Err(Failure::Stalled)
    }
}

/// How far past a bound of this size a value may stand.
fn tol(bound: f64) -> f64 {
    if bound.is_finite() {
        PRIMAL_TOL * (1.0 + bound.abs())
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bounded_program() {
        // max x + 2y (min -x - 2y), x + y + s = 4, x in [0, 3], y in [0, 2],
        // s >= 0: y = 2, x = 2.
        let mut lp = Lp::new(1);
        lp.set_rhs(0, 4.0);
        let x = lp.add_col(-1.0, 0.0, 3.0, &[(0, 1.0)]);
        let y = lp.add_col(-2.0, 0.0, 2.0, &[(0, 1.0)]);
        lp.add_col(0.0, 0.0, INF, &[(0, 1.0)]);
        lp.solve().unwrap();
        assert!((lp.value(x) - 2.0).abs() < 1e-12 && (lp.value(y) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn equalities_free_columns_and_warm_starts() {
        // x - y = 1, x + y = 5 with x, y free: x = 3, y = 2 whatever the
        // cost; then y held at [0, 1]: infeasible; then released again.
        let mut lp = Lp::new(2);
        lp.set_rhs(0, 1.0);
        lp.set_rhs(1, 5.0);
        let x = lp.add_col(1.0, -INF, INF, &[(0, 1.0), (1, 1.0)]);
        let y = lp.add_col(-1.0, -INF, INF, &[(0, -1.0), (1, 1.0)]);
        lp.solve().unwrap();
        assert!((lp.value(x) - 3.0).abs() < 1e-12 && (lp.value(y) - 2.0).abs() < 1e-12);
        let warm = lp.basis();
        lp.set_bounds(y, 0.0, 1.0);
        assert_eq!(lp.solve(), Err(Failure::Infeasible));
        lp.set_bounds(y, -INF, INF);
        lp.solve_from(&[&warm]).unwrap();
        assert!((lp.value(x) - 3.0).abs() < 1e-12);
    }

    #[test]
    fn unbounded() {
        let mut lp = Lp::new(1);
        lp.add_col(-1.0, 0.0, INF, &[(0, 1.0)]);
        lp.add_col(0.0, 0.0, INF, &[(0, -1.0)]);
        assert_eq!(lp.solve(), Err(Failure::Unbounded));
    }

    #[test]
    fn stages_keep_the_basis() {
        // Lexicographic: the largest t with x + y = t, x <= 1, y <= 2; then
        // with t held, the least 3x + y.
        let mut lp = Lp::new(1);
        let x = lp.add_col(0.0, 0.0, 1.0, &[(0, 1.0)]);
        let y = lp.add_col(0.0, 0.0, 2.0, &[(0, 1.0)]);
        let t = lp.add_col(-1.0, 0.0, 2.5, &[(0, -1.0)]);
        lp.solve().unwrap();
        assert!((lp.value(t) - 2.5).abs() < 1e-12);
        lp.set_cost(t, 0.0);
        lp.set_bounds(t, 2.5, 2.5);
        lp.set_cost(x, 3.0);
        lp.set_cost(y, 1.0);
        lp.solve().unwrap();
        assert!((lp.value(x) - 0.5).abs() < 1e-12 && (lp.value(y) - 2.0).abs() < 1e-12);
    }
}
