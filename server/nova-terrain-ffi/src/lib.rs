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
mod lava;
pub mod mesh;
mod queue;
pub mod relief;

use std::ffi::{c_char, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use nova_terrain::bake::{ROCK_SHADE, ROCK_SLOPE};
use nova_terrain::{recipe, Edit, PatchKey, Terrain, MATERIALS};

pub use globe::*;
pub use hidden::{Block, Outline, BLOCKS};
pub use lava::{nt_lava_lake, nt_lava_nodes, nt_mesh_lava, LavaView, NtLavaNode, NtLavaVertex, IS_GONE, IS_LAKE};
pub use mesh::{Vertex, LEAN, WHOLE};
use mesh::Job;
use queue::Queue;

/// Changes with every change to this interface or to what it generates.
pub const VERSION: u32 = 14;

pub struct Handle {
    queue: Queue,
    grid: Mutex<hidden::Grid>,
}

/// The face that says a key is of a volume: `x` is its number, the rest 0.
pub const VOLUME: u32 = 6;

/// A patch, or a volume of the planet's: a cave.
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

/// A cave: what is not a height.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NtVolume {
    /// Body-fixed, m; everything of it is within `half_m` of it.
    pub centre: [f64; 3],
    pub half_m: f64,
    /// The direction of its opening, and how wide that is.
    pub opening: [f64; 3],
    pub opening_m: f64,
}

/// A built patch or volume. With no vertices, the patch could not be built.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MeshView {
    pub mesh_id: u64,
    pub key: NtKey,
    /// Body-fixed, m; the vertices are about it.
    pub centre: [f64; 3],
    pub vertices: *const Vertex,
    /// Of `index_bytes` each: 2, or 4 where there are too many vertices.
    pub indices: *const c_void,
    /// What [`nt_hidden`] takes; gone with the mesh.
    pub outline: *const Outline,
    pub vertex_count: u32,
    pub index_count: u32,
    pub index_bytes: u32,
    /// Around the vertices, their places on the parent patch too, Unity's
    /// axes, m.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub error_m: f32,
    pub build_ms: f32,
}

/// A patch's relief: two textures and their mipmaps (`relief.rs`). Null, if
/// it could not be made.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReliefView {
    /// To give back with [`nt_release`].
    pub id: u64,
    pub key: NtKey,
    pub colour: *const u8,
    pub lean: *const u8,
    /// Of each of the two.
    pub bytes: u32,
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

