//! Safe wrapper around the HiGHS LP solver. The whole point of this
//! crate is to quarantine the unsafe `highs-sys` FFI surface so that
//! `nova-sim` (and any future LP-using crate) can stay all-safe.
//!
//! ## Why not the `highs` crate from crates.io
//!
//! The published `highs` crate exposes `change_col_*` but no row-bound
//! or single-coefficient mutation. `ProcessFlowSystem` depends on
//! warm-start re-solves: the priority loop alone fires up to
//! `(active.len() + 1)` re-solves per tick on the same model. Going
//! through `Highs_changeRowBounds` / `Highs_changeCoeff` keeps the
//! simplex basis warm; rebuilding the model would discard it.
//!
//! ## Lifecycle
//!
//! ```ignore
//! use nova_highs::{Highs, Sense, INFINITY};
//!
//! let mut h = Highs::new();
//! let x = h.add_column(/*cost=*/ 1.0, 0.0, INFINITY);
//! let y = h.add_column(2.0, 0.0, INFINITY);
//! let _r = h.add_row(0.0, 10.0, &[(x, 1.0), (y, 1.0)]);
//! h.set_sense(Sense::Maximize);
//! let cols = h.solve().expect("optimal");
//! // Mutate, re-solve — basis is warm.
//! h.set_col_cost(x, 3.0);
//! let cols2 = h.solve().expect("optimal");
//! ```
//!
//! ## Threading
//!
//! `Highs` is `Send` and not `Sync`: a handle may be moved to another
//! thread, and is used by one thread at a time (every call that touches
//! the C++ object goes through the handle, and `&Highs` cannot be shared
//! across threads). That is what lets a simulation that owns a solver be
//! advanced on a worker thread and handed back. The safety argument, and
//! what was checked in the HiGHS source to make it, is at the
//! `unsafe impl Send` below.
//!
//! Every handle is created with HiGHS's `threads` option at 1. Do not
//! raise it: HiGHS keeps one scheduler per OS thread, sized by the first
//! solve on that thread, and refuses a solve whose `threads` differs from
//! it. With every handle at 1, any handle can be solved on any thread.

use std::ffi::CString;
use std::os::raw::c_void;
use std::ptr;

use highs_sys::{
    HighsInt, Highs_addCol, Highs_addRow, Highs_changeCoeff, Highs_changeColBounds,
    Highs_changeColCost, Highs_changeObjectiveSense, Highs_changeRowBounds, Highs_create,
    Highs_destroy, Highs_getBasis, Highs_getIntInfoValue, Highs_getModelStatus, Highs_getNumCol,
    Highs_getNumNz, Highs_getNumRow, Highs_getObjectiveValue, Highs_getSolution, Highs_passHessian,
    Highs_run, Highs_setBasis,
    Highs_setBoolOptionValue, Highs_setDoubleOptionValue, Highs_setIntOptionValue,
    Highs_setStringOptionValue,
    MODEL_STATUS_INFEASIBLE,
    MODEL_STATUS_OPTIMAL, MODEL_STATUS_UNBOUNDED, OBJECTIVE_SENSE_MAXIMIZE,
    OBJECTIVE_SENSE_MINIMIZE, STATUS_OK,
};

/// HiGHS treats any bound with magnitude ≥ kHighsInf (1e30) as ±∞.
/// Slightly below the threshold to avoid the boundary case.
pub const INFINITY: f64 = 1.0e30;

/// Index of a column added to the model. Returned by
/// `Highs::add_column`; callable identifier for every mutation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColIdx(i32);

impl ColIdx {
    pub fn raw(self) -> i32 {
        self.0
    }
}

/// Index of a row (linear constraint) added to the model.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowIdx(i32);

