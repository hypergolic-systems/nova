//! The patches asked for, the threads that build them and the meshes built.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use nova_terrain::{PatchKey, Terrain};

use crate::mesh::{build, Built};
use crate::{LavaView, MeshView, NtStats};

#[derive(Default)]
struct State {
    waiting: HashMap<PatchKey, f32>,
    building: HashSet<PatchKey>,
    ready: VecDeque<Built>,
    held: HashMap<u64, Built>,
    last_id: u64,
    built: u64,
    bytes: u64,
    closing: bool,
}

struct Shared {
    terrain: Terrain,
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
        let shared = Arc::new(Shared { terrain, state: Mutex::default(), work: Condvar::new() });
        let workers: Vec<_> = (0..threads)
            .filter_map(|_| {
                let shared = shared.clone();
                std::thread::Builder::new().name("nova-terrain".into()).spawn(move || work(&shared)).ok()
            })
            .collect();
        (!workers.is_empty()).then_some(Queue { shared, workers })
    }
    pub fn terrain(&self) -> &Terrain {
        &self.shared.terrain
    }
    pub fn request(&self, key: PatchKey, priority: f32) {
        let mut s = self.shared.state();
        if s.building.contains(&key) || s.ready.iter().any(|b| b.key == key) {
            return;
        }
        if s.waiting.insert(key, priority).is_none() {
            self.shared.work.notify_one();
        }
    }
    pub fn cancel(&self, key: PatchKey) -> bool {
        self.shared.state().waiting.remove(&key).is_some()
    }
    pub fn poll(&self) -> Option<MeshView> {
        let mut s = self.shared.state();
        let b = s.ready.pop_front()?;
        s.last_id += 1;
        let view = MeshView {
            mesh_id: s.last_id,
            key: b.key.into(),
            centre: b.centre,
            vertices: b.vertices.as_ptr(),
            indices: b.indices.as_ptr(),
            vertex_count: b.vertices.len() as u32,
            index_count: b.indices.len() as u32,
            bounds_min: b.bounds[0],
            bounds_max: b.bounds[1],
            error_m: b.error_m,
            build_ms: b.build_ms,
        };
        // Moving the vectors into the map leaves their buffers in place.
        s.held.insert(view.mesh_id, b);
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
        let key = {
            let mut s = shared.state();
            loop {
                if s.closing {
                    return;
                }
                // At most some hundreds wait: a scan is nothing beside a build.
                let next = s.waiting.iter().max_by(|a, b| a.1.total_cmp(b.1).then_with(|| b.0.cmp(a.0))).map(|(k, _)| *k);
                if let Some(key) = next {
                    s.waiting.remove(&key);
                    s.building.insert(key);
                    break key;
                }
                s = shared.work.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let start = Instant::now();
        let mut made = catch_unwind(AssertUnwindSafe(|| build(&shared.terrain, key))).unwrap_or_else(|_| Built::failed(key));
        made.build_ms = start.elapsed().as_secs_f32() * 1e3;
        let mut s = shared.state();
        s.building.remove(&key);
        s.built += 1;
        s.bytes += made.bytes();
        s.ready.push_back(made);
    }
}
