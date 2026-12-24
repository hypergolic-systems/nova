//! A planet's globe as Unity is given it.

use std::ffi::CString;
use std::ptr::null;

#[path = "../../nova-terrain/tests/common/mod.rs"]
mod common;

use nova_terrain::{recipe, GlobeMaps, Terrain};
use nova_terrain_ffi::*;

fn globe(name: &str, width: u32, keep: Option<&str>) -> *mut NtGlobe {
    globe_as(name, width, false, keep, null())
}
fn globe_as(name: &str, width: u32, dxt5: bool, keep: Option<&str>, stop: *const u32) -> *mut NtGlobe {
    let (name, keep) = (CString::new(name).unwrap(), keep.map(|k| CString::new(k).unwrap()));
    unsafe { nt_globe(name.as_ptr(), width, 6, dxt5 as u32, keep.as_ref().map_or(null(), |k| k.as_ptr()), stop) }
}
fn kept(name: &str, width: u32, dxt5: bool, keep: &str) -> bool {
    let (name, keep) = (CString::new(name).unwrap(), CString::new(keep).unwrap());
    unsafe { nt_globe_kept(name.as_ptr(), width, dxt5 as u32, keep.as_ptr()) }
}
fn maps(g: &NtGlobe) -> [&[u8]; 2] {
    [g.colour, g.normal].map(|p| unsafe { std::slice::from_raw_parts(p, g.map_bytes as usize) })
}
fn vertices(g: &NtGlobe) -> &[GlobeVertex] {
    unsafe { std::slice::from_raw_parts(g.vertices, g.vertex_count as usize) }
}
/// A pixel of a DXT5 image `wide` across, by the format's own rules.
fn pixel(data: &[u8], wide: usize, x: usize, y: usize) -> [f64; 4] {
    let b = &data[(y / 4 * (wide / 4) + x / 4) * 16..][..16];
    let i = y % 4 * 4 + x % 4;
    let (a0, a1) = (b[0] as f64, b[1] as f64);
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]) >> (3 * i) & 7;
    let alpha = match bits {
        0 => a0,
        1 => a1,
        k if a0 > a1 => ((8 - k) as f64 * a0 + (k - 1) as f64 * a1) / 7.0,
        6 => 0.0,
        7 => 255.0,
        k => ((6 - k) as f64 * a0 + (k - 1) as f64 * a1) / 5.0,
    };
    let open = |v: u16| [(v >> 11) as f64 * 255.0 / 31.0, (v >> 5 & 63) as f64 * 255.0 / 63.0, (v & 31) as f64 * 255.0 / 31.0];
    let (c0, c1) = (open(u16::from_le_bytes([b[8], b[9]])), open(u16::from_le_bytes([b[10], b[11]])));
    let t = [0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0][(u32::from_le_bytes([b[12], b[13], b[14], b[15]]) >> (2 * i) & 3) as usize];
    [c0[0] + (c1[0] - c0[0]) * t, c0[1] + (c1[1] - c0[1]) * t, c0[2] + (c1[2] - c0[2]) * t, alpha]
}

/// A pixel of a BC7 image whose blocks are all of mode 6, by its rules.
fn pixel7(data: &[u8], wide: usize, x: usize, y: usize) -> [f64; 4] {
    let b = u128::from_le_bytes(data[(y / 4 * (wide / 4) + x / 4) * 16..][..16].try_into().unwrap());
    assert_eq!(b & 127, 64, "mode 6");
    let bits = |at: usize, n: u32| (b >> at & ((1 << n) - 1)) as u32;
    let i = y % 4 * 4 + x % 4;
    let step = if i == 0 { bits(65, 3) } else { bits(64 + 4 * i, 4) } as usize;
    let w = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64][step];
    std::array::from_fn(|c| {
        let (e0, e1) = (bits(7 + 14 * c, 7) << 1 | bits(63, 1), bits(14 + 14 * c, 7) << 1 | bits(64, 1));
        (((64 - w) * e0 + w * e1 + 32) >> 6) as f64
    })
}