impl RowIdx {
    pub fn raw(self) -> i32 {
        self.0
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Sense {
    Minimize,
    Maximize,
}

/// Why a `solve()` call did not return optimal column values. HiGHS
/// internal failures (`Highs_run` returning non-OK, `Highs_getSolution`
/// failing on a successful solve) panic — those signal a solver bug
/// or memory corruption rather than a model issue.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SolveError {
    Infeasible,
    Unbounded,
    /// Any other non-optimal status. Carries the raw HiGHS model
    /// status integer for diagnostic logging.
    Other(i32),
}

impl SolveError {
    fn from_status(model_status: i32) -> Self {
        match model_status {
            s if s == MODEL_STATUS_INFEASIBLE => SolveError::Infeasible,
            s if s == MODEL_STATUS_UNBOUNDED => SolveError::Unbounded,
            other => SolveError::Other(other),
        }
    }
}

/// A simplex basis: the status of every column and row, in HiGHS's own
/// encoding. Opaque to callers; obtained from [`Highs::basis`] and given
/// back through [`Highs::set_basis`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basis {
    col_status: Vec<HighsInt>,
    row_status: Vec<HighsInt>,
}

/// RAII handle around the underlying HiGHS C++ object. Owns the
/// model, basis, and options. `Drop` calls `Highs_destroy`.
///
/// Re-solves on the same handle reuse the simplex basis automatically:
/// `Highs::solve` is a thin wrapper over `Highs_run`, which inspects
/// the prior solve's basis and re-pivots from it instead of cold-
/// starting. Callers don't need to do anything special to opt in.
#[derive(Debug)]
pub struct Highs {
    handle: *mut c_void,
    next_col: i32,
    next_row: i32,
}

// SAFETY: a `Highs` may be moved to another thread because nothing in the
// C++ object it owns is tied to the thread that created it or last used it,
// and because Rust's ownership gives the "one thread at a time" that HiGHS
// itself does not: every FFI call here takes `&self` or `&mut self`, and
// without `Sync` a `&Highs` cannot reach a second thread, so two threads
// never touch one instance concurrently. A move between threads is a
// happens-before edge (whatever hands the value over synchronises), so the
// instance's plain memory is seen consistently.
//
// What "not tied to a thread" rests on, read from the HiGHS 1.14.2 source
// (`highs-sys = "=1.14.2"`; check again before moving the pin):
//
// - The only thread-local state is the task scheduler
//   (`parallel/HighsTaskExecutor.{h,cpp}`: `globalExecutorHandle` and
//   `threadLocalWorkerDequePtr`, both `thread_local`). It belongs to the
//   calling thread, not to a `Highs` instance: `Highs::run` looks it up (and
//   creates it if the thread has none) at the start of every run, and no
//   instance keeps a pointer to it between calls. With `threads = 1`, which
//   `Highs::new` sets, a scheduler is one deque and no worker threads, so a
//   solve runs entirely on the calling thread.
// - `Highs_destroy` resets the *calling thread's* scheduler
//   (`Highs::resetGlobalScheduler`), whichever thread created the instance.
//   Other instances used on that thread are unaffected: their next run
//   creates a scheduler again. (This already happens on one thread whenever
//   one of several handles is dropped.)
// - A scheduler is sized by the first run on its thread, and a later run
//   with a different `threads` is refused. This is the one way thread
//   identity could leak into results, and why every handle is at 1.
// - The function-local `static` variables in `simplex/HEkkDebug.cpp`
//   (`timeReporting`, `debugReporting`, `debugSimplex`, `debugComputeDual`)
//   are shared by all instances and unsynchronised, but are reached only
//   with `highs_debug_level` raised or behind compiled-in constants that are
//   off. Do not set `highs_debug_level` through `set_option_int` on handles
//   that are used from several threads.
// - Logging is off (`output_flag`), so nothing writes to shared streams.
//
// Tested by `tests/threads.rs`: handles created on one thread, solved and
// re-solved (warm) on others in turn and dropped on yet another, many at
// once, with results bitwise equal to the same work on one thread.
//
// Not `Sync`: HiGHS has no internal locking, and even its getters are not
// documented as safe to call concurrently on one instance.
unsafe impl Send for Highs {}

