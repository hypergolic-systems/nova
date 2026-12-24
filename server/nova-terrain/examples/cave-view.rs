//! Pictures of a planet's cave (`--planet`, or the Mun's) with no KSP, from the meshes KSP is given,
//! with the sun's shadows; and what caves and edits cost.
//!
//!   cave-view above|rim|floor|tube|afar|pit -o out.png [--at x,y,z --to x,y,z --fov --width --height --sun-up --sun-from --level]
//!   cave-view bench
//!
//! Places are metres east, north and up from the ground beside the opening.
//! The named views are the Mun's: elsewhere say `--at` and `--to`. `--lamp n`
//! hangs a lamp at the eye.
//! `pit` draws no finest patch, as from afar. `--crater x,y,radius,depth` and `--mound x,y,radius,height` add edits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use nova_terrain::math::{add, cross, direction, dot, hash, length, normalize, scale, smoothstep, sub, unit, V};
use nova_terrain::{recipe, Edit, EditShape, PatchKey, PatchMesh, Planet, Surface, Terrain, CELLS, ROCK};

fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..12)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    while let Some((i, item)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| items.get(i).map(|t| (i, t))) {
                        mine.push((i, f(item)));
                    }
                    mine
                })
            })
            .collect();
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// A view: a perspective one, or a flat one of `tall` metres if `flat`.
struct Camera {
    at: V,
    right: V,
    up: V,
    forward: V,
    tall: f64,
    wide: f64,
    flat: bool,
}
impl Camera {
    fn new(at: V, to: V, up: V, tall: f64, wide: f64, flat: bool) -> Camera {
        let forward = normalize(sub(to, at));
        let right = normalize(cross(forward, up));
        Camera { at, right, up: cross(right, forward), forward, tall, wide, flat }
    }
    fn see(&self, p: V) -> V {
        let v = sub(p, self.at);
        [dot(v, self.right), dot(v, self.up), dot(v, self.forward)]
    }
    /// Across and down the picture from 0 to 1, of a point as `see` has it.
    fn screen(&self, v: V) -> [f64; 2] {
        let k = if self.flat { 1.0 } else { v[2] };
        [(v[0] / k / self.wide + 1.0) * 0.5, (1.0 - v[1] / k / self.tall) * 0.5]
    }
}

type Pixel = Option<(f64, u32, u32, [f64; 3])>;

/// What each pixel shows: its depth, mesh, triangle and place in it. Faces
/// turned away are left out unless `both`.
fn raster(meshes: &[PatchMesh], c: &Camera, w: usize, h: usize, both: bool) -> Vec<Pixel> {
    const BANDS: usize = 24;
    let bands: Vec<usize> = (0..BANDS).collect();
    parallel(&bands, |b| {
        let (y0, y1) = (b * h / BANDS, (b + 1) * h / BANDS);
        let mut out: Vec<Pixel> = vec![None; w * (y1 - y0)];
        for (mi, m) in meshes.iter().enumerate() {
            let seen: Vec<V> = m.positions.iter().map(|p| c.see(add(m.centre, p.map(|x| x as f64)))).collect();
            for (ti, tri) in m.triangles.iter().enumerate() {
                let v = tri.map(|i| seen[i as usize]);
                if v.iter().any(|v| v[2] < 0.1) {
                    continue;
                }
                let s = v.map(|v| c.screen(v)).map(|[x, y]| [x * w as f64, y * h as f64]);
                let low = |a: usize| s.iter().map(|p| p[a]).fold(f64::MAX, f64::min);
                let high = |a: usize| s.iter().map(|p| p[a]).fold(f64::MIN, f64::max);
                if high(1) < y0 as f64 || low(1) >= y1 as f64 || high(0) < 0.0 || low(0) >= w as f64 {
                    continue;
                }
                let area = (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[2][0] - s[0][0]) * (s[1][1] - s[0][1]);
                if area == 0.0 || (area > 0.0 && !both) {
                    continue;
                }
                for y in (low(1).max(y0 as f64) as usize)..=(high(1) as usize).min(y1 - 1) {
                    for x in (low(0).max(0.0) as usize)..=(high(0) as usize).min(w - 1) {
                        let q = [x as f64 + 0.5, y as f64 + 0.5];
                        let e = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])) / area;
                        let l = [e(s[1], s[2]), e(s[2], s[0]), e(s[0], s[1])];
                        if l.iter().any(|l| *l < 0.0) {
                            continue;
                        }
                        let k: [f64; 3] = std::array::from_fn(|i| if c.flat { l[i] } else { l[i] / v[i][2] });
                        let sum = k[0] + k[1] + k[2];
                        let z = if c.flat { l[0] * v[0][2] + l[1] * v[1][2] + l[2] * v[2][2] } else { 1.0 / sum };
                        let slot = &mut out[(y - y0) * w + x];
                        if slot.is_none_or(|(d, ..)| z < d) {
                            *slot = Some((z, mi as u32, ti as u32, k.map(|k| k / sum)));
                        }
                    }
                }
            }
        }
        out
    })
    .concat()
}

