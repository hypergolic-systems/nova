//! A planet's globe as Unity draws it: `nova-terrain`'s globe maps as
//! compressed textures with all their mips, a mesh with the relief in it, and both kept
//! on disk, because they take some seconds to make.

use std::ffi::{c_char, CStr};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use nova_terrain::bake::{fingerprint, srgb, FINGERPRINT, ROCK_SLOPE};
use nova_terrain::{recipe, GlobeMaps, Planet, Terrain, MATERIALS};

use crate::queue::stand_back;
use crate::{guard, with, Handle};

/// What a kept globe has to have been made by: the planet, and what this file
/// makes of its maps.
const MADE_BY: u64 = fingerprint(FINGERPRINT, include_bytes!("globe.rs"));
/// Quads round the mesh, and half as many from pole to pole: the most with
/// 16-bit indices.
const ROUND: usize = 360;
/// The planet's radius in the mesh, as in stock's.
const MESH_RADIUS: f64 = 1000.0;

/// Unity's axes. The normal is up, not the slope's: that is in the map.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlobeVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// East; `w` −1, so that Unity's bitangent is north.
    pub tangent: [f32; 4],
    /// `x` east from 180° west, `y` north from the south pole.
    pub uv: [f32; 2],
}

/// The memory is the library's until `nt_globe_free`.
#[repr(C)]
#[derive(Debug)]
pub struct NtGlobe {
    /// BC7 or DXT5, as asked for, `width` by half of it, largest mip first,
    /// down to 1 by 1; sRGB, with the share of open sea in alpha.
    pub colour: *const u8,
    /// DXT5, as Unity packs a normal map: x in alpha, y in green.
    pub normal: *const u8,
    pub vertices: *const GlobeVertex,
    pub indices: *const u16,
    pub map_bytes: u64,
    pub width: u32,
    pub vertex_count: u32,
    pub index_count: u32,
    /// Whether it was read from disk.
    pub kept: u32,
    pub ms: f32,
}

/// `view` is first, so that a pointer to it is one to the whole.
#[repr(C)]
struct Globe {
    view: NtGlobe,
    colour: Vec<u8>,
    normal: Vec<u8>,
    vertices: Vec<GlobeVertex>,
    indices: Vec<u16>,
}

/// Make a planet's globe, `width` pixels round (a power of two, 256 to
/// 16384), or read it back from the directory `keep` (null: nowhere) if it was
/// made there by this version of the planet. Seconds of work on `threads`
/// threads (0: the library's choice): call it on a thread of its own, which
/// it puts below the game's. Its colours are in BC7, or, for a graphics card
/// without that, in DXT5 (`dxt5` not 0), whose greys are a little green or
/// purple. A globe that cannot be kept is given all the same. Null for no such
/// planet or a bad width, and soon after the number at `stop` (null: none) is
/// no longer 0.
///
/// # Safety
/// `planet` and `keep` are null or zero-terminated strings; `stop` is null or
/// a number that is there, and only ever written whole, until this returns.
#[no_mangle]
pub unsafe extern "C" fn nt_globe(planet: *const c_char, width: u32, threads: u32, dxt5: u32, keep: *const c_char, stop: *const u32) -> *mut NtGlobe {
    let stop = stop.cast::<AtomicU32>().as_ref();
    let stop = move || stop.is_some_and(|s| s.load(Ordering::Relaxed) != 0);
    guard(std::ptr::null_mut(), || {
        let Some(planet) = text(planet).and_then(recipe::by_name) else { return std::ptr::null_mut() };
        if !width.is_power_of_two() || !(256..=16384).contains(&width) {
            return std::ptr::null_mut();
        }
        let threads = match threads {
            0 => std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 8),
            n => n.min(64) as usize,
        };
        stand_back();
        let start = Instant::now();
        let Some(globe) = make(planet, width as usize, threads, dxt5 != 0, text(keep).map(Path::new), &stop) else { return std::ptr::null_mut() };
        let mut globe = Box::new(globe);
        globe.view.ms = start.elapsed().as_secs_f32() * 1e3;
        Box::into_raw(globe).cast()
    })
}