impl Highs {
    /// Create a fresh model, log output suppressed.
    pub fn new() -> Self {
        let handle = unsafe { Highs_create() };
        assert!(!handle.is_null(), "Highs_create returned null");
        let mut h = Highs { handle, next_col: 0, next_row: 0 };
        h.set_quiet();
        // One thread, always (see the `Send` notes): a HiGHS scheduler is
        // per OS thread and sized by the first solve on it, so a handle
        // left at the default (half the cores) could not be solved on a
        // thread where a one-thread handle had been, nor the reverse.
        h.set_option_int("threads", 1);
        h
    }

    /// Suppress HiGHS' default chatty stdout. Solver still reports
    /// status via `Highs_getModelStatus`.
    pub fn set_quiet(&mut self) {
        let opt = CString::new("output_flag").expect("static CString");
        let res = unsafe { Highs_setBoolOptionValue(self.handle, opt.as_ptr(), 0) };
        assert_eq!(res, STATUS_OK, "Highs_setBoolOptionValue(output_flag, false) failed");
    }

    /// Append a column with the given objective `cost` and `[lo, hi]`
    /// bounds. Use `INFINITY` for unbounded; HiGHS treats `±INFINITY`
    /// as the appropriate side.
    pub fn add_column(&mut self, cost: f64, lo: f64, hi: f64) -> ColIdx {
        let res = unsafe {
            Highs_addCol(self.handle, cost, lo, hi, 0, ptr::null(), ptr::null())
        };
        assert_eq!(res, STATUS_OK, "Highs_addCol failed");
        let idx = ColIdx(self.next_col);
        self.next_col += 1;
        idx
    }

    /// Append a row (linear constraint) with `[lo, hi]` bounds and
    /// non-zero coefficients on the listed columns. Coefficients on
    /// any column not in `coeffs` default to 0; later
    /// `set_coefficient` calls can edit any (row, col) entry.
    pub fn add_row(&mut self, lo: f64, hi: f64, coeffs: &[(ColIdx, f64)]) -> RowIdx {
        let nz = coeffs.len() as HighsInt;
        let mut indices: Vec<HighsInt> = Vec::with_capacity(coeffs.len());
        let mut values: Vec<f64> = Vec::with_capacity(coeffs.len());
        for &(col, v) in coeffs {
            indices.push(col.0);
            values.push(v);
        }
        let res = unsafe {
            Highs_addRow(self.handle, lo, hi, nz, indices.as_ptr(), values.as_ptr())
        };
        assert_eq!(res, STATUS_OK, "Highs_addRow failed");
        let idx = RowIdx(self.next_row);
        self.next_row += 1;
        idx
    }

    pub fn set_sense(&mut self, sense: Sense) {
        let raw = match sense {
            Sense::Minimize => OBJECTIVE_SENSE_MINIMIZE,
            Sense::Maximize => OBJECTIVE_SENSE_MAXIMIZE,
        };
        let res = unsafe { Highs_changeObjectiveSense(self.handle, raw) };
        assert_eq!(res, STATUS_OK, "Highs_changeObjectiveSense failed");
    }

    pub fn set_col_bounds(&mut self, col: ColIdx, lo: f64, hi: f64) {
        let res = unsafe { Highs_changeColBounds(self.handle, col.0, lo, hi) };
        assert_eq!(res, STATUS_OK, "Highs_changeColBounds failed");
    }

    pub fn set_col_cost(&mut self, col: ColIdx, cost: f64) {
        let res = unsafe { Highs_changeColCost(self.handle, col.0, cost) };
        assert_eq!(res, STATUS_OK, "Highs_changeColCost failed");
    }

    pub fn set_row_bounds(&mut self, row: RowIdx, lo: f64, hi: f64) {
        let res = unsafe { Highs_changeRowBounds(self.handle, row.0, lo, hi) };
        assert_eq!(res, STATUS_OK, "Highs_changeRowBounds failed");
    }