/// What Unity unpacks is what was baked, but for what the formats lose.
#[test]
fn the_textures_are_the_maps() {
    const W: usize = 1024;
    for p in common::planets() {
        let g = globe(p.name, W as u32, None);
        let view = unsafe { &*g };
        let [colour, normal] = maps(view);
        let made: GlobeMaps = Terrain::new(p.clone(), Vec::new()).bake(W, 6);
        let mut off = [0.0f64; 6];
        for i in 0..W * W / 2 {
            let (c, n) = (pixel7(colour, W, i % W, i / W), pixel(normal, W, i % W, i / W));
            for k in 0..4 {
                off[k] += (c[k] - made.colour[i][k] as f64).abs();
            }
            off[4] += (n[3] - made.normal[i][0] as f64).abs();
            off[5] += (n[1] - made.normal[i][1] as f64).abs();
        }
        let off = off.map(|o| o / (W * W / 2) as f64);
        println!("{}: mean off, of 255: {off:.2?}", p.name);
        assert!(off.iter().all(|o| *o < 2.0), "{}: {off:?}", p.name);
        // Down to one pixel, and nothing after it.
        let all: usize = (0..=10).map(|k| (W >> k).div_ceil(4) * (W / 2 >> k).max(1).div_ceil(4) * 16).sum();
        assert_eq!(view.map_bytes as usize, all);
        unsafe { nt_globe_free(g) };
    }
}

/// Relief is the ground's, up is out, a triangle's front is to the sky, and a
/// place on the mesh wears the pixel over that place.
#[test]
fn the_mesh_is_the_planet() {
    for p in common::planets() {
        let g = globe(p.name, 512, None);
        let view = unsafe { &*g };
        let v = vertices(view);
        let t = Terrain::new(p.clone(), Vec::new());
        let (mut worst, mut tall) = (0.0f64, 0.0f64);
        for q in v {
            let [x, y, z] = q.position.map(|c| c as f64);
            let r = (x * x + y * y + z * z).sqrt();
            let dir = [x / r, z / r, y / r];
            let above = (r / 1000.0 - 1.0) * p.radius_m;
            let want = t.sample(dir, std::f64::consts::TAU * p.radius_m / 512.0).height_m;
            let want = if p.sea.is_some() { want.max(0.0) } else { want };
            worst += (above - want).abs() / v.len() as f64;
            tall = tall.max(above);
            // Where it is on the map: longitude, latitude.
            let (lon, lat) = (dir[1].atan2(dir[0]) / std::f64::consts::TAU + 0.5, dir[2].asin() / std::f64::consts::PI + 0.5);
            assert!((lat - q.uv[1] as f64).abs() < 1e-5);
            if lat > 0.001 && lat < 0.999 {
                let apart = (lon - q.uv[0] as f64).abs();
                assert!(apart.min(1.0 - apart) < 1e-5, "{lon} {:?}", q.uv);
            }
        }
        assert!(worst < 0.02 * p.max_relief_m && tall > 0.2 * p.max_relief_m, "{}: {worst} off, {tall} tall", p.name);
        let indices = unsafe { std::slice::from_raw_parts(view.indices, view.index_count as usize) };
        for t in indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| v[i as usize].position.map(|x| x as f64));
            let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            // Clockwise in Unity's left-handed axes: this cross product is out.
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            assert!(n[0] * a[0] + n[1] * a[1] + n[2] * a[2] >= -1e-3, "{t:?}");
        }
        unsafe { nt_globe_free(g) };
    }
}