/// Whether `nt_globe`, asked the same, would read its globe from disk.
///
/// # Safety
/// `planet` and `keep` are null or zero-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn nt_globe_kept(planet: *const c_char, width: u32, dxt5: u32, keep: *const c_char) -> bool {
    guard(false, || {
        let (Some(planet), Some(keep)) = (text(planet).and_then(recipe::by_name), text(keep)) else { return false };
        width.is_power_of_two() && open(&file(Path::new(keep), planet.name, width as usize, dxt5 != 0), map_bytes(width as usize)).is_some()
    })
}

unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() { None } else { CStr::from_ptr(p).to_str().ok() }
}

/// # Safety
/// `g` null or from `nt_globe`, and not freed.
#[no_mangle]
pub unsafe extern "C" fn nt_globe_free(g: *mut NtGlobe) {
    if !g.is_null() {
        guard((), || drop(Box::from_raw(g.cast::<Globe>())));
    }
}

/// The planet's colours as its ground's shader wants them, and its globe has
/// them: each of the eight materials' linear red, green and blue; then the
/// cosines of the slopes where rock begins and is all there is. 26 numbers.
///
/// # Safety
/// `h` as from `nt_open`; `out` null or 26 numbers' room.
#[no_mangle]
pub unsafe extern "C" fn nt_palette(h: *const Handle, out: *mut f32) -> bool {
    with(h, false, |h| {
        let out = out.cast::<[f32; MATERIALS * 3 + 2]>().as_mut()?;
        let palette = &h.queue.terrain().planet().palette;
        *out = std::array::from_fn(|i| if i < MATERIALS * 3 { palette[i / 3][i % 3] } else { ROCK_SLOPE[i - MATERIALS * 3] as f32 });
        Some(true)
    })
}

type Made = (Vec<u8>, Vec<u8>, Vec<GlobeVertex>);

fn make(planet: Planet, width: usize, threads: usize, plain: bool, keep: Option<&Path>, stop: &(dyn Fn() -> bool + Sync)) -> Option<Globe> {
    let file = keep.map(|k| file(k, planet.name, width, plain));
    let bytes = map_bytes(width);
    let read = file.as_deref().and_then(|f| read(f, bytes));
    let kept = read.is_some();
    let fresh = || -> Option<Made> {
        let maps = Terrain::new(planet.clone(), Vec::new()).bake_unless(width, threads, stop)?;
        let colour = mips(width, threads, |i| { let c = maps.colour[i]; [linear(c[0]), linear(c[1]), linear(c[2]), c[3] as f32 / 255.0] }, |[r, g, b, a]| [srgb(r), srgb(g), srgb(b), byte(a)], if plain { dxt5 } else { bc7 }, stop)?;
        // Unity's packing: x in alpha, y in green, and red at its most, by
        // which some of its shaders multiply alpha.
        let normal = mips(width, threads, |i| [1.0, maps.normal[i][1] as f32 / 255.0, 1.0, maps.normal[i][0] as f32 / 255.0], |c| c.map(byte), dxt5, stop)?;
        let vertices = vertices(&maps, &planet);
        if let Some(f) = &file {
            // Not kept: made again the next time.
            let _ = write(f, &colour, &normal, &vertices);
        }
        Some((colour, normal, vertices))
    };
    let (colour, normal, vertices) = read.or_else(fresh)?;
    let indices = indices();
    let view = NtGlobe {
        colour: colour.as_ptr(),
        normal: normal.as_ptr(),
        vertices: vertices.as_ptr(),
        indices: indices.as_ptr(),
        map_bytes: bytes as u64,
        width: width as u32,
        vertex_count: vertices.len() as u32,
        index_count: indices.len() as u32,
        kept: kept as u32,
        ms: 0.0,
    };
    Some(Globe { view, colour, normal, vertices, indices })
}

fn byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}
fn linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

// ---- The mesh

