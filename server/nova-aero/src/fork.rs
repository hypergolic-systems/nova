//! The fork-join a model build may fan its work out on (the voxeliser's
//! lattice lines, the oblique cuts, the parts by themselves). The build
//! owns no threads: a caller with a worker pool passes it in, and every
//! result is merged in a fixed order, so a model is the same on any number
//! of workers. [`Serial`] runs everything on the calling thread.

use std::sync::Mutex;

/// A fork-join: [`ForkJoin::run`] calls `f(i)` once for every `i` in
/// `0..tasks`, on any thread and in any order, and returns when all have.
pub trait ForkJoin: Sync {
    fn run(&self, tasks: usize, f: &(dyn Fn(usize) + Sync));
}

/// Everything on the calling thread, in order.
pub struct Serial;

impl ForkJoin for Serial {
    fn run(&self, tasks: usize, f: &(dyn Fn(usize) + Sync)) {
        (0..tasks).for_each(f);
    }
}

/// `f(i)` for every `i` in `0..tasks` on `fj`; the results in the order of `i`.
pub fn map<R: Send>(fj: &dyn ForkJoin, tasks: usize, f: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let slots: Vec<Mutex<Option<R>>> = (0..tasks).map(|_| Mutex::new(None)).collect();
    fj.run(tasks, &|i| {
        let r = f(i);
        *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
    });
    slots
        .into_iter()
        .map(|s| {
            s.into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .expect("every task ran")
        })
        .collect()
}

/// `a()` and `b()` on `fj`, side by side.
pub fn join<A: Send, B: Send>(
    fj: &dyn ForkJoin,
    a: impl Fn() -> A + Sync,
    b: impl Fn() -> B + Sync,
) -> (A, B) {
    let (ra, rb) = (Mutex::new(None), Mutex::new(None));
    fj.run(2, &|i| {
        if i == 0 {
            *ra.lock().unwrap_or_else(|e| e.into_inner()) = Some(a());
        } else {
            *rb.lock().unwrap_or_else(|e| e.into_inner()) = Some(b());
        }
    });
    let take = "both tasks ran";
    (
        ra.into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .expect(take),
        rb.into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .expect(take),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the tasks in reverse, as a pool might.
    struct Backwards;
    impl ForkJoin for Backwards {
        fn run(&self, tasks: usize, f: &(dyn Fn(usize) + Sync)) {
            (0..tasks).rev().for_each(f);
        }
    }

    #[test]
    fn results_come_back_in_task_order() {
        assert_eq!(map(&Backwards, 5, |i| i * 10), vec![0, 10, 20, 30, 40]);
        assert_eq!(map(&Serial, 0, |i| i), Vec::<usize>::new());
        assert_eq!(join(&Backwards, || 1, || "two"), (1, "two"));
    }
}