#[test]
fn a_kept_globe_is_the_one_that_was_made() {
    let dir = std::env::temp_dir().join(format!("nova-globe-{}", std::process::id()));
    let keep = dir.join("a").to_str().unwrap().to_owned();
    assert!(!kept("Mun", 256, false, &keep));
    let (first, again) = (globe("Mun", 256, Some(&keep)), globe("Mun", 256, Some(&keep)));
    assert!(kept("Mun", 256, false, &keep) && !kept("Mun", 512, false, &keep) && !kept("Mun", 256, true, &keep) && !kept("Duna", 256, false, &keep));
    let (a, b) = unsafe { (&*first, &*again) };
    assert_eq!((a.kept, b.kept), (0, 1));
    assert!(maps(a) == maps(b) && vertices(a) == vertices(b));
    // Of another making, or cut short: made again.
    let file = std::fs::read_dir(&keep).unwrap().next().unwrap().unwrap().path();
    let good = std::fs::read(&file).unwrap();
    let mut other = good.clone();
    other[0] ^= 1;
    for bad in [&other[..], &good[..good.len() - 1], &good[..100], &[]] {
        std::fs::write(&file, bad).unwrap();
        assert!(!kept("Mun", 256, false, &keep));
        let g = globe("Mun", 256, Some(&keep));
        assert_eq!(unsafe { (*g).kept }, 0);
        assert!(maps(unsafe { &*g }) == maps(a));
        unsafe { nt_globe_free(g) };
        assert!(std::fs::read(&file).unwrap() == good);
    }
    // What a killed process left goes when the next is written; what one may
    // still be writing stays, and so does another globe's.
    let beside = |of: &str, age: u64| {
        let path = std::path::Path::new(&keep).join(of);
        std::fs::File::create(&path).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        path
    };
    let name = file.file_name().unwrap().to_str().unwrap();
    let (dead, alive, other) = (beside(&format!("{name}.1"), 7200), beside(&format!("{name}.2"), 60), beside("Duna-256.globe.1", 7200));
    std::fs::remove_file(&file).unwrap();
    unsafe { nt_globe_free(globe("Mun", 256, Some(&keep))) };
    assert!(file.exists() && !dead.exists() && alive.exists() && other.exists());
    // Nowhere to keep it: made all the same.
    std::fs::write(dir.join("file"), b"").unwrap();
    let g = globe("Mun", 256, Some(dir.join("file/under").to_str().unwrap()));
    assert!(!g.is_null());
    unsafe {
        nt_globe_free(g);
        nt_globe_free(first);
        nt_globe_free(again);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A bake that is not wanted any more ends long before it would have, and
/// keeps nothing.
#[test]
fn a_bake_can_be_stopped() {
    let dir = std::env::temp_dir().join(format!("nova-globe-stop-{}", std::process::id()));
    let stop = std::sync::atomic::AtomicU32::new(0);
    let (made, took) = std::thread::scope(|s| {
        // Minutes of work.
        let bake = s.spawn(|| globe_as("Kerbin", 16384, false, Some(dir.to_str().unwrap()), stop.as_ptr()) as usize);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!bake.is_finished());
        let from = std::time::Instant::now();
        stop.store(1, std::sync::atomic::Ordering::Relaxed);
        (bake.join().unwrap(), from.elapsed())
    });
    println!("stopped in {took:?}");
    assert!(made == 0 && took.as_secs() < 5 && !dir.exists(), "{took:?}");
}

/// For a card without BC7. Its five and six bits a channel lose more.
#[test]
fn the_colours_can_be_had_in_dxt5() {
    const W: usize = 512;
    let g = globe_as("Kerbin", W as u32, true, None, null());
    let [colour, _] = maps(unsafe { &*g });
    let made = Terrain::new(recipe::by_name("Kerbin").unwrap(), Vec::new()).bake(W, 6);
    let mut off = [0.0f64; 4];
    for i in 0..W * W / 2 {
        let c = pixel(colour, W, i % W, i / W);
        for k in 0..4 {
            off[k] += (c[k] - made.colour[i][k] as f64).abs() / (W * W / 2) as f64;
        }
    }
    println!("{off:.2?}");
    assert!(off.iter().all(|o| *o < 6.0), "{off:?}");
    unsafe { nt_globe_free(g) };
}

#[test]
fn bad_arguments_are_refused() {
    assert!(globe("Jool", 512, None).is_null());
    for width in [0, 100, 128, 1000, 32768] {
        assert!(globe("Mun", width, None).is_null());
    }
    unsafe {
        assert!(nt_globe(null(), 512, 1, 0, null(), null()).is_null() && !nt_globe_kept(null(), 512, 0, null()));
        nt_globe_free(std::ptr::null_mut());
    }
}

/// A bake leaves the machine to the ground: it is slowed while patches are
/// being built, ends all the same, and gives the same globe.
#[test]
fn a_bake_makes_way_for_the_ground() {
    const W: u32 = 512;
    let time = || {
        let from = std::time::Instant::now();
        let g = globe("Mun", W, None);
        (from.elapsed().as_secs_f64(), g)
    };
    let name = CString::new("Mun").unwrap();
    let handle = unsafe { nt_open(name.as_ptr(), 1) };
    // The patches are of level 6 and one thread's: always one being built.
    let ask = |n: u32| (0..n).for_each(|i| assert!(unsafe { nt_request(handle, NtKey { face: i / 4096, level: 6, x: i % 64, y: i / 64 % 64 }, 1.0) }));
    ask(4000);
    let (busy, slow) = time();
    let mut stats = NtStats::default();
    assert!(unsafe { nt_stats(handle, &mut stats) } && stats.waiting > 0, "the ground was done first");
    unsafe { nt_close(handle) };
    // The better of two: others use this machine too.
    let (first, spare) = time();
    let (again, quick) = time();
    unsafe { nt_globe_free(spare) };
    let alone = first.min(again);
    println!("{busy:.2} s beside the ground, {alone:.2} s alone");
    assert!(maps(unsafe { &*slow }) == maps(unsafe { &*quick }));
    assert!(busy > 1.5 * alone, "{busy} s beside the ground, {alone} s alone");
    unsafe {
        nt_globe_free(slow);
        nt_globe_free(quick);
    }
}
