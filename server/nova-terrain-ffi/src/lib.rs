//! `nova-terrain` for KSP: a C library, loaded by the plugin.
//!
//! A handle is a planet, worker threads and the meshes they made. Patches
//! are asked for with [`nt_request`], built in order of priority off the
//! caller's thread, and collected with [`nt_poll`]; heights are answered at
//! once. A mesh's memory is the library's until [`nt_release`] or
//! [`nt_close`].
//!
//! Directions and centres are `nova-terrain`'s: body-fixed, right-handed,
//! +Z north. A mesh's vertices are already in Unity's axes (y and z
//! swapped), which also makes the triangles wind the way Unity wants.
//!
//! Every function takes a null handle or pointer without harm, and no panic
//! crosses into C#: a call that panics answers as a refused one does, a
//! patch that panics comes back with no vertices. A handle must not be used
//! after it is closed.

mod globe;
mod hidden;
mod mesh;
mod queue;

use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use nova_terrain::bake::{ROCK_SHADE, ROCK_SLOPE};
use nova_terrain::{recipe, PatchKey, Terrain, MATERIALS};

pub use globe::*;
pub use hidden::{Block, Outline, BLOCKS};
pub use mesh::{Vertex, LEAN, WHOLE};
use queue::Queue;

/// Changes with every change to this interface or to what it generates.
pub const VERSION: u32 = 6;

pub struct Handle {
    queue: Queue,
    grid: Mutex<hidden::Grid>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NtKey {
    pub face: u32,
    pub level: u32,
    pub x: u32,
    pub y: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NtInfo {
    pub radius_m: f64,
    pub max_relief_m: f64,
    pub max_level: u32,
    pub sea: u32,
    /// Each material's colour, linear red, green and blue.
    pub palette: [[f32; 3]; MATERIALS],
    /// The cosines of the slopes where bare rock begins to show and where it
    /// is all there is.
    pub rock_slope: [f32; 2],
    /// `nova_terrain::bake::ROCK_SHADE`.
    pub rock_shade: [f32; 3],
    pub _pad: f32,
}

/// A built patch. With no vertices, the patch could not be built.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MeshView {
    pub mesh_id: u64,
    pub key: NtKey,
    /// Body-fixed, m; the vertices are about it.
    pub centre: [f64; 3],
    pub vertices: *const Vertex,
    pub indices: *const u16,
    /// What [`nt_hidden`] takes; gone with the mesh.
    pub outline: *const Outline,
    pub vertex_count: u32,
    pub index_count: u32,
    /// Around the vertices, their places on the parent patch too, Unity's
    /// axes, m.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub error_m: f32,
    pub build_ms: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NtStats {
    pub waiting: u32,
    pub building: u32,
    /// Built and not yet collected.
    pub ready: u32,
    /// Collected and not yet released.
    pub held: u32,
    /// Of all meshes, ready and held.
    pub bytes: u64,
    pub built: u64,
}

impl From<PatchKey> for NtKey {
    fn from(k: PatchKey) -> NtKey {
        NtKey { face: k.face as u32, level: k.level as u32, x: k.x, y: k.y }
    }
}

fn guard<R>(refused: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(refused)
}

/// # Safety
/// Null, or a handle from `nt_open` that is not closed.
unsafe fn with<R>(h: *const Handle, refused: R, f: impl FnOnce(&Handle) -> Option<R>) -> R
where
    R: Copy,
{
    match h.as_ref() {
        Some(h) => guard(refused, || f(h).unwrap_or(refused)),
        None => refused,
    }
}

fn patch(queue: &Queue, k: NtKey) -> Option<PatchKey> {
    let key = PatchKey { face: u8::try_from(k.face).ok()?, level: u8::try_from(k.level).ok()?, x: k.x, y: k.y };
    (key.is_valid() && key.level <= queue.terrain().planet().max_level).then_some(key)
}

#[no_mangle]
pub extern "C" fn nt_version() -> u32 {
    VERSION
}

/// Null for a planet there is no recipe for. `threads` 0: the library's
/// choice.
///
/// # Safety
/// `planet` is null or a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn nt_open(planet: *const c_char, threads: u32) -> *mut Handle {
    if planet.is_null() {
        return std::ptr::null_mut();
    }
    guard(std::ptr::null_mut(), || {
        let Some(planet) = CStr::from_ptr(planet).to_str().ok().and_then(recipe::by_name) else { return std::ptr::null_mut() };
        let threads = match threads {
            0 => std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 8),
            n => n.min(64) as usize,
        };
        Queue::new(Terrain::new(planet, Vec::new()), threads).map_or(std::ptr::null_mut(), |queue| Box::into_raw(Box::new(Handle { queue, grid: Default::default() })))
    })
}

/// # Safety
/// `h` as from `nt_open`; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn nt_info(h: *const Handle, out: *mut NtInfo) -> bool {
    with(h, false, |h| {
        let p = h.queue.terrain().planet();
        *out.as_mut()? = NtInfo { radius_m: p.radius_m, max_relief_m: p.max_relief_m, max_level: p.max_level as u32, sea: p.sea as u32, palette: p.palette, rock_slope: ROCK_SLOPE.map(|c| c as f32), rock_shade: ROCK_SHADE.map(|c| c as f32), _pad: 0.0 };
        Some(true)
    })
}

