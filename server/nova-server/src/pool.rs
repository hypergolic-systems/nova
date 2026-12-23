//! The worker pool the resource simulations are fanned out on
//! (architecture §6, decision D26).
//!
//! A fixed number of threads, one per core unless told otherwise, kept for
//! the life of the server. [`Pool::map`] is a fork-join: the caller hands
//! over a slice of tasks, waits, and gets the results back in the order of
//! the slice, whichever worker ran which and in whatever order they
//! finished. Nothing else is shared with the workers: each task is reached
//! through its own `&mut`, and the function may only borrow what is `Sync`.
//!
//! ## Why rayon, and how it is used
//!
//! The tasks borrow (a group's simulation, its vessels in the world, the
//! body table). Running borrowed work on threads that outlive the call
//! needs a scoped pool, which is unsafe code to write and easy to get
//! wrong; `std::thread::scope` is safe but starts and joins every thread on
//! every call (1.8 ms for 42 threads on the development machine, against
//! 0.03 to 0.15 ms to hand tasks to threads that are waiting; and a fan-out
//! can happen every frame). `rayon-core` is that scoped pool, already written and
//! widely exercised, and its work stealing suits tasks of very unequal
//! length: one group's catch-up can take seconds where the rest take
//! milliseconds, and an idle worker takes the next task rather than a
//! pre-assigned share.
//!
//! Only rayon's pool is used, with one task per item (`with_max_len(1)`:
//! no batching, since one item may be thousands of times dearer than its
//! neighbour). The pool is the server's own, not rayon's global one, so its
//! size is the server's decision and nothing else in the process shares it.
//!
//! Threads are started at the first call that has something to hand out,
//! so a server (or a test) that never has two busy groups at once never
//! starts them.

use std::sync::OnceLock;

use rayon::prelude::*;

pub struct Pool {
    workers: usize,
    threads: OnceLock<Option<rayon::ThreadPool>>,
    /// The threads of [`Pool::start`], apart from the workers, so that a
    /// tick's fork-join never waits behind a long job.
    behind: OnceLock<Option<rayon::ThreadPool>>,
    /// The threads of [`Pool::start_long`].
    long: OnceLock<Option<rayon::ThreadPool>>,
}

/// A job handed to [`Pool::start`].
pub enum Started<R> {
    /// Not begun: there are no threads, so it is done when it is wanted.
    Later(Box<dyn FnOnce() -> R + Send>),
    Running(std::sync::mpsc::Receiver<R>),
}

impl<R> Started<R> {
    /// Its result, waited for if it is not there yet. `None`: it panicked.
    pub fn wait(self) -> Option<R> {
        match self {
            Started::Later(f) => caught(f),
            Started::Running(result) => result.recv().ok(),
        }
    }
}

/// What `f` gives, or `None` if it panics (which the panic hook has logged).
/// For work that is a function of what it is given and shares nothing it
/// could leave half done.
pub fn caught<R>(f: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool").field("workers", &self.workers).field("started", &self.threads.get().is_some()).finish()
    }
}

/// One worker per physical core, and no more than the hardware threads the
/// process may use. Two workers on the two threads of one core gained
/// nothing when measured (architecture §6), so the second is left idle.
pub fn cores() -> usize {
    let allowed = std::thread::available_parallelism().map_or(1, |n| n.get());
    num_cpus::get_physical().clamp(1, allowed)
}

impl Pool {
    /// A pool of `workers` threads; 0 for one per physical core. With one worker
    /// everything runs on the calling thread and no thread is started.
    pub fn new(workers: usize) -> Pool {
        Pool { workers: if workers == 0 { cores() } else { workers }, threads: OnceLock::new(), behind: OnceLock::new(), long: OnceLock::new() }
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Whether [`Pool::map`] on `tasks` tasks would leave the calling thread.
    pub fn fans_out(&self, tasks: usize) -> bool {
        self.workers > 1 && tasks > 1
    }

    /// Start `f` behind the tick, on threads of its own (half as many as the
    /// workers, at most four; none with one worker, when it is done on the
    /// calling thread as it is waited for). When its result is taken must be
    /// decided by the simulation (a number of ticks), never by whether it is
    /// ready: then nothing depends on the threads.
    pub fn start<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> Started<R> {
        if self.workers <= 1 {
            return Started::Later(Box::new(f));
        }
        start_on(&self.behind, (self.workers / 2).clamp(1, 4), "nova-behind", f)
    }

    /// [`Pool::start`] for what takes seconds, apart from that too, so that
    /// nothing started there waits behind it; on a thread whatever the
    /// number of workers, since no tick has seconds to spare.
    pub fn start_long<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> Started<R> {
        start_on(&self.long, 2, "nova-long", f)
    }

    /// `f` on every task; the results in the order of `tasks`.
    ///
    /// With one worker, or fewer than two tasks, this is a loop on the
    /// calling thread. Otherwise the tasks are handed to the workers one at
    /// a time and the caller waits for all of them. A panic in `f` is
    /// raised again here once the other tasks have finished.
    pub fn map<T, R, F>(&self, tasks: &mut [T], f: F) -> Vec<R>
    where
        T: Send,
        R: Send,
        F: Fn(&mut T) -> R + Sync + Send,
    {
        if !self.fans_out(tasks.len()) {
            return tasks.iter_mut().map(f).collect();
        }
        let threads = self.threads.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(self.workers)
                .thread_name(|i| format!("nova-sim-{i}"))
                .build()
                .map_err(|e| log::error!(target: "resources", "no worker threads ({e}); simulating on one thread"))
                .ok()
        });
        match threads {
            Some(threads) => threads.install(|| tasks.par_iter_mut().with_max_len(1).map(f).collect()),
            None => tasks.iter_mut().map(f).collect(),
        }
    }
}

