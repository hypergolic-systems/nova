//! The patches asked for, the threads that build them and the meshes built.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use nova_terrain::{Edit, Terrain};

use crate::mesh::{build, Built, Job};
use crate::{LavaView, MeshView, NtStats, ReliefView};

struct State {
    /// The ground with the edits of `made`; `wanted` counts the lists given.
    terrain: Arc<Terrain>,
    edits: Vec<Edit>,
    wanted: u64,
    made: u64,
    /// A worker is making the ground of a newer list.
    making: bool,
    waiting: HashMap<Job, f32>,
    building: HashSet<Job>,
    /// Being built of ground that has changed there since: to do again.
    again: HashSet<Job>,
    ready: VecDeque<Built>,
    held: HashMap<u64, Built>,
    last_id: u64,
    built: u64,
    bytes: u64,
    closing: bool,
}

struct Shared {
    state: Mutex<State>,
    work: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Queue {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl Queue {
    /// `None` when no thread can be started.
    pub fn new(terrain: Terrain, threads: usize) -> Option<Queue> {
        let state = State {
            edits: terrain.edits().to_vec(),
            terrain: Arc::new(terrain),
            wanted: 0,
            made: 0,
            making: false,
            waiting: HashMap::new(),
            building: HashSet::new(),
            again: HashSet::new(),
            ready: VecDeque::new(),
            held: HashMap::new(),
            last_id: 0,
            built: 0,
            bytes: 0,
            closing: false,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), work: Condvar::new() });
        let workers: Vec<_> = (0..threads)
            .filter_map(|_| {
                let shared = shared.clone();
                std::thread::Builder::new().name("nova-terrain".into()).spawn(move || work(&shared)).ok()
            })
            .collect();
        (!workers.is_empty()).then_some(Queue { shared, workers })
    }
    /// The ground as it was last made: with the newest edits, or for a
    /// moment after they were given the ones before.
    pub fn terrain(&self) -> Arc<Terrain> {
        self.shared.state().terrain.clone()
    }
    /// The ground has these edits and no others. No mesh collected from now
    /// on is of older ground: what was built and not yet collected, or is
    /// being built, is built again where the lists differ. Making the ground
    /// is a worker's, since it can take a tenth of a second.
    pub fn edit(&self, edits: Vec<Edit>) {
        let mut s = self.shared.state();
        let changed: Vec<Edit> = s.edits.iter().filter(|e| !edits.contains(e)).chain(edits.iter().filter(|e| !s.edits.contains(e))).copied().collect();
        if changed.is_empty() {
            return;
        }
        s.edits = edits;
        s.wanted += 1;
        let terrain = s.terrain.clone();
        let stale = |job: Job| changed.iter().any(|e| under(&terrain, e, job));
        for job in s.building.iter().copied().filter(|j| stale(*j)).collect::<Vec<_>>() {
            s.again.insert(job);
        }
        for b in std::mem::take(&mut s.ready) {
            if stale(b.job) {
                s.bytes -= b.bytes();
                s.waiting.insert(b.job, AGAIN);
            } else {
                s.ready.push_back(b);
            }
        }
        self.shared.work.notify_all();
    }
    /// Whether [`Queue::terrain`] has the newest list's edits.
    pub fn is_made(&self) -> bool {
        let s = self.shared.state();
        s.made == s.wanted
    }
    pub fn request(&self, key: Job, priority: f32) {
        let mut s = self.shared.state();
        if s.building.contains(&key) || s.ready.iter().any(|b| b.job == key) {
            return;
        }
        if s.waiting.insert(key, priority).is_none() {
            self.shared.work.notify_one();
        }
    }
    pub fn cancel(&self, key: Job) -> bool {
        self.shared.state().waiting.remove(&key).is_some()
    }
    pub fn poll(&self) -> Option<MeshView> {
        let mut s = self.shared.state();
        let next = s.ready.iter().position(|b| !matches!(b.job, Job::Relief(_)))?;
        let b = s.ready.remove(next)?;
        s.last_id += 1;
        let view = MeshView {
            mesh_id: s.last_id,
            key: b.job.into(),
            centre: b.centre,
            vertices: b.vertices.as_ptr(),
            indices: b.indices.as_ptr(),
            outline: &*b.outline,
            vertex_count: b.vertices.len() as u32,
            index_count: b.indices.len() as u32,
            index_bytes: b.indices.bytes() as u32,
            bounds_min: b.bounds[0],
            bounds_max: b.bounds[1],
            error_m: b.error_m,
            build_ms: b.build_ms,
        };
        // Moving the vectors and the box into the map leaves their buffers in place.
        s.held.insert(view.mesh_id, b);
        Some(view)
    }
    pub fn poll_relief(&self) -> Option<ReliefView> {
        let mut s = self.shared.state();
        let next = s.ready.iter().position(|b| matches!(b.job, Job::Relief(_)))?;
        let b = s.ready.remove(next)?;
        s.last_id += 1;
        let (colour, lean) = b.relief.as_ref().map_or((std::ptr::null(), std::ptr::null()), |r| (r.colour.as_ptr(), r.lean.as_ptr()));
        let view = ReliefView { id: s.last_id, key: b.job.into(), colour, lean, bytes: b.relief.as_ref().map_or(0, |r| r.colour.len() as u32), build_ms: b.build_ms };
        s.held.insert(view.id, b);
        Some(view)
    }
    /// The lava on a mesh that is held.
    pub fn lava(&self, id: u64) -> Option<LavaView> {
        let s = self.shared.state();
        let l = s.held.get(&id)?.lava.as_ref()?;
        Some(LavaView { vertices: l.vertices.as_ptr(), indices: l.indices.as_ptr(), vertex_count: l.vertices.len() as u32, index_count: l.indices.len() as u32 })
    }
    pub fn release(&self, id: u64) -> bool {
        let mut s = self.shared.state();
        let Some(b) = s.held.remove(&id) else { return false };
        s.bytes -= b.bytes();
        drop(s);
        // Freeing a cave's megabytes can take milliseconds of a frame.
        if b.bytes() > 1 << 20 {
            let _ = std::thread::Builder::new().name("nova-terrain-free".into()).spawn(move || drop(b));
        }
        true
    }
    pub fn stats(&self) -> NtStats {
        let s = self.shared.state();
        NtStats {
            waiting: s.waiting.len() as u32,
            building: s.building.len() as u32,
            ready: s.ready.len() as u32,
            held: s.held.len() as u32,
            bytes: s.bytes,
            built: s.built,
        }
    }
}