/// Ask for a patch; the highest priority is built first. Asking again for
/// one still waiting changes its priority, and for one being built or not
/// yet collected nothing: each is answered once. False: there is no such
/// patch.
///
/// # Safety
/// `h` as from `nt_open`.
#[no_mangle]
pub unsafe extern "C" fn nt_request(h: *const Handle, key: NtKey, priority: f32) -> bool {
    with(h, false, |h| {
        if priority.is_nan() {
            return None;
        }
        h.queue.request(patch(&h.queue, key)?, priority);
        Some(true)
    })
}

/// Take back a request. True: it will not be answered. False: it was not
/// waiting (being built or built already, it is still answered).
///
/// # Safety
/// `h` as from `nt_open`.
#[no_mangle]
pub unsafe extern "C" fn nt_cancel(h: *const Handle, key: NtKey) -> bool {
    with(h, false, |h| Some(h.queue.cancel(patch(&h.queue, key)?)))
}

/// Collect a built patch, if there is one.
///
/// # Safety
/// `h` as from `nt_open`; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn nt_poll(h: *const Handle, out: *mut MeshView) -> bool {
    with(h, false, |h| {
        let out = out.as_mut()?;
        *out = h.queue.poll()?;
        Some(true)
    })
}

/// Free a mesh. False: there is none of that id.
///
/// # Safety
/// `h` as from `nt_open`; the mesh's memory is not used again.
#[no_mangle]
pub unsafe extern "C" fn nt_release(h: *const Handle, mesh_id: u64) -> bool {
    with(h, false, |h| Some(h.queue.release(mesh_id)))
}

/// The finest ground's height above the radius, m, along `dir` (three
/// numbers, any length above zero). NaN for a bad argument.
///
/// # Safety
/// `h` as from `nt_open`; `dir` null or three numbers.
#[no_mangle]
pub unsafe extern "C" fn nt_height(h: *const Handle, dir: *const f64) -> f64 {
    with(h, f64::NAN, |h| {
        let d = *dir.cast::<[f64; 3]>().as_ref()?;
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        (l.is_finite() && l > 0.0).then(|| h.queue.terrain().height(d.map(|c| c / l)))
    })
}

/// Which of the patches drawn are hidden behind the others: 1 in `hidden`
/// for those, 0 for the rest, and how many they are. `eye` is from the
/// planet's centre, body-fixed, m, and above the ground under it; the
/// answer holds for any eye within `about` m of it. All the ground nearer
/// than `known`, radians at the planet's centre from under the eye, must be
/// among them. `top`: how high above the radius what is drawn
/// with a patch reaches, m (the sea's surface: 0), or -infinity.
///
/// # Safety
/// `h` as from `nt_open`; `eye` null or three numbers; `outlines` null or
/// `count` outlines; `hidden` null or room for `count`.
#[no_mangle]
pub unsafe extern "C" fn nt_hidden(h: *const Handle, eye: *const f64, about: f64, known: f64, top: f32, outlines: *const *const Outline, count: u32, hidden: *mut u8) -> u32 {
    with(h, 0, |h| {
        let eye = *eye.cast::<[f64; 3]>().as_ref()?;
        if outlines.is_null() || hidden.is_null() || count == 0 {
            return None;
        }
        let outlines = std::slice::from_raw_parts(outlines, count as usize);
        let out = std::slice::from_raw_parts_mut(hidden, count as usize);
        out.fill(0);
        if !eye.iter().all(|c| c.is_finite()) || !known.is_finite() || !(about >= 0.0 && about < 1e4) || outlines.iter().any(|o| o.is_null()) {
            return None;
        }
        let mut grid = h.grid.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = 0;
        hidden::hidden(&mut grid, h.queue.terrain().planet().radius_m, eye, about, known, top, outlines.iter().map(|&o| &*o), |i, is| {
            out[i] = is as u8;
            found += is as u32;
        });
        Some(found)
    })
}

/// Change the ground. 0 when applied. The generator takes no edits yet:
/// always -1.
///
/// # Safety
/// `h` as from `nt_open`; `bytes` null or `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn nt_edit(_h: *mut Handle, _bytes: *const u8, _len: usize) -> i32 {
    -1
}

/// # Safety
/// `h` as from `nt_open`; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn nt_stats(h: *const Handle, out: *mut NtStats) -> bool {
    with(h, false, |h| {
        *out.as_mut()? = h.queue.stats();
        Some(true)
    })
}

/// Stop and free everything, meshes not released included. Waits for the
/// patches being built (tens of milliseconds); those waiting are dropped.
///
/// # Safety
/// `h` null or from `nt_open`, not closed, and used by nobody else now.
#[no_mangle]
pub unsafe extern "C" fn nt_close(h: *mut Handle) {
    if !h.is_null() {
        guard((), || drop(Box::from_raw(h)));
    }
}