/// A vertex at each corner of a grid of latitudes and longitudes, the last
/// column over the first (a map's two sides are one place) and a row of them
/// at each pole.
fn vertices(maps: &GlobeMaps, planet: &Planet) -> Vec<GlobeVertex> {
    let across = ROUND / 2;
    let mut out = Vec::with_capacity((ROUND + 1) * (across + 1));
    for j in 0..=across {
        let y = j as f64 / across as f64;
        let (s, c) = ((y - 0.5) * std::f64::consts::PI).sin_cos();
        // One height for a pole, whichever column asks.
        let pole = (j == 0 || j == across).then(|| (0..ROUND).map(|i| maps.height_at(i as f64 / ROUND as f64, y)).sum::<f64>() / ROUND as f64);
        for i in 0..=ROUND {
            let x = i as f64 / ROUND as f64;
            let (e, n) = ((x % 1.0 - 0.5) * std::f64::consts::TAU).sin_cos();
            let h = pole.unwrap_or_else(|| maps.height_at(x % 1.0, y));
            let h = if planet.sea { h.max(0.0) } else { h };
            let up = [c * n, s, c * e];
            let r = MESH_RADIUS * (1.0 + h / planet.radius_m);
            out.push(GlobeVertex { position: up.map(|u| (u * r) as f32), normal: up.map(|u| u as f32), tangent: [-e as f32, 0.0, n as f32, -1.0], uv: [x as f32, y as f32] });
        }
    }
    out
}

/// Clockwise seen from the sky, as Unity's front is.
fn indices() -> Vec<u16> {
    let row = ROUND as u32 + 1;
    (0..ROUND as u32 / 2)
        .flat_map(|j| (0..ROUND as u32).map(move |i| j * row + i))
        .flat_map(|v| [v, v + row, v + 1, v + 1, v + row, v + row + 1])
        .map(|i| i as u16)
        .collect()
}

// ---- The textures

fn map_bytes(width: usize) -> usize {
    sizes(width).map(|(w, h)| w.div_ceil(4) * h.div_ceil(4) * 16).sum()
}
fn sizes(width: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..=width.ilog2()).map(move |k| (width >> k, (width / 2 >> k).max(1)))
}

type Pixels = [[u8; 4]; 16];

/// Every mip of a map, compressed. Averages are of what `pixel` gives; `store`
/// makes one into its bytes, and `pack` sixteen of those, four by four, into
/// a block's. `None` once `stop` says so.
fn mips(width: usize, threads: usize, pixel: impl Fn(usize) -> [f32; 4] + Sync, store: impl Fn([f32; 4]) -> [u8; 4] + Sync, pack: fn(&Pixels) -> [u8; 16], stop: &(dyn Fn() -> bool + Sync)) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(map_bytes(width));
    // The mip above the one being made; none beside the first, which is
    // `pixel`'s.
    let mut above: Vec<[f32; 4]> = Vec::new();
    for (k, (w, h)) in sizes(width).enumerate() {
        if k > 0 {
            let tall = if k == 1 { width / 2 } else { above.len() / (w * 2) };
            let half = |i: usize| {
                let (x, y) = (i % w * 2, i / w * 2);
                let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (y + b).min(tall - 1) * w * 2 + x + a).map(|i| if k == 1 { pixel(i) } else { above[i] });
                std::array::from_fn(|c| four.iter().map(|p| p[c]).sum::<f32>() * 0.25)
            };
            let mut mip = Vec::with_capacity(w * h);
            for y in 0..h {
                if stop() {
                    return None;
                }
                mip.extend((y * w..(y + 1) * w).map(half));
            }
            above = mip;
        }
        let at = |i: usize| if k == 0 { pixel(i) } else { above[i] };
        let (across, down) = (w.div_ceil(4), h.div_ceil(4));
        let mut blocks = vec![0u8; across * down * 16];
        let lines: Vec<Mutex<&mut [u8]>> = blocks.chunks_mut(across * 16).map(Mutex::new).collect();
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads.min(down) {
                s.spawn(|| loop {
                    if stop() {
                        break;
                    }
                    let j = next.fetch_add(1, Ordering::Relaxed);
                    let Some(line) = lines.get(j) else { break };
                    let mut line = line.lock().unwrap_or_else(PoisonError::into_inner);
                    for (i, block) in line.chunks_mut(16).enumerate() {
                        block.copy_from_slice(&pack(&std::array::from_fn(|p| store(at((j * 4 + p / 4).min(h - 1) * w + (i * 4 + p % 4).min(w - 1))))));
                    }
                });
            }
        });
        drop(lines);
        if stop() {
            return None;
        }
        out.extend_from_slice(&blocks);
    }
    Some(out)
}