/// Start `f` on `threads`, made when first used.
fn start_on<R: Send + 'static>(threads: &OnceLock<Option<rayon::ThreadPool>>, n: usize, name: &'static str, f: impl FnOnce() -> R + Send + 'static) -> Started<R> {
    let threads = threads.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(move |i| format!("{name}-{i}"))
            .build()
            .map_err(|e| log::error!(target: "resources", "no threads for work behind the tick ({e}): it is done in it"))
            .ok()
    });
    match threads {
        Some(threads) => {
            let (tell, result) = std::sync::mpsc::channel();
            // First come, first served: the patch needed soonest was
            // ordered first. (No one listens for a job let go of.)
            // One that panics tells nothing: rayon would end the process.
            threads.spawn_fifo(move || {
                if let Some(r) = caught(f) {
                    let _ = tell.send(r);
                }
            });
            Started::Running(result)
        }
        None => Started::Later(Box::new(f)),
    }
}

/// The pool as the aerodynamic model build's fork-join (aero task 12b): a
/// build fans its voxeliser's lines, its oblique cuts and its parts by
/// themselves out on the same workers the vessels are built on, and merges
/// them in a fixed order. Called from inside [`Pool::map`] (a vessel's
/// build on a worker), the tasks go to the same pool.
impl nova_aero::fork::ForkJoin for Pool {
    fn run(&self, tasks: usize, f: &(dyn Fn(usize) + Sync)) {
        let mut tasks: Vec<usize> = (0..tasks).collect();
        self.map(&mut tasks, |i| f(*i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[test]
    fn results_come_back_in_task_order_whatever_order_the_tasks_finish_in() {
        let pool = Pool::new(8);
        // Earlier tasks take longer, so they finish last.
        let mut tasks: Vec<u64> = (0..200).collect();
        let out = pool.map(&mut tasks, |t| {
            std::thread::sleep(std::time::Duration::from_micros(200 - *t));
            *t += 1000;
            *t * 2
        });
        assert_eq!(tasks, (1000..1200).collect::<Vec<u64>>());
        assert_eq!(out, (1000..1200).map(|t| t * 2).collect::<Vec<u64>>());
    }

    #[test]
    fn many_more_tasks_than_workers_all_run_once_on_no_more_threads_than_the_pool_has() {
        let pool = Pool::new(3);
        let seen = Mutex::new(HashSet::new());
        let mut tasks = vec![0u32; 5_000];
        let out = pool.map(&mut tasks, |t| {
            *t += 1;
            seen.lock().unwrap().insert(std::thread::current().id());
            *t
        });
        assert!(tasks.iter().all(|t| *t == 1));
        assert_eq!(out.len(), 5_000);
        let seen = seen.into_inner().unwrap();
        assert!(seen.len() <= 3, "{seen:?}");
        assert!(!seen.contains(&std::thread::current().id()), "the caller waits; the workers work");
    }

    #[test]
    fn one_worker_or_one_task_stays_on_the_calling_thread_and_starts_no_threads() {
        let here = std::thread::current().id();
        let serial = Pool::new(1);
        let mut tasks = vec![(); 10];
        assert!(serial.map(&mut tasks, |_| std::thread::current().id()).iter().all(|id| *id == here));
        assert!(serial.threads.get().is_none());

        let pool = Pool::new(4);
        let mut one = vec![()];
        assert_eq!(pool.map(&mut one, |_| std::thread::current().id()), vec![here]);
        let mut none: Vec<()> = vec![];
        assert!(pool.map(&mut none, |_| ()).is_empty());
        assert!(pool.threads.get().is_none(), "nothing was handed out, so no thread was started");
    }

    #[test]
    fn a_job_started_gives_its_result_whenever_it_is_taken() {
        for workers in [1, 2, 9] {
            let pool = Pool::new(workers);
            let jobs: Vec<Started<u32>> = (0..20u32).map(|i| pool.start(move || i * i)).collect();
            assert_eq!(jobs.into_iter().rev().map(|j| j.wait()).collect::<Vec<_>>(), (0..20u32).rev().map(|i| Some(i * i)).collect::<Vec<_>>());
        }
    }

    /// A job that panics has no result, on whatever thread it is done, and
    /// those beside it go on.
    #[test]
    fn a_job_that_panics_has_no_result() {
        for workers in [1, 2, 9] {
            let pool = Pool::new(workers);
            let job = |i: u32| move || if i % 3 == 1 { panic!("job {i}") } else { i };
            let expected: Vec<Option<u32>> = (0..20u32).map(|i| (i % 3 != 1).then_some(i)).collect();
            let jobs: Vec<Started<u32>> = (0..20u32).map(|i| pool.start(job(i))).collect();
            assert_eq!(jobs.into_iter().map(|j| j.wait()).collect::<Vec<_>>(), expected, "{workers} workers");
            let long: Vec<Started<u32>> = (0..20u32).map(|i| pool.start_long(job(i))).collect();
            assert_eq!(long.into_iter().map(|j| j.wait()).collect::<Vec<_>>(), expected, "{workers} workers, long");
        }
    }

    #[test]
    fn a_pool_sized_to_the_cores_has_at_least_one_worker() {
        assert!(Pool::new(0).workers() >= 1);
        assert_eq!(Pool::new(0).workers(), cores());
    }
}