impl From<Job> for NtKey {
    fn from(job: Job) -> NtKey {
        match job {
            Job::Patch(k) | Job::Relief(k) => k.into(),
            Job::Volume(i) => NtKey { face: VOLUME, level: 0, x: i, y: 0 },
        }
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

fn job(queue: &Queue, k: NtKey) -> Option<Job> {
    let terrain = queue.terrain();
    if k.face == VOLUME {
        return ((k.x as usize) < terrain.volumes().len() && k.level == 0 && k.y == 0).then_some(Job::Volume(k.x));
    }
    let key = PatchKey { face: u8::try_from(k.face).ok()?, level: u8::try_from(k.level).ok()?, x: k.x, y: k.y };
    (key.is_valid() && key.level <= terrain.planet().max_level).then_some(Job::Patch(key))
}

fn relief_job(queue: &Queue, k: NtKey) -> Option<Job> {
    match job(queue, k)? {
        Job::Patch(key) if queue.terrain().has_relief(key.level) => Some(Job::Relief(key)),
        _ => None,
    }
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
        let terrain = h.queue.terrain();
        let p = terrain.planet();
        *out.as_mut()? = NtInfo { radius_m: p.radius_m, max_relief_m: p.max_relief_m, max_level: p.max_level as u32, sea: p.sea.is_some() as u32, palette: p.palette, rock_slope: ROCK_SLOPE.map(|c| c as f32), rock_shade: ROCK_SHADE.map(|c| c as f32), _pad: 0.0 };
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
        h.queue.request(job(&h.queue, key)?, priority);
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
    with(h, false, |h| Some(h.queue.cancel(job(&h.queue, key)?)))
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

/// Ask for a patch's relief, as [`nt_request`] asks for its mesh; what is
/// asked for of meshes is built first. False: the patch is none that has one
/// ([`nova_terrain::Terrain::has_relief`]).
///
/// # Safety
/// `h` as from `nt_open`.
#[no_mangle]
pub unsafe extern "C" fn nt_request_relief(h: *const Handle, key: NtKey, priority: f32) -> bool {
    with(h, false, |h| {
        if priority.is_nan() {
            return None;
        }
        h.queue.request(relief_job(&h.queue, key)?, priority);
        Some(true)
    })
}

/// As [`nt_cancel`], for a relief.
///
/// # Safety
/// `h` as from `nt_open`.
#[no_mangle]
pub unsafe extern "C" fn nt_cancel_relief(h: *const Handle, key: NtKey) -> bool {
    with(h, false, |h| Some(h.queue.cancel(relief_job(&h.queue, key)?)))
}

/// Collect a relief that is made, if there is one.
///
/// # Safety
/// `h` as from `nt_open`; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn nt_poll_relief(h: *const Handle, out: *mut ReliefView) -> bool {
    with(h, false, |h| {
        let out = out.as_mut()?;
        *out = h.queue.poll_relief()?;
        Some(true)
    })
}

/// Free a mesh or a relief. False: there is none of that id.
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

/// Give the ground its changes: `bytes` is every edit there is, `Edit::BYTES`
/// each, one after the other, and those not among them are no more. Every
/// mesh collected from now on has just these; heights have them once a worker
/// has made the ground, some milliseconds later. False, and nothing changes,
/// for bytes that are not edits.
///
/// Meshes collected before are the caller's to ask for again: [`nt_touches`].
///
/// # Safety
/// `h` as from `nt_open`; `bytes` null (no edits) or `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn nt_edit(h: *const Handle, bytes: *const u8, len: usize) -> bool {
    with(h, false, |h| {
        let bytes = match bytes.is_null() {
            true if len == 0 => &[][..],
            true => return None,
            false => std::slice::from_raw_parts(bytes, len),
        };
        if len % Edit::BYTES != 0 {
            return None;
        }
        let edits = bytes.chunks_exact(Edit::BYTES).map(Edit::from_bytes).collect::<Option<Vec<Edit>>>()?;
        h.queue.edit(edits);
        Some(true)
    })
}

/// Whether the ground has the newest edits it was given: what is asked of it,
/// and not of a mesh ([`nt_height`], [`nt_lava_nodes`]), is without them for
/// some milliseconds after [`nt_edit`].
///
/// # Safety
/// `h` as from `nt_open`.
#[no_mangle]
pub unsafe extern "C" fn nt_is_made(h: *const Handle) -> bool {
    with(h, false, |h| Some(h.queue.is_made()))
}

/// What one edit (`Edit::BYTES` bytes) is to a patch or volume. 0: nothing,
/// nor to any patch within it. 1: it is there and too small to show; only
/// what the patch says it leaves out changes. 2: the mesh has it.
///
/// # Safety
/// `h` as from `nt_open`; `edit` null or `Edit::BYTES` bytes.
#[no_mangle]
pub unsafe extern "C" fn nt_touches(h: *const Handle, edit: *const u8, key: NtKey) -> u32 {
    with(h, 0, |h| {
        let edit = Edit::from_bytes(edit.cast::<[u8; Edit::BYTES]>().as_ref()?)?;
        let terrain = h.queue.terrain();
        Some(match job(&h.queue, key)? {
            Job::Volume(i) => 2 * terrain.edit_touches_volume(&edit, i as usize) as u32,
            Job::Patch(k) | Job::Relief(k) if terrain.edit_redraws(&edit, k) => 2,
            Job::Patch(k) | Job::Relief(k) => terrain.edit_is_under(&edit, k) as u32,
        })
    })
}

/// The planet's volumes, up to `room` of them; answers how many there are.
///
/// # Safety
/// `h` as from `nt_open`; `out` null or `room` writable.
#[no_mangle]
pub unsafe extern "C" fn nt_volumes(h: *const Handle, out: *mut NtVolume, room: u32) -> u32 {
    with(h, 0, |h| {
        let terrain = h.queue.terrain();
        for (i, v) in terrain.volumes().iter().enumerate().take(if out.is_null() { 0 } else { room as usize }) {
            out.add(i).write(NtVolume { centre: v.centre, half_m: v.half_m, opening: v.opening, opening_m: v.opening_m });
        }
        Some(terrain.volumes().len() as u32)
    })
}

/// The finest patches a volume may be open to the sky within, of the ground
/// the last volume collected was made of, or newer: up to `room`; answers how
/// many there are. Such a patch has a hole there, where a coarser one has a
/// pit: draw all of them or none, with the volume.
///
/// # Safety
/// `h` as from `nt_open`; `out` null or `room` writable.
#[no_mangle]
pub unsafe extern "C" fn nt_openings(h: *const Handle, out: *mut NtKey, room: u32) -> u32 {
    with(h, 0, |h| {
        let terrain = h.queue.terrain();
        for (i, k) in terrain.openings().iter().enumerate().take(if out.is_null() { 0 } else { room as usize }) {
            out.add(i).write((*k).into());
        }
        Some(terrain.openings().len() as u32)
    })
}

/// How far of the way from `from` to `to` (body-fixed, m) a camera may go that
/// looks at `from` in a cave, `margin_m` off its rock: 0 to 1. 1 where `from`
/// is in no cave.
///
/// # Safety
/// `h` as from `nt_open`; `from` and `to` null or three doubles.
#[no_mangle]
pub unsafe extern "C" fn nt_open_way(h: *const Handle, from: *const f64, to: *const f64, margin_m: f64) -> f64 {
    with(h, 1.0, |h| {
        let (from, to) = (*from.cast::<[f64; 3]>().as_ref()?, *to.cast::<[f64; 3]>().as_ref()?);
        Some(h.queue.terrain().open_way(from, to, margin_m))
    })
}

/// Whether a place (body-fixed, m) is in a cave's air: under where the ground
/// would be if there were no cave, and not in the rock.
///
/// # Safety
/// `h` as from `nt_open`; `at` null or three doubles.
#[no_mangle]
pub unsafe extern "C" fn nt_in_cave(h: *const Handle, at: *const f64) -> bool {
    with(h, false, |h| {
        let at = *at.cast::<[f64; 3]>().as_ref()?;
        Some(h.queue.terrain().is_in_volume(at, 0.0))
    })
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