/// The priority of what is built again, above all that a view asks for.
const AGAIN: f32 = 1e8;

/// Whether an edit changes anything of a mesh.
fn under(terrain: &Terrain, e: &Edit, job: Job) -> bool {
    match job {
        Job::Patch(key) | Job::Relief(key) => terrain.edit_is_under(e, key),
        Job::Volume(i) => terrain.edit_touches_volume(e, i as usize),
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        {
            let mut s = self.shared.state();
            s.closing = true;
            s.waiting.clear();
        }
        self.shared.work.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

/// How many patches are being built, of any planet.
static BUILDING: AtomicUsize = AtomicUsize::new(0);
struct Counted;
impl Counted {
    fn new() -> Counted {
        BUILDING.fetch_add(1, Ordering::Relaxed);
        Counted
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        BUILDING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Makes way for the ground, in work nobody waits for: called again and again
/// by a thread doing that, it takes three times as long as the thread worked
/// since the last call, or until no patch is being built. So the work slows to
/// a quarter while there is ground to make, and never stops.
pub fn make_way(over: &dyn Fn() -> bool) {
    thread_local!(static SINCE: Cell<Option<Instant>> = const { Cell::new(None) });
    let worked = SINCE.get().map_or(Duration::ZERO, |s| s.elapsed()).min(Duration::from_millis(500));
    let from = Instant::now();
    let until = from + 3 * worked;
    while BUILDING.load(Ordering::Relaxed) > 0 && Instant::now() < until && !over() {
        std::thread::sleep(Duration::from_millis(2).min(until.saturating_duration_since(Instant::now())));
    }
    SINCE.set(Some(Instant::now()));
    #[cfg(test)]
    tests::WAITED.fetch_add(from.elapsed().as_nanos() as u64, Ordering::Relaxed);
}

/// Puts this thread, and those it starts, below the game's own. On Linux a
/// thread's own; elsewhere the scheduler is left to it (POSIX's nice would be
/// the whole process's).
pub fn stand_back() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as libc::id_t, 10);
    }
}

fn work(shared: &Shared) {
    stand_back();
    loop {
        let (key, terrain) = {
            let mut s = shared.state();
            loop {
                if s.closing {
                    return;
                }
                if s.made < s.wanted {
                    if !s.making {
                        s.making = true;
                        s = make_ground(shared, s);
                        continue;
                    }
                    s = shared.work.wait(s).unwrap_or_else(PoisonError::into_inner);
                    continue;
                }
                // At most some hundreds wait: a scan is nothing beside a build.
                // The shape of the ground comes before what is laid over it.
                let shape = |j: &Job| !matches!(j, Job::Relief(_));
                let next = s.waiting.iter().max_by(|a, b| shape(a.0).cmp(&shape(b.0)).then_with(|| a.1.total_cmp(b.1)).then_with(|| b.0.cmp(a.0))).map(|(k, _)| *k);
                if let Some(key) = next {
                    s.waiting.remove(&key);
                    s.building.insert(key);
                    break (key, s.terrain.clone());
                }
                s = shared.work.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let start = Instant::now();
        let counted = Counted::new();
        let mut made = catch_unwind(AssertUnwindSafe(|| build(&terrain, key))).unwrap_or_else(|_| Built::failed(key));
        drop(counted);
        made.build_ms = start.elapsed().as_secs_f32() * 1e3;
        let mut s = shared.state();
        s.building.remove(&key);
        s.built += 1;
        if s.again.remove(&key) {
            s.waiting.insert(key, AGAIN);
            shared.work.notify_one();
            continue;
        }
        s.bytes += made.bytes();
        s.ready.push_back(made);
    }
}

/// The newest list's ground, made with the state let go meanwhile.
fn make_ground<'a>(shared: &'a Shared, s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
    let (list, edits, was) = (s.wanted, s.edits.clone(), s.terrain.clone());
    drop(s);
    let made = catch_unwind(AssertUnwindSafe(|| Terrain::new(was.planet().clone(), edits)));
    let mut s = shared.state();
    if let Ok(terrain) = made {
        s.terrain = Arc::new(terrain);
    }
    s.made = list;
    s.making = false;
    shared.work.notify_all();
    s
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use super::*;

    /// For how long threads have made way, ns.
    pub static WAITED: AtomicU64 = AtomicU64::new(0);
    /// One test at a time adds to it.
    static ONE: Mutex<()> = Mutex::new(());

    /// These hold on a machine however busy: a wait is never cut short, only
    /// drawn out.
    #[test]
    fn work_nobody_waits_for_makes_way_for_a_patch_being_built() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let _building = Counted::new();
        make_way(&|| false);
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(30) {
            std::hint::spin_loop();
        }
        let (worked, from) = (from.elapsed(), Instant::now());
        make_way(&|| false);
        assert!(from.elapsed() >= 3 * worked.min(Duration::from_millis(500)), "worked {worked:?}, waited {:?}", from.elapsed());

        // Unless it is over.
        std::thread::sleep(Duration::from_millis(5));
        let asked = Cell::new(0);
        make_way(&|| { asked.set(asked.get() + 1); true });
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_globe_s_bake_makes_way() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let _building = Counted::new();
        let before = WAITED.load(Ordering::Relaxed);
        let globe = unsafe { crate::globe::nt_globe(c"Mun".as_ptr(), 256, 2, 0, std::ptr::null(), std::ptr::null()) };
        assert!(!globe.is_null());
        // A bake of this size works for tens of milliseconds at the least.
        let waited = Duration::from_nanos(WAITED.load(Ordering::Relaxed) - before);
        assert!(waited > Duration::from_millis(30), "{waited:?}");
        unsafe { crate::globe::nt_globe_free(globe) };
    }
}