/// The ends of a block's pixels on the line they spread most along.
fn spread(pixels: &[[f32; 4]; 16]) -> ([f32; 4], [f32; 4]) {
    let mean: [f32; 4] = std::array::from_fn(|c| pixels.iter().map(|p| p[c]).sum::<f32>() / 16.0);
    let mut of = [[0f32; 4]; 4];
    for p in pixels {
        for a in 0..4 {
            for b in 0..4 {
                of[a][b] += (p[a] - mean[a]) * (p[b] - mean[b]);
            }
        }
    }
    // The column that says most, turned toward the greatest spread.
    let start = (0..4).max_by(|a, b| of[*a][*a].total_cmp(&of[*b][*b])).unwrap_or(0);
    let mut axis = of[start];
    for _ in 0..6 {
        let most = axis.iter().fold(0f32, |m, v| m.max(v.abs()));
        if most < 1e-6 {
            return (mean, mean);
        }
        let unit = axis.map(|v| v / most);
        axis = std::array::from_fn(|a| (0..4).map(|b| of[a][b] * unit[b]).sum());
    }
    let square: f32 = axis.iter().map(|a| a * a).sum();
    let along = pixels.map(|p| (0..4).map(|c| (p[c] - mean[c]) * axis[c]).sum::<f32>() / square);
    let (first, last) = along.iter().fold((f32::MAX, f32::MIN), |(a, b), t| (a.min(*t), b.max(*t)));
    let end = |t: f32| std::array::from_fn(|c| (mean[c] + axis[c] * t).clamp(0.0, 255.0));
    (end(first), end(last))
}

/// Where a pixel is along the line from `a` to `b`, 0 to 1.
fn along(p: &[f32; 4], a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let square: f32 = (0..4).map(|c| (b[c] - a[c]) * (b[c] - a[c])).sum();
    if square <= 0.0 { 0.0 } else { ((0..4).map(|c| (p[c] - a[c]) * (b[c] - a[c])).sum::<f32>() / square).clamp(0.0, 1.0) }
}

/// BC7's mode 6: two ends of eight bits a channel, and sixteen steps between
/// them.
fn bc7(pixels: &Pixels) -> [u8; 16] {
    let pixels = pixels.map(|p| p.map(|c| c as f32));
    let (a, b) = spread(&pixels);
    // Seven bits a channel, and one lowest bit that all four share.
    let store = |e: [f32; 4]| {
        let with = |low: u32| e.map(|c| (((c - low as f32) * 0.5 + 0.5).max(0.0) as u32).min(127) << 1 | low);
        let off = |q: &[u32; 4]| (0..4).map(|c| (q[c] as f32 - e[c]).powi(2)).sum::<f32>();
        let (even, odd) = (with(0), with(1));
        if off(&odd) < off(&even) { odd } else { even }
    };
    let (mut a, mut b) = (store(a), store(b));
    let steps = |a: [u32; 4], b: [u32; 4]| {
        let (a, b) = (a.map(|c| c as f32), b.map(|c| c as f32));
        pixels.map(|p| (along(&p, &a, &b) * 15.0 + 0.5) as u128)
    };
    let mut step = steps(a, b);
    // The first pixel's step has one bit less: it is in the nearer half.
    if step[0] > 7 {
        std::mem::swap(&mut a, &mut b);
        step = step.map(|s| 15 - s);
    }
    let (mut out, mut at) = (1u128 << 6, 7);
    let mut put = |v: u128, bits: u32| {
        out |= v << at;
        at += bits;
    };
    for c in 0..4 {
        put(a[c] as u128 >> 1, 7);
        put(b[c] as u128 >> 1, 7);
    }
    put(a[0] as u128 & 1, 1);
    put(b[0] as u128 & 1, 1);
    for (i, s) in step.into_iter().enumerate() {
        put(s, if i == 0 { 3 } else { 4 });
    }
    out.to_le_bytes()
}