struct Place {
    up: V,
    east: V,
    north: V,
    r: f64,
}
impl Place {
    fn at(&self, p: V) -> V {
        add(scale(self.up, self.r + p[2]), add(scale(self.east, p[0]), scale(self.north, p[1])))
    }
}

fn select(t: &Terrain, eye: V, last: u8, out: &mut Vec<PatchKey>, key: PatchKey) {
    let r = t.planet().radius_m;
    let side = PatchKey::side(key.level) * r;
    let d = length(sub(scale(key.centre(), length(eye).min(r)), eye));
    if key.level > 3 && d > 25_000.0 + side {
        return;
    }
    let near = d < 1.7 * side || (d < 2_000.0 + side && t.meets_opening(key));
    if key.level < last && (key.level < 3 || near) {
        key.children().into_iter().for_each(|c| select(t, eye, last, out, c));
    } else {
        out.push(key);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|s| s.as_str());
    let number = |name: &str, or: f64| text(name).map_or(or, |s| s.parse().unwrap());
    let numbers = |s: &str| -> Vec<f64> { s.split(',').map(|x| x.parse().unwrap()).collect() };
    let bare = Terrain::new(recipe::by_name(text("--planet").unwrap_or("Mun")).expect("a planet"), vec![]);
    let up = bare.volumes()[0].opening;
    let east = if up[2] > 0.999_999 { [1.0, 0.0, 0.0] } else { normalize([-up[1], up[0], 0.0]) };
    let r = bare.planet().radius_m;
    let place = Place { up, east, north: cross(up, east), r: r + bare.height(normalize(add(up, scale(east, (bare.volumes()[0].opening_m + 12.0) / r)))) };
    let what = args.first().map_or("", |s| s.as_str());
    if what == "bench" {
        return bench(&bare);
    }
    let edits = [("--crater", 1), ("--mound", 2)].into_iter().filter_map(|(name, id)| {
        let c = numbers(text(name)?);
        let shape = if id == 1 { EditShape::Crater { radius_m: c[2], depth_m: c[3] } } else { EditShape::Mound { radius_m: c[2], height_m: c[3] } };
        Some(Edit { id, dir: normalize(place.at([c[0], c[1], 0.0])), shape })
    });
    let t = Terrain::new(bare.planet().clone(), edits.collect());

    let (at, to, fov, last) = match what {
        "above" => ([-95.0, -120.0, 110.0], [0.0, 0.0, -20.0], 60.0, 13),
        "afar" => ([-700.0, -900.0, 420.0], [0.0, 0.0, 0.0], 40.0, 13),
        "pit" => ([-700.0, -900.0, 420.0], [0.0, 0.0, 0.0], 40.0, 12),
        "rim" => ([-47.0, 8.0, 9.0], [6.0, -4.0, -46.0], 88.0, 13),
        "floor" => ([52.0, 4.0, -61.0], [2.0, 0.0, -28.0], 85.0, 13),
        "tube" => ([125.0, 14.0, -58.0], [0.0, 0.0, -52.0], 70.0, 13),
        _ if text("--at").is_some() => ([0.0; 3], [0.0; 3], 70.0, t.planet().max_level),
        _ => panic!("above, afar, pit, rim, floor, tube or bench"),
    };
    let given = |name: &str, or: V| text(name).map_or(or, |s| { let n = numbers(s); [n[0], n[1], n[2]] });
    let (at, to) = (given("--at", at), given("--to", to));
    let (w, h) = (number("--width", 1280.0) as usize, number("--height", 720.0) as usize);
    let tall = (number("--fov", fov).to_radians() * 0.5).tan();
    let camera = Camera::new(place.at(at), place.at(to), up, tall, tall * w as f64 / h as f64, false);
    let (high, from) = (number("--sun-up", 52.0).to_radians(), number("--sun-from", 215.0).to_radians());
    let sun = normalize(add(scale(up, high.sin()), add(scale(place.north, high.cos() * from.cos()), scale(east, high.cos() * from.sin()))));

    let mut keys = Vec::new();
    (0..6).for_each(|f| select(&t, camera.at, number("--level", last as f64) as u8, &mut keys, PatchKey::root(f)));
    let mut meshes = parallel(&keys, |k| t.patch(*k));
    if last == t.planet().max_level {
        meshes.push(t.volume_mesh(0));
    }
    let cave = meshes.len() - 1;
    println!("{} patches, {} triangles in all, {} of them the cave's", keys.len(), meshes.iter().map(|m| m.triangles.len()).sum::<usize>(), meshes[cave].triangles.len());

    // The sun's own view: everything it does not see is in shadow.
    const S: usize = 2800;
    let shade = |half: f64, middle: V| {
        let c = Camera::new(add(middle, scale(sun, 3_000.0)), middle, place.north, half, half, true);
        let seen: Vec<f64> = raster(&meshes, &c, S, S, true).into_iter().map(|p| p.map_or(f64::MAX, |p| p.0)).collect();
        (c, seen, half)
    };
    let maps = [shade(260.0, place.at([0.0, 0.0, -20.0])), shade(2_500.0, place.at([0.0, 0.0, 0.0]))];
    let lit = |p: V| {
        for (c, seen, half) in &maps {
            let v = c.see(p);
            let [x, y] = c.screen(v);
            if (0.001..0.999).contains(&x) && (0.001..0.999).contains(&y) {
                return seen[(y * S as f64) as usize * S + (x * S as f64) as usize] > v[2] - 0.8 - half / S as f64 * 4.0;
            }
        }
        true
    };
    // Where the sun lands in the pit is the lamp that lights the rest of it.
    let lamp = (0..2_000).map(|i| place.at([80.0 * (unit(1, i) - 0.5), 80.0 * (unit(2, i) - 0.5), -60.0 + 50.0 * unit(3, i)])).filter(|p| lit(*p)).fold(([0.0; 3], 0.0), |(s, n), p| (add(s, p), n + 1.0));
    let lamp = if lamp.1 > 0.0 { scale(lamp.0, 1.0 / lamp.1) } else { place.at([0.0, 0.0, -50.0]) };
    let palette = t.planet().palette.map(|p| p.map(|v| v as f64));
    let pixels: Vec<V> = {
        let seen = raster(&meshes, &camera, w, h, false);
        parallel(&seen, |p| {
            let Some((_, mi, ti, l)) = p else { return [0.002; 3] };
            let m = &meshes[*mi as usize];
            let tri = m.triangles[*ti as usize];
            let mix = |f: &dyn Fn(usize) -> f64| (0..3).map(|i| l[i] * f(tri[i] as usize)).sum::<f64>();
            let n = normalize(std::array::from_fn(|a| mix(&|i| m.normals[i][a] as f64)));
            let p = add(m.centre, std::array::from_fn(|a| mix(&|i| m.positions[i][a] as f64)));
            let above = normalize(p);
            let mut colour = [0.0; 3];
            for (k, c) in palette.iter().enumerate() {
                colour = add(colour, scale(*c, mix(&|i| m.material[i][k] as f64)));
            }
            let steep = smoothstep(0.86, 0.68, dot(n, above));
            colour = add(scale(colour, 1.0 - steep), scale(palette[ROCK], steep));
            // Grain, for scale: half a metre, and five.
            let g = |s: f64| unit(hash(3, (p[0] / s).floor() as i64, (p[1] / s).floor() as i64, (p[2] / s).floor() as i64), 0) - 0.5;
            colour = scale(colour, 1.0 + 0.10 * g(0.5) + 0.05 * g(5.0));
            let direct = if lit(add(p, scale(n, 0.3))) { dot(n, sun).max(0.0) * 1.9 } else { 0.0 };
            let ambient = if *mi as usize == cave && meshes.len() > keys.len() {
                let to = sub(lamp, p);
                let d = length(to);
                0.02 + 0.5 * (0.35 + 0.65 * (dot(n, to) / d.max(1.0)).max(0.0)) / (1.0 + (d / 28.0).powi(2))
            } else {
                0.05
            };
            let ambient = if m.glow.is_empty() { ambient } else { 0.012 };
            let to_eye = sub(camera.at, p);
            let lamp = number("--lamp", 0.0) * (dot(n, to_eye) / length(to_eye)).max(0.0) / (1.0 + dot(to_eye, to_eye) / 900.0);
            let mut out = scale(colour, direct + ambient + lamp);
            if !m.glow.is_empty() {
                let (hot, light) = (mix(&|i| m.glow[i][0] as f64), mix(&|i| m.glow[i][1] as f64));
                out = add(out, scale([colour[0] * 1.0, colour[1] * 0.36, colour[2] * 0.12], 0.9 * light));
                let h = (hot * 1.15 - 0.25).clamp(0.0, 1.0);
                out = add(out, [1.3 * h * h, 0.36 * h * h * h, 0.05 * h.powi(5)]);
            }
            out
        })
    };
    let glare = number("--exposure", if matches!(what, "floor" | "tube") { 2.6 } else { 1.3 });
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.map(|c| ((1.0 - (-c * glare).exp()).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8)).collect();
    let path = text("-o").expect("-o");
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&bytes).unwrap();
    println!("{path}");
}