    /// Overwrite the coefficient of a single (row, col) entry.
    pub fn set_coefficient(&mut self, row: RowIdx, col: ColIdx, value: f64) {
        let res = unsafe { Highs_changeCoeff(self.handle, row.0, col.0, value) };
        // HiGHS >= 1.16 returns kWarning (1), not kOk, when `value` is below
        // its small-matrix-value threshold and is stored as zero. That is the
        // result we want for a zero coefficient; only kError (-1) is a failure.
        assert_ne!(res, -1, "Highs_changeCoeff failed (row {}, col {}, value {value})", row.0, col.0);
    }

    /// Solve. Returns the column-value vector in column-add order on
    /// optimal; otherwise `Err` carrying the model status. The
    /// previous solve's basis is reused automatically.
    pub fn solve(&mut self) -> Result<Vec<f64>, SolveError> {
        let status = unsafe { Highs_run(self.handle) };
        assert_eq!(
            status, STATUS_OK,
            "Highs_run returned non-OK status {} — solver-internal failure, not a model problem",
            status
        );

        let model_status = unsafe { Highs_getModelStatus(self.handle) };
        if model_status != MODEL_STATUS_OPTIMAL {
            return Err(SolveError::from_status(model_status));
        }

        let n = self.num_cols();
        let mut col_values = vec![0.0; n];
        let res = unsafe {
            Highs_getSolution(
                self.handle,
                col_values.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert_eq!(res, STATUS_OK, "Highs_getSolution failed on optimal model");
        Ok(col_values)
    }

    /// As [`Highs::solve`], but a HiGHS run that ends in an internal error is
    /// returned as `Err(SolveError::Other(model_status))` instead of a panic.
    /// For callers that must report a failed solve and carry on.
    pub fn try_solve(&mut self) -> Result<Vec<f64>, SolveError> {
        let status = unsafe { Highs_run(self.handle) };
        let model_status = unsafe { Highs_getModelStatus(self.handle) };
        if model_status != MODEL_STATUS_OPTIMAL || status == -1 {
            return Err(SolveError::from_status(model_status));
        }
        let n = self.num_cols();
        let mut col_values = vec![0.0; n];
        let res = unsafe {
            Highs_getSolution(
                self.handle,
                col_values.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if res != STATUS_OK {
            return Err(SolveError::Other(model_status));
        }
        Ok(col_values)
    }

    /// Number of columns currently in the model.
    pub fn num_cols(&self) -> usize {
        let n = unsafe { Highs_getNumCol(self.handle) };
        n as usize
    }

    /// Give the objective a separable quadratic term `½ Σ d_j x_j²` over the
    /// listed columns (`d_j ≥ 0`), replacing any earlier one. `solve()` then
    /// runs HiGHS's active-set QP solver. An empty list makes the model an
    /// LP again.
    pub fn set_diagonal_hessian(&mut self, diagonal: &[(ColIdx, f64)]) {
        let dim = self.num_cols();
        let mut d = vec![0.0f64; dim];
        for &(c, v) in diagonal {
            assert!(v >= 0.0, "Hessian diagonal must be non-negative, got {v}");
            d[c.0 as usize] = v;
        }
        let mut start: Vec<HighsInt> = Vec::with_capacity(dim);
        let mut index: Vec<HighsInt> = Vec::new();
        let mut value: Vec<f64> = Vec::new();
        for (j, &v) in d.iter().enumerate() {
            start.push(index.len() as HighsInt);
            if v > 0.0 {
                index.push(j as HighsInt);
                value.push(v);
            }
        }
        // Format 1 is HiGHS's "triangular" Hessian; a diagonal is both triangles.
        let res = unsafe {
            Highs_passHessian(
                self.handle,
                dim as HighsInt,
                index.len() as HighsInt,
                1,
                start.as_ptr(),
                index.as_ptr(),
                value.as_ptr(),
            )
        };
        assert_ne!(res, -1, "Highs_passHessian failed");
    }

    /// The simplex basis left by the most recent `solve()`, or `None` if
    /// HiGHS has no valid basis.
    pub fn basis(&self) -> Option<Basis> {
        let mut basis = Basis {
            col_status: vec![0; self.num_cols()],
            row_status: vec![0; self.num_rows()],
        };
        let res = unsafe {
            Highs_getBasis(self.handle, basis.col_status.as_mut_ptr(), basis.row_status.as_mut_ptr())
        };
        (res == STATUS_OK).then_some(basis)
    }

    /// Start the next `solve()` from `basis` instead of from the basis the
    /// previous solve left. Returns `false`, leaving the model untouched, if
    /// the basis does not fit the model or HiGHS rejects it.
    pub fn set_basis(&mut self, basis: &Basis) -> bool {
        if basis.col_status.len() != self.num_cols() || basis.row_status.len() != self.num_rows() {
            return false;
        }
        let res = unsafe {
            Highs_setBasis(self.handle, basis.col_status.as_ptr(), basis.row_status.as_ptr())
        };
        res == STATUS_OK
    }

    /// Number of rows currently in the model.
    pub fn num_rows(&self) -> usize {
        (unsafe { Highs_getNumRow(self.handle) }) as usize
    }

    /// Number of non-zero matrix coefficients currently in the model.
    pub fn num_nonzeros(&self) -> usize {
        (unsafe { Highs_getNumNz(self.handle) }) as usize
    }

    /// Objective value of the most recent `solve()`.
    pub fn objective_value(&self) -> f64 {
        unsafe { Highs_getObjectiveValue(self.handle) }
    }

    /// Set a floating-point HiGHS option (for example
    /// `primal_feasibility_tolerance`). Panics if HiGHS rejects the name or
    /// value: that is a programming error, not a model condition.
    pub fn set_option_f64(&mut self, name: &str, value: f64) {
        let opt = CString::new(name).expect("option name has no NUL");
        let res = unsafe { Highs_setDoubleOptionValue(self.handle, opt.as_ptr(), value) };
        assert_eq!(res, STATUS_OK, "Highs_setDoubleOptionValue({name}, {value}) failed");
    }

    /// Set a boolean HiGHS option (for example `output_flag`).
    pub fn set_option_bool(&mut self, name: &str, value: bool) {
        let opt = CString::new(name).expect("option name has no NUL");
        let res =
            unsafe { Highs_setBoolOptionValue(self.handle, opt.as_ptr(), value as HighsInt) };
        assert_eq!(res, STATUS_OK, "Highs_setBoolOptionValue({name}, {value}) failed");
    }

    /// Set an integer HiGHS option (for example `threads`).
    pub fn set_option_int(&mut self, name: &str, value: i32) {
        let opt = CString::new(name).expect("option name has no NUL");
        let res =
            unsafe { Highs_setIntOptionValue(self.handle, opt.as_ptr(), value as HighsInt) };
        assert_eq!(res, STATUS_OK, "Highs_setIntOptionValue({name}, {value}) failed");
    }

    /// Set a string HiGHS option (for example `presolve` = `off`).
    pub fn set_option_str(&mut self, name: &str, value: &str) {
        let opt = CString::new(name).expect("option name has no NUL");
        let val = CString::new(value).expect("option value has no NUL");
        let res = unsafe { Highs_setStringOptionValue(self.handle, opt.as_ptr(), val.as_ptr()) };
        assert_eq!(res, STATUS_OK, "Highs_setStringOptionValue({name}, {value}) failed");
    }

    /// An integer from HiGHS's run information (for example
    /// `qp_iteration_count`), or `None` if the name is not known.
    pub fn info_int(&self, name: &str) -> Option<i64> {
        let key = CString::new(name).ok()?;
        let mut value: HighsInt = 0;
        let res = unsafe { Highs_getIntInfoValue(self.handle, key.as_ptr(), &mut value) };
        (res == STATUS_OK).then_some(value as i64)
    }

    /// Number of simplex iterations the most recent `solve()` took.
    /// `None` if the solver hasn't been queried successfully (model
    /// hasn't been solved yet, or the info-key isn't recognised on
    /// this HiGHS build). Used by tests to confirm warm-start really
    /// is warm — a re-solve after a small perturbation should take
    /// far fewer iterations than the cold first solve.
    pub fn last_simplex_iterations(&self) -> Option<i64> {
        let key = CString::new("simplex_iteration_count").expect("static CString");
        let mut value: HighsInt = 0;
        let res = unsafe { Highs_getIntInfoValue(self.handle, key.as_ptr(), &mut value) };
        if res != STATUS_OK {
            return None;
        }
        Some(value as i64)
    }
}

impl Default for Highs {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Highs {
    fn drop(&mut self) {
        unsafe { Highs_destroy(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trivial 2-var LP: maximise 3x + 5y subject to
    ///   x + 2y ≤ 14, 3x − y ≥ 0, x − y ≤ 2, all vars ≥ 0.
    /// Optimum at (x, y) = (6, 4), objective 38.
    #[test]
    fn solves_canonical_2var_lp() {
        let mut h = Highs::new();
        let x = h.add_column(3.0, 0.0, INFINITY);
        let y = h.add_column(5.0, 0.0, INFINITY);
        let _r1 = h.add_row(-INFINITY, 14.0, &[(x, 1.0), (y, 2.0)]);
        let _r2 = h.add_row(0.0, INFINITY, &[(x, 3.0), (y, -1.0)]);
        let _r3 = h.add_row(-INFINITY, 2.0, &[(x, 1.0), (y, -1.0)]);
        h.set_sense(Sense::Maximize);

        let cols = h.solve().expect("LP should be optimal");
        approx::assert_relative_eq!(cols[x.raw() as usize], 6.0, max_relative = 1e-6);
        approx::assert_relative_eq!(cols[y.raw() as usize], 4.0, max_relative = 1e-6);
    }

    #[test]
    fn warm_resolve_after_tiny_perturbation_takes_at_most_one_simplex_iter() {
        // Build a small LP, solve cold, then perturb a cost and re-
        // solve. The warm re-solve should re-pivot from the prior
        // basis instead of cold-starting; for a tiny perturbation
        // that doesn't move the optimal vertex, simplex iterations
        // collapse to zero or one. (HiGHS may presolve away the
        // entire problem on a trivial LP, so we don't compare cold
        // vs. warm directly — we just lock in the warm-start ceiling.)
        let mut h = Highs::new();
        let x = h.add_column(1.0, 0.0, 10.0);
        let y = h.add_column(1.0, 0.0, 10.0);
        let _r = h.add_row(-INFINITY, 12.0, &[(x, 1.0), (y, 1.0)]);
        h.set_sense(Sense::Maximize);

        let _ = h.solve().unwrap();
        h.set_col_cost(x, 1.0001);
        let _ = h.solve().unwrap();
        let warm = h.last_simplex_iterations().unwrap_or(0);

        assert!(warm <= 1, "warm re-solve took {} simplex iterations", warm);
    }

    #[test]
    fn solve_returns_infeasible_for_contradictory_bounds() {
        let mut h = Highs::new();
        let x = h.add_column(0.0, 0.0, INFINITY);
        // x ≤ 1 AND x ≥ 5 → infeasible.
        let _ = h.add_row(-INFINITY, 1.0, &[(x, 1.0)]);
        let _ = h.add_row(5.0, INFINITY, &[(x, 1.0)]);
        h.set_sense(Sense::Minimize);

        assert!(matches!(h.solve(), Err(SolveError::Infeasible)));
    }

    #[test]
    fn set_col_bounds_takes_effect_on_resolve() {
        let mut h = Highs::new();
        let x = h.add_column(1.0, 0.0, 10.0);
        let y = h.add_column(1.0, 0.0, 10.0);
        let _r = h.add_row(-INFINITY, 12.0, &[(x, 1.0), (y, 1.0)]);
        h.set_sense(Sense::Maximize);

        let cols = h.solve().unwrap();
        approx::assert_relative_eq!(
            cols[x.raw() as usize] + cols[y.raw() as usize],
            12.0,
            max_relative = 1e-6,
        );

        // Tighten x's upper bound; the LP should saturate the row at
        // y = 10 and x = 2 (sum still 12).
        h.set_col_bounds(x, 0.0, 2.0);
        let cols = h.solve().unwrap();
        approx::assert_relative_eq!(cols[x.raw() as usize], 2.0, max_relative = 1e-6);
        approx::assert_relative_eq!(cols[y.raw() as usize], 10.0, max_relative = 1e-6);
    }

    #[test]
    fn set_coefficient_overwrites_a_single_entry() {
        let mut h = Highs::new();
        let x = h.add_column(1.0, 0.0, INFINITY);
        let y = h.add_column(1.0, 0.0, INFINITY);
        let r = h.add_row(-INFINITY, 10.0, &[(x, 1.0), (y, 1.0)]);
        h.set_sense(Sense::Maximize);

        let cols1 = h.solve().unwrap();
        let sum1 = cols1[x.raw() as usize] + cols1[y.raw() as usize];
        approx::assert_relative_eq!(sum1, 10.0, max_relative = 1e-6);

        // Make y twice as expensive in the row so the row is x + 2y ≤ 10.
        // Maximum at y=0, x=10 → sum=10 with x=10.
        h.set_coefficient(r, y, 2.0);
        let cols2 = h.solve().unwrap();
        approx::assert_relative_eq!(cols2[x.raw() as usize], 10.0, max_relative = 1e-6);
        approx::assert_relative_eq!(cols2[y.raw() as usize], 0.0, epsilon = 1e-6);
    }

    /// minimise x² + y² subject to x + y = 2, x ≤ 0.5: the bound binds,
    /// so x = 0.5, y = 1.5.
    #[test]
    fn solves_a_separable_qp_with_an_active_bound() {
        let mut h = Highs::new();
        let x = h.add_column(0.0, 0.0, 0.5);
        let y = h.add_column(0.0, 0.0, INFINITY);
        let _r = h.add_row(2.0, 2.0, &[(x, 1.0), (y, 1.0)]);
        h.set_diagonal_hessian(&[(x, 2.0), (y, 2.0)]);
        h.set_sense(Sense::Minimize);
        let cols = h.solve().expect("QP should be optimal");
        approx::assert_relative_eq!(cols[x.raw() as usize], 0.5, max_relative = 1e-6);
        approx::assert_relative_eq!(cols[y.raw() as usize], 1.5, max_relative = 1e-6);
    }

    #[test]
    fn basis_round_trips_and_restarts_at_the_optimum() {
        let mut h = Highs::new();
        let x = h.add_column(3.0, 0.0, INFINITY);
        let y = h.add_column(5.0, 0.0, INFINITY);
        let _r1 = h.add_row(-INFINITY, 14.0, &[(x, 1.0), (y, 2.0)]);
        let _r2 = h.add_row(0.0, INFINITY, &[(x, 3.0), (y, -1.0)]);
        let _r3 = h.add_row(-INFINITY, 2.0, &[(x, 1.0), (y, -1.0)]);
        h.set_sense(Sense::Maximize);
        let first = h.solve().unwrap();
        let basis = h.basis().expect("optimal solve leaves a basis");
        // Move away, then come back by basis rather than by iterating.
        h.set_col_cost(x, -3.0);
        let _ = h.solve().unwrap();
        h.set_col_cost(x, 3.0);
        assert!(h.set_basis(&basis));
        let again = h.solve().unwrap();
        assert_eq!(h.last_simplex_iterations(), Some(0));
        approx::assert_relative_eq!(first[0], again[0], max_relative = 1e-9);
    }

    #[test]
    fn num_cols_reflects_added_columns() {
        let mut h = Highs::new();
        assert_eq!(h.num_cols(), 0);
        let _ = h.add_column(0.0, 0.0, 1.0);
        let _ = h.add_column(0.0, 0.0, 1.0);
        let _ = h.add_column(0.0, 0.0, 1.0);
        assert_eq!(h.num_cols(), 3);
    }
}