/// DXT5: alpha between its least and most, colour between the ends of the
/// line it spreads most along.
fn dxt5(pixels: &Pixels) -> [u8; 16] {
    let mut out = [0u8; 16];
    let (low, high) = pixels.iter().fold((255u8, 0u8), |(a, b), p| (a.min(p[3]), b.max(p[3])));
    out[0] = high;
    out[1] = low;
    if high > low {
        let mut bits = 0u64;
        for (i, p) in pixels.iter().enumerate() {
            // Sevenths down from the highest: code 0 is it, 1 the lowest, 2
            // to 7 those between.
            let down = ((high - p[3]) as u32 * 7 + (high - low) as u32 / 2) / (high - low) as u32;
            let code = match down {
                0 => 0,
                7 => 1,
                k => k as u64 + 1,
            };
            bits |= code << (3 * i);
        }
        out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    }
    let colour = pixels.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, 0.0]);
    let pack = |c: [f32; 4]| ((c[0] * 31.0 / 255.0 + 0.5) as u16) << 11 | ((c[1] * 63.0 / 255.0 + 0.5) as u16) << 5 | (c[2] * 31.0 / 255.0 + 0.5) as u16;
    let (a, b) = spread(&colour);
    let (a, b) = (pack(a).max(pack(b)), pack(a).min(pack(b)));
    out[8..10].copy_from_slice(&a.to_le_bytes());
    out[10..12].copy_from_slice(&b.to_le_bytes());
    if a > b {
        let open = |v: u16| [(v >> 11) as f32 * 255.0 / 31.0, (v >> 5 & 63) as f32 * 255.0 / 63.0, (v & 31) as f32 * 255.0 / 31.0, 0.0];
        let (a, b) = (open(a), open(b));
        let bits = colour.iter().enumerate().fold(0u32, |bits, (i, p)| bits | [0u32, 2, 3, 1][(along(p, &a, &b) * 3.0 + 0.5) as usize] << (2 * i));
        out[12..16].copy_from_slice(&bits.to_le_bytes());
    }
    out
}

// ---- Kept on disk
//
// Eight bytes of what made it, the colour, the normals, the vertices, and at
// the end the same eight bytes: a file cut short is not one.

fn raw(v: &[GlobeVertex]) -> &[u8] {
    // Floats only, with no padding between them.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

fn file(keep: &Path, planet: &str, width: usize, plain: bool) -> PathBuf {
    keep.join(format!("{planet}-{width}{}.globe", if plain { "-dxt5" } else { "" }))
}

const VERTICES: usize = (ROUND + 1) * (ROUND / 2 + 1);

/// A kept globe that is whole and this version's, past its first mark.
fn open(file: &Path, bytes: usize) -> Option<std::fs::File> {
    let mut f = std::fs::File::open(file).ok()?;
    let mut marks = [[0u8; 8]; 2];
    f.seek(SeekFrom::End(-8)).ok()?;
    f.read_exact(&mut marks[1]).ok()?;
    f.rewind().ok()?;
    f.read_exact(&mut marks[0]).ok()?;
    let whole = 16 + 2 * bytes + VERTICES * std::mem::size_of::<GlobeVertex>();
    (marks == [MADE_BY.to_le_bytes(); 2] && f.metadata().ok()?.len() == whole as u64).then_some(f)
}

fn read(file: &Path, bytes: usize) -> Option<Made> {
    let mut f = open(file, bytes)?;
    let (mut colour, mut normal) = (vec![0u8; bytes], vec![0u8; bytes]);
    f.read_exact(&mut colour).ok()?;
    f.read_exact(&mut normal).ok()?;
    let mut vertices = vec![GlobeVertex::default(); VERTICES];
    let len = std::mem::size_of_val(&vertices[..]);
    f.read_exact(unsafe { std::slice::from_raw_parts_mut(vertices.as_mut_ptr().cast(), len) }).ok()?;
    Some((colour, normal, vertices))
}

/// What a process that was killed as it wrote `file` left beside it. No
/// globe takes an hour to write, so nobody is at it still.
fn sweep(file: &Path) {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name().and_then(|n| n.to_str())) else { return };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let aside = entry.file_name().to_str().and_then(|n| n.strip_prefix(name)).is_some_and(|rest| rest.starts_with('.'));
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if aside && age.is_some_and(|a| a > Duration::from_secs(3600)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write(file: &Path, colour: &[u8], normal: &[u8], vertices: &[GlobeVertex]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    sweep(file);
    // Beside it first: a globe half written is never read.
    let mut aside = file.as_os_str().to_owned();
    aside.push(format!(".{}", std::process::id()));
    let aside = PathBuf::from(aside);
    let done = std::fs::File::create(&aside).and_then(|mut f| {
        for part in [&MADE_BY.to_le_bytes()[..], colour, normal, raw(vertices), &MADE_BY.to_le_bytes()] {
            f.write_all(part)?;
        }
        Ok(())
    });
    let done = done.and_then(|()| std::fs::rename(&aside, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&aside);
    }
    done
}