/// The least of `n` runs, ms.
fn least(n: usize, mut f: impl FnMut()) -> f64 {
    (0..n).map(|_| { let s = Instant::now(); f(); s.elapsed().as_secs_f64() * 1e3 }).fold(f64::MAX, f64::min)
}

fn bench(bare: &Terrain) {
    let t = bare;
    let m = t.volume_mesh(0);
    println!("the cave: {} vertices, {} triangles ({} patches' worth), {:.0} ms on one thread", m.positions.len(), m.triangles.len(), m.triangles.len() / (2 * CELLS * CELLS), least(5, || { std::hint::black_box(t.volume_mesh(0)); }));
    let level = t.planet().max_level;
    let over = PatchKey::containing(t.volumes()[0].opening, level);
    let clear = PatchKey::containing(direction(5.5, 31.8), level);
    println!("a finest patch: {:.2} ms clear of the cave, {:.2} ms over its opening", least(20, || { std::hint::black_box(t.patch(clear)); }), least(20, || { std::hint::black_box(t.patch(over)); }));
    println!("terrain set up: {:.2} ms", least(5, || { std::hint::black_box(Terrain::new(t.planet().clone(), vec![])); }));

    let mound = Edit { id: 1, dir: t.volumes()[0].opening, shape: EditShape::Mound { radius_m: 80.0, height_m: 30.0 } };
    println!("an edit over the skylight: {:.1} ms to set up, the cave then {:.0} ms", least(5, || { std::hint::black_box(t.with_edit(mound)); }), least(3, || { std::hint::black_box(t.with_edit(mound).0.volume_mesh(0)); }));

    // Edits scattered over 10 km, on the Mun and on a planet whose ground
    // costs nothing: there a sample's time is the edits'.
    let nothing = Terrain::new(Planet { name: "Nothing", surface: |_, _, _| Surface { height_m: 0.0, material: [1.0; 8], zone: 0 }, ..t.planet().clone() }, vec![]);
    let middle = direction(-4.0, 44.25);
    let r = t.planet().radius_m;
    let near = |i: u64, size: f64| normalize(add(middle, std::array::from_fn(|a| (unit(hash(4, i as i64, 0, 0), a as u64) - 0.5) * size / r)));
    let places: Vec<V> = (0..4_000).map(|i| near(1_000_000 + i, 10_000.0)).collect();
    let key = |level: u8| PatchKey::containing(middle, level);
    for n in [0u64, 10, 1_000, 10_000] {
        let edits: Vec<Edit> = (0..n).map(|i| Edit { id: i, dir: near(i, 10_000.0), shape: EditShape::Crater { radius_m: 10.0 + 60.0 * unit(9, i), depth_m: 10.0 } }).collect();
        let met = places.iter().map(|p| edits.iter().filter(|e| length(sub(e.dir, *p)) * r < e.reach_m()).count()).sum::<usize>() as f64 / places.len() as f64;
        let of = |t: &Terrain| Terrain::new(t.planet().clone(), edits.clone());
        let sample = |t: &Terrain| least(15, || places.iter().for_each(|d| { std::hint::black_box(t.sample(*d, 0.0)); })) * 1e6 / places.len() as f64;
        let patch = |t: &Terrain, level: u8| least(8, || { std::hint::black_box(t.patch(key(level))); });
        let (e, m) = (of(&nothing), of(t));
        println!("{n} edits, {met:.2} at a place: {:.0} ns a sample beside the Mun's {:.0}; a patch, edits alone, level 13 {:.3} ms, 6 {:.2}, 3 {:.2}, 0 {:.2}; the Mun's {:.1}, {:.1}, {:.1}, {:.1}; one more edit {:.2} ms", sample(&e), sample(&m), patch(&e, 13), patch(&e, 6), patch(&e, 3), patch(&e, 0), patch(&m, 13), patch(&m, 6), patch(&m, 3), patch(&m, 0), least(8, || { std::hint::black_box(e.with_edit(Edit { id: n + 1, dir: middle, shape: EditShape::Crater { radius_m: 30.0, depth_m: 10.0 } })); }));
    }
}
