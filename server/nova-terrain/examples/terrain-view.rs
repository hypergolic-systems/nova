//! Pictures of a planet with no KSP, drawn from the same patches KSP is
//! given, and what they cost.
//!
//!   terrain-view look <planet> [--places 3] -o <directory>
//!     all one needs to judge a planet being made: the globe from four sides,
//!     its map and its zones, and each of its largest zones where it is most
//!     rugged, from near, from the middle and from far
//!   terrain-view globe <planet> [--lat --lon] -o out.png
//!   terrain-view view <planet> --lat --lon --alt [--heading --pitch --sun-lat --sun-lon --fov] -o out.png
//!     --grain lays on a stand-in for ground textures; --no-shadows
//!     lava glows; --cold draws only the ground it is on
//!   terrain-view map <planet> [--zones] -o out.png
//!   terrain-view find <planet>     (the most rugged places of each zone)
//!   terrain-view lava <planet> [--step]   (its streams, down the flow)
//!   terrain-view lava-bench <planet>
//!   terrain-view at <planet> --lat --lon [--count]   (along --heading, every --step m)
//!   terrain-view bench <planet> [--lat --lon]
//! --split and --rough change how finely the ground is split for a picture
//! or a bench.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use nova_terrain::math::{add, cross, direction, dot, length, lerp, noise, normalize, scale, smoothstep, sub, V};
use nova_terrain::{recipe, Molten, PatchKey, PatchMesh, Terrain, CELLS};

struct Args(Vec<String>);
impl Args {
    fn text(&self, name: &str) -> Option<&str> {
        self.0.iter().position(|a| a == name).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    fn number(&self, name: &str, or: f64) -> f64 {
        self.text(name).map_or(or, |s| s.parse().unwrap_or_else(|_| panic!("{name} wants a number, not {s}")))
    }
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().min(16))
}
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    parallel_on(workers(), items, f)
}
fn parallel_on<T: Sync, R: Send>(workers: usize, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break mine };
                        mine.push((i, f(item)));
                    }
                })
            })
            .collect();
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

struct Camera {
    at: V,
    right: V,
    up: V,
    forward: V,
    /// Half the height and width of the view at distance 1.
    tall: f64,
    wide: f64,
}

/// How many sides away a patch must be to be drawn whole: 1.7 is the rule
/// the client draws by, and `--split` tries another.
fn near() -> f64 {
    static NEAR: std::sync::LazyLock<f64> = std::sync::LazyLock::new(|| Args(std::env::args().collect()).number("--split", 1.7));
    *NEAR
}

/// With `--rough`, how many sides away a patch must be to be drawn whole if
/// what it leaves out would be seen.
fn rough() -> f64 {
    static ROUGH: std::sync::LazyLock<f64> = std::sync::LazyLock::new(|| Args(std::env::args().collect()).number("--rough", 0.0));
    *ROUGH
}

/// Split until a patch's side is under a share of its distance.
fn select(t: &Terrain, eye: V, camera: Option<&Camera>, out: &mut Vec<PatchKey>, key: PatchKey) {
    let r = t.planet().radius_m;
    let side = PatchKey::side(key.level) * r;
    let ground = t.sample(key.centre(), side / CELLS as f64);
    let middle = scale(key.centre(), r + ground.height_m);
    let d = length(sub(middle, eye));
    let most = t.planet().max_relief_m;
    let bound = side * 0.75 + if key.level < 8 { most.max(side * 0.5) } else { side * 0.5 };
    // Beyond the horizon.
    let lowest = r - most;
    let (e, m) = (length(eye), r + most);
    let horizon = (e * e - lowest * lowest).max(0.0).sqrt() + (m * m - lowest * lowest).sqrt();
    if d - bound > horizon {
        return;
    }
    if let Some(c) = camera {
        let v = sub(middle, eye);
        let (x, y, z) = (dot(v, c.right), dot(v, c.up), dot(v, c.forward));
        let (kx, ky) = ((1.0 + c.wide * c.wide).sqrt(), (1.0 + c.tall * c.tall).sqrt());
        if z < -bound || x.abs() > z * c.wide + bound * kx || y.abs() > z * c.tall + bound * ky {
            return;
        }
    }
    // As the client's PatchTree.CurvedOf.
    let curved = (t.planet().max_level - 6).min(7);
    if key.level < t.planet().max_level && (key.level < 3 || d < near() * side + if key.level < curved { side * 0.5 } else { 0.0 } || key.level >= curved && d < rough() * side && ground.omitted_m > 0.012 * d) {
        for c in key.children() {
            select(t, eye, camera, out, c);
        }
    } else {
        out.push(key);
    }
}

fn ground_colour(t: &Terrain, material: &[f32; 8], normal: V, up: V) -> V {
    t.planet().colour(material, dot(normal, up)).map(|c| c as f64)
}

fn save(path: &str, w: usize, h: usize, pixels: &[V]) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8)).collect();
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&bytes).unwrap();
    println!("{path}");
}

/// How much sun reaches each vertex past the ground between, 0 to 1.
fn sunlit(t: &Terrain, key: PatchKey, m: &PatchMesh, sun: V) -> Vec<f64> {
    let r = t.planet().radius_m;
    let spacing = t.spacing(key.level);
    m.positions
        .iter()
        .map(|p| {
            let from = add(m.centre, p.map(|x| x as f64));
            let (mut open, mut d) = (1.0f64, spacing * 2.0);
            while d < 60_000.0 && open > 0.0 {
                let at = add(from, scale(sun, d));
                let up = length(at);
                if up - r > t.planet().max_relief_m {
                    break;
                }
                let over = up - r - t.sample(scale(at, 1.0 / up), spacing.max(d * 0.04)).height_m;
                // The sun is not a point.
                open = open.min(smoothstep(-0.03, 0.03, over / d));
                d *= 1.45;
            }
            open
        })
        .collect()
}
/// Stands in for the ground textures KSP will lay on: mottling from half a
/// metre up. No part of the generator.
fn grain(p: V, far: f64) -> f64 {
    let mut out = 1.0;
    for (i, l) in [0.45, 1.7, 6.0, 23.0].into_iter().enumerate() {
        out += 0.22 * noise(77 + i as u64, scale(p, 1.0 / l)) * smoothstep(l * 420.0, l * 140.0, far);
    }
    out
}

/// A stand-in for the look of lava KSP will have: what it gives off, and how
/// much of the ground it hides. `edge` is in metres, `far` to the eye.
fn glow(l: &Molten, edge: f64, far: f64) -> (V, f64) {
    let pixel = far * 0.0012;
    let there = smoothstep(-pixel, pixel, edge) * l.share;
    // Plates of crust carried along, drawn out as they go.
    let plates = |k: f64, seed: u64| noise(seed, [l.along_m / (8.0 * k), l.across_m / (3.2 * k), 0.5]);
    let crack = 1.0 - (2.2 * (plates(1.0, 91) + 0.5 * plates(0.4, 92))).abs().min(1.0);
    let fine = smoothstep(500.0, 60.0, far);
    let bare = ((1.0 - l.crust) * lerp(0.8, 0.5 + 0.7 * plates(2.3, 93), fine) + 0.75 * crack * crack * fine * (1.0 - 0.6 * l.crust)).clamp(0.02, 1.0);
    let melt = [2.6 * bare, 0.95 * bare * bare, 0.22 * bare * bare * bare];
    (scale(melt, there), there)
}

fn picture(t: &Terrain, c: &Camera, sun: V, w: usize, h: usize, a: &Args) -> Vec<V> {
    // Twice as fine, then averaged.
    let big = draw(t, c, sun, w * 2, h * 2, a);
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w * 2, i / w * 2);
            let v = scale([(0, 0), (1, 0), (0, 1), (1, 1)].iter().fold([0.0; 3], |s, (dx, dy)| add(s, big[(y + dy) * w * 2 + x + dx].map(|c| c.min(4.0)))), 0.25);
            // Lava is brighter than a picture can be: it rolls off, as on film.
            v.map(|c| if c < 0.9 { c } else { 0.9 + 0.1 * (1.0 - (-(c - 0.9) / 0.1).exp()) })
        })
        .collect()
}

fn draw(t: &Terrain, c: &Camera, sun: V, w: usize, h: usize, a: &Args) -> Vec<V> {
    let textured = a.0.iter().any(|x| x == "--grain");
    let started = Instant::now();
    let mut keys = Vec::new();
    for f in 0..6 {
        select(t, c.at, Some(c), &mut keys, PatchKey::root(f));
    }
    let meshes: Vec<PatchMesh> = parallel(&keys, |k| t.patch(*k));
    eprintln!("{} patches, {} triangles, {:.2} s", keys.len(), keys.len() * CELLS * CELLS * 2, started.elapsed().as_secs_f64());
    let shade: Vec<Vec<f64>> = {
        let both: Vec<(PatchKey, &PatchMesh)> = keys.iter().copied().zip(&meshes).collect();
        if a.0.iter().any(|x| x == "--no-shadows") { meshes.iter().map(|m| vec![1.0; m.positions.len()]).collect() } else { parallel(&both, |(k, m)| sunlit(t, *k, m, sun)) }
    };
    let lava: Vec<Option<Vec<Option<Molten>>>> = {
        let cold = t.lava().is_none() || a.0.iter().any(|x| x == "--cold");
        let both: Vec<(PatchKey, &PatchMesh)> = keys.iter().copied().zip(&meshes).collect();
        parallel(&both, |(k, m)| {
            let of = |p: &[f32; 3]| t.lava()?.at(normalize(add(m.centre, p.map(|x| x as f64))), t.spacing(k.level));
            let all: Vec<Option<Molten>> = if cold { Vec::new() } else { m.positions.iter().map(of).collect() };
            all.iter().flatten().any(|l| l.edge_m > 0.0).then_some(all)
        })
    };
    // A curtain hung from each patch's rim hides the cracks between levels,
    // as the client's does.
    let rim: Vec<[u32; 2]> = {
        let n = CELLS as u32 + 1;
        (0..n - 1).flat_map(|i| [[i, i + 1], [(n - 1) * n + i + 1, (n - 1) * n + i], [(i + 1) * n, i * n], [i * n + n - 1, (i + 1) * n + n - 1]]).collect()
    };
    let planet = t.planet();
    let (air, haze) = planet.air.map_or((0.0, [0.0; 3]), |a| (a.much, a.colour));
    let height = length(c.at) - planet.radius_m;
    // In bands, each with all the meshes.
    const BANDS: usize = 16;
    let bands: Vec<usize> = (0..BANDS).collect();
    let rows = |b: usize| (b * h / BANDS, (b + 1) * h / BANDS);
    parallel(&bands, |&b| {
        let (y0, y1) = rows(b);
        let mut depth = vec![f64::MAX; w * (y1 - y0)];
        let mut out = vec![[0.0; 3]; w * (y1 - y0)];
        for (((m, lit), key), lava) in meshes.iter().zip(&shade).zip(&keys).zip(&lava) {
            let base = sub(m.centre, c.at);
            let mut seen: Vec<V> = m
                .positions
                .iter()
                .map(|p| {
                    let v = add(base, p.map(|x| x as f64));
                    [dot(v, c.right), dot(v, c.up), dot(v, c.forward)]
                })
                .collect();
            let near = 0.2;
            let screen = |v: V| [(v[0] / v[2] / c.wide + 1.0) * 0.5 * w as f64, (1.0 - v[1] / v[2] / c.tall) * 0.5 * h as f64];
            let count = seen.len() as u32;
            let down = scale(normalize(m.centre), -t.spacing(key.level) * 1.5);
            let down = [dot(down, c.right), dot(down, c.up), dot(down, c.forward)];
            for i in 0..seen.len() {
                seen.push(add(seen[i], down));
            }
            let curtain = rim.iter().flat_map(|[a, b]| [[*a, *b, a + count], [*b, b + count, a + count], [*b, *a, a + count], [b + count, *b, a + count]]);
            for tri in m.triangles.iter().copied().chain(curtain) {
                let v = tri.map(|i| seen[i as usize]);
                if v.iter().any(|v| v[2] < near) {
                    continue;
                }
                let s = v.map(screen);
                let top = s.iter().map(|p| p[1]).fold(f64::MAX, f64::min).max(y0 as f64);
                let bottom = s.iter().map(|p| p[1]).fold(f64::MIN, f64::max).min(y1 as f64);
                if top >= bottom {
                    continue;
                }
                let area = (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[2][0] - s[0][0]) * (s[1][1] - s[0][1]);
                if area >= 0.0 {
                    continue; // Facing away.
                }
                let left = s.iter().map(|p| p[0]).fold(f64::MAX, f64::min).max(0.0) as usize;
                let right = (s.iter().map(|p| p[0]).fold(f64::MIN, f64::max).min(w as f64)).max(0.0) as usize;
                for y in top as usize..=(bottom as usize).min(y1 - 1) {
                    for x in left..=right.min(w - 1) {
                        let q = [x as f64 + 0.5, y as f64 + 0.5];
                        let e = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
                        let (l0, l1, l2) = (e(s[1], s[2]) / area, e(s[2], s[0]) / area, e(s[0], s[1]) / area);
                        if l0 < 0.0 || l1 < 0.0 || l2 < 0.0 {
                            continue;
                        }
                        let (k0, k1, k2) = (l0 / v[0][2], l1 / v[1][2], l2 / v[2][2]);
                        let z = 1.0 / (k0 + k1 + k2);
                        let i = (y - y0) * w + x;
                        if z >= depth[i] {
                            continue;
                        }
                        depth[i] = z;
                        let mix = |f: &dyn Fn(usize) -> f64| z * (k0 * f((tri[0] % count) as usize) + k1 * f((tri[1] % count) as usize) + k2 * f((tri[2] % count) as usize));
                        let n = normalize(std::array::from_fn(|a| mix(&|i| m.normals[i][a] as f64)));
                        let mat: [f32; 8] = std::array::from_fn(|a| mix(&|i| m.material[i][a] as f64) as f32);
                        let up = normalize(m.centre);
                        // The planet's own shadow is in `lit`: a small, uneven body has
                        // ground in the sun beyond where a ball has none.
                        let light = dot(n, sun).max(0.0) * mix(&|i| lit[i]);
                        let rough = if textured {
                            let f = add(c.forward, add(scale(c.right, (q[0] / w as f64 * 2.0 - 1.0) * c.wide), scale(c.up, (1.0 - q[1] / h as f64 * 2.0) * c.tall)));
                            grain(add(c.at, scale(f, z)), z)
                        } else {
                            1.0
                        };
                        // The sky lights what faces it. As in KSP, which works in
                        // gamma space, light falls on the colour as it is seen.
                        let light = rough * (light + (0.06 + 0.18 * air * smoothstep(-0.1, 0.2, dot(up, sun))) * (0.5 + 0.5 * dot(n, up)));
                        out[i] = ground_colour(t, &mat, n, up).map(|c| (c.max(0.0).powf(1.0 / 2.2) * light).powf(2.2));
                        let hot: Option<[Molten; 3]> = lava.as_ref().and_then(|l| Some([l[(tri[0] % count) as usize]?, l[(tri[1] % count) as usize]?, l[(tri[2] % count) as usize]?]));
                        if let Some(hot) = hot {
                            let w = [k0 * z, k1 * z, k2 * z];
                            let of = |f: &dyn Fn(&Molten) -> f64| (0..3).map(|i| w[i] * f(&hot[i])).sum::<f64>();
                            let l = Molten { share: of(&|l| l.share), crust: of(&|l| l.crust), along_m: of(&|l| l.along_m), across_m: of(&|l| l.across_m), speed_m_s: of(&|l| l.speed_m_s), ..hot[0] };
                            let (light, hides) = glow(&l, of(&|l| l.edge_m), z);
                            out[i] = add(scale(out[i], 1.0 - hides), light);
                        }
                    }
                }
            }
        }
        for y in y0..y1 {
            for x in 0..w {
                let ray = normalize(add(c.forward, add(scale(c.right, ((x as f64 + 0.5) / w as f64 * 2.0 - 1.0) * c.wide), scale(c.up, (1.0 - (y as f64 + 0.5) / h as f64 * 2.0) * c.tall))));
                let i = (y - y0) * w + x;
                let mut far = depth[i] / dot(ray, c.forward);
                let b = dot(c.at, ray);
                let meet = |r: f64| {
                    let k = b * b - (dot(c.at, c.at) - r * r);
                    (k > 0.0).then(|| -b - k.sqrt()).filter(|d| *d > 0.0)
                };
                if let Some(sea) = &planet.sea {
                    if let Some(d) = meet(planet.radius_m).filter(|d| *d < far) {
                        let n = normalize(add(c.at, scale(ray, d)));
                        let clear = (-(far - d) / 14.0).exp();
                        let shine = dot(normalize(sub(sun, ray)), n).max(0.0).powf(90.0);
                        let water = scale(scale(sea.deep.map(|c| c as f64), 0.5), 2.2 * dot(n, sun).max(0.0) + 0.15);
                        out[i] = add(add(scale(water, 1.0 - clear), scale(out[i], clear * 0.6)), scale([1.0, 0.95, 0.85], 0.5 * shine));
                        far = d;
                    }
                }
                if air > 0.0 {
                    // Haze by the length of air looked through.
                    let level = (-height.max(0.0) / 9_000.0).exp();
                    let through = if far > 1e9 { if b < 0.0 || height < 70_000.0 { 90_000.0 * level } else { 0.0 } } else { far.min(400_000.0) * level };
                    let k = 1.0 - (-through * air / 70_000.0).exp();
                    // Deeper overhead.
                    let haze: V = if far > 1e9 { let z = smoothstep(0.0, 0.7, dot(ray, normalize(c.at))); std::array::from_fn(|i| haze[i] * (1.15 - z * [0.75, 0.62, 0.35][if planet.sea.is_some() { i } else { 2 }])) } else { haze };
                    out[i] = add(scale(out[i], 1.0 - k), scale(haze, k * (dot(normalize(c.at), sun).max(0.0) * 0.9 + 0.05)));
                }
            }
        }
        out
    })
    .concat()
}

fn sun_of(a: &Args, lat: f64, lon: f64) -> V {
    normalize(direction(a.number("--sun-lat", (lat + 12.0).min(80.0)), a.number("--sun-lon", lon - 55.0)))
}

fn view(t: &Terrain, a: &Args) {
    let (lat, lon, alt) = (a.number("--lat", 0.0), a.number("--lon", 0.0), a.number("--alt", 1_000.0));
    let (w, h) = (a.number("--width", 1280.0) as usize, a.number("--height", 720.0) as usize);
    let up = direction(lat, lon);
    let ground = t.height(up).max(if t.planet().sea.is_some() { 0.0 } else { f64::MIN });
    let at = scale(up, t.planet().radius_m + ground + alt);
    let east = normalize([-up[1], up[0], 0.0]);
    let north = cross(up, east);
    let (hd, pt) = (a.number("--heading", 0.0).to_radians(), a.number("--pitch", -12.0).to_radians());
    let level = add(scale(north, hd.cos()), scale(east, hd.sin()));
    let forward = normalize(add(scale(level, pt.cos()), scale(up, pt.sin())));
    let right = normalize(cross(forward, up));
    let tall = (a.number("--fov", 55.0).to_radians() / 2.0).tan();
    let c = Camera { at, right, up: cross(right, forward), forward, tall, wide: tall * w as f64 / h as f64 };
    let z = t.sample(up, 0.0);
    eprintln!("ground {:.0} m, {}", z.height_m, t.planet().zones[z.zone as usize]);
    save(a.text("-o").expect("-o"), w, h, &picture(t, &c, sun_of(a, lat, lon), w, h, a));
}

fn globe(t: &Terrain, a: &Args) {
    let (lat, lon) = (a.number("--lat", 0.0), a.number("--lon", 0.0));
    let n = a.number("--width", 1000.0) as usize;
    let up = direction(lat, lon);
    let east = normalize([-up[1], up[0], 0.0]);
    // Room round it for the highest ground of a small, uneven body.
    let out = 0.175 * (1.0 + t.planet().max_relief_m / t.planet().radius_m);
    let c = Camera { at: scale(up, t.planet().radius_m * 6.0), right: east, up: cross(up, east), forward: scale(up, -1.0), tall: out, wide: out };
    save(a.text("-o").expect("-o"), n, n, &picture(t, &c, sun_of(a, lat, lon + 20.0), n, n, a));
}

/// The whole planet flat: shaded colour, or its zones.
fn map(t: &Terrain, a: &Args) {
    let w = a.number("--width", 1600.0) as usize;
    let h = w / 2;
    let zones = a.0.iter().any(|x| x == "--zones");
    let rows: Vec<usize> = (0..h).collect();
    let r = t.planet().radius_m;
    let spacing = std::f64::consts::PI * r / h as f64;
    let pixels = parallel(&rows, |&y| {
        (0..w)
            .map(|x| {
                let lat = 90.0 - (y as f64 + 0.5) / h as f64 * 180.0;
                let d = direction(lat, (x as f64 + 0.5) / w as f64 * 360.0 - 180.0);
                let s = t.sample(d, spacing);
                if zones {
                    let k = s.zone as f64 * 0.618;
                    return std::array::from_fn(|i| 0.5 + 0.45 * ((k + i as f64 / 3.0) * std::f64::consts::TAU).cos());
                }
                let east = normalize([-d[1], d[0], 0.0]);
                let north = cross(d, east);
                let at = |v: V| t.sample(normalize(add(d, scale(v, spacing / r))), spacing).height_m;
                let slope = ((at(east) - s.height_m) - (at(north) - s.height_m)) / spacing;
                if let Some(sea) = t.planet().sea.as_ref().filter(|_| s.height_m < 0.0) {
                    let deep = smoothstep(0.0, -600.0, s.height_m);
                    return std::array::from_fn(|i| lerp(sea.shallows[i] as f64, sea.deep[i] as f64, deep));
                }
                scale(ground_colour(t, &s.material, d, d), (1.35 + 4.0 / (1.0 + 6.0 * t.planet().max_relief_m / r) * slope).clamp(0.25, 3.0))
            })
            .collect::<Vec<V>>()
    })
    .concat();
    save(a.text("-o").expect("-o"), w, h, &pixels);
}

struct Place {
    zone: usize,
    relief_m: f64,
    lat: f64,
    lon: f64,
    height_m: f64,
}
/// Places all over, each zone's most rugged first.
fn rugged(t: &Terrain) -> Vec<Vec<Place>> {
    let ids: Vec<usize> = (0..12_000).collect();
    let r = t.planet().radius_m;
    let found = parallel(&ids, |&i| {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / ids.len() as f64;
        let a = 2.399_963 * i as f64;
        let k = (1.0 - z * z).sqrt();
        let d = [k * a.cos(), k * a.sin(), z];
        let s = t.sample(d, 100.0);
        let east = normalize([-d[1], d[0], 0.0]);
        let north = cross(d, east);
        let around: Vec<f64> = (0..8).map(|j| (j as f64 * std::f64::consts::FRAC_PI_4).sin_cos()).map(|(y, x)| t.sample(normalize(add(d, scale(add(scale(east, x), scale(north, y)), 1_500.0 / r))), 100.0).height_m).collect();
        let relief = around.iter().fold(f64::MIN, |a, b| a.max(*b)) - around.iter().fold(f64::MAX, |a, b| a.min(*b));
        Place { zone: s.zone as usize, relief_m: relief, lat: z.asin().to_degrees(), lon: a.sin().atan2(a.cos()).to_degrees(), height_m: s.height_m }
    });
    let mut zones: Vec<Vec<Place>> = t.planet().zones.iter().map(|_| Vec::new()).collect();
    for f in found {
        zones[f.zone].push(f);
    }
    zones.iter_mut().for_each(|z| z.sort_by(|a, b| b.relief_m.total_cmp(&a.relief_m)));
    zones
}

/// The most rugged places of each zone.
fn find(t: &Terrain) {
    let zones = rugged(t);
    let all: usize = zones.iter().map(Vec::len).sum();
    for (here, name) in zones.iter().zip(t.planet().zones) {
        println!("{name}: {:.1} % of the planet", here.len() as f64 / all as f64 * 100.0);
        for f in here.iter().take(3) {
            println!("   --lat {:.3} --lon {:.3}   {:.0} m up, {:.0} m of relief within 1.5 km", f.lat, f.lon, f.height_m, f.relief_m);
        }
    }
}

/// What a planet being made looks like, all into one directory.
fn look(t: &Terrain, a: &Args) {
    let to = a.text("-o").expect("-o, a directory");
    std::fs::create_dir_all(to).unwrap();
    let args = |said: &str, file: &str| {
        // A name in `file` may hold no space.
        let mut all: Vec<String> = said.split_whitespace().map(String::from).collect();
        all.extend(["-o".into(), format!("{to}/{}", file.replace(' ', "-").to_lowercase())]);
        Args(all)
    };
    for (lat, lon) in [(0, 0), (0, 120), (0, -120), (75, 0)] {
        globe(t, &args(&format!("--width 700 --lat {lat} --lon {lon}"), &format!("globe-{lat}-{lon}.png")));
    }
    map(t, &args("--width 1400", "map.png"));
    map(t, &args("--width 1400 --zones", "zones.png"));
    let sea = t.planet().sea.is_some();
    let mut zones = rugged(t);
    zones.iter_mut().for_each(|z| z.retain(|p| !sea || p.height_m > 0.0));
    zones.sort_by_key(|z| std::cmp::Reverse(z.len()));
    let far = 12_000f64.min(t.planet().radius_m * 0.15);
    for p in zones.iter().take(a.number("--places", 3.0) as usize).filter_map(|z| z.first()) {
        for (name, alt, pitch) in [("near", 2.5, -8.0), ("middle", 250.0, -14.0), ("far", far, -28.0)] {
            let said = format!("--width 960 --height 540 --lat {} --lon {} --alt {alt} --pitch {pitch}", p.lat, p.lon);
            let grain = if name == "near" { " --grain" } else { "" };
            println!("{}: {said}{grain}", t.planet().zones[p.zone]);
            view(t, &args(&(said + grain), &format!("{}-{name}.png", t.planet().zones[p.zone])));
        }
    }
}

fn bench(t: &Terrain, a: &Args) {
    let p = t.planet();
    let keys = |level: u8, n: usize| -> Vec<PatchKey> {
        (0..n)
            .map(|i| {
                let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
                let a = 2.399_963 * i as f64;
                let s = (1.0 - z * z).sqrt();
                PatchKey::containing([s * a.cos(), s * a.sin(), z], level)
            })
            .collect()
    };
    // A yardstick: how fast this machine is just now.
    let s = Instant::now();
    let n: f64 = (0..2_000_000).map(|i| noise(1, [i as f64 * 0.37, i as f64 * 0.11, 0.5])).sum();
    std::hint::black_box(n);
    println!("noise takes {:.1} ns", s.elapsed().as_secs_f64() * 1e9 / 2e6);
    println!("{}: one thread, milliseconds a patch (mean, worst)", p.name);
    let mut worst_mean = 0f64;
    for level in (0..=p.max_level).step_by(2).chain([p.max_level]) {
        let mut times: Vec<f64> = keys(level, 60)
            .into_iter()
            .map(|k| {
                // The best of three: others use this machine too.
                let once = || {
                    let s = Instant::now();
                    std::hint::black_box(t.patch(k));
                    s.elapsed().as_secs_f64() * 1e3
                };
                once().min(once()).min(once())
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        worst_mean = worst_mean.max(mean);
        println!("  level {level:2} ({:9.1} m): {mean:6.2} {:6.2}", t.spacing(level), times[times.len() - 1]);
    }
    let selected = |eye: V| -> HashSet<PatchKey> {
        let mut out = Vec::new();
        for f in 0..6 {
            select(t, eye, None, &mut out, PatchKey::root(f));
        }
        out.into_iter().collect()
    };
    // New patches a second, from positions a tenth of a second apart.
    let demand = |name: &str, path: &dyn Fn(f64) -> V, seconds: f64| {
        // All round the eye, not only what is in view.
        let first: Vec<PatchKey> = selected(path(0.0)).into_iter().collect();
        let s = Instant::now();
        std::hint::black_box(parallel_on(4, &first, |k| t.patch(*k)));
        let first_s = s.elapsed().as_secs_f64();
        let mut had: HashMap<PatchKey, ()> = selected(path(0.0)).into_iter().map(|k| (k, ())).collect();
        let (start, mut new, mut peak, mut second, mut most) = (had.len(), 0, 0, 0, had.len());
        let steps = (seconds * 10.0) as usize;
        for i in 1..=steps {
            let now = selected(path(i as f64 * 0.1));
            let n = now.iter().filter(|k| !had.contains_key(k)).count();
            most = most.max(now.len());
            new += n;
            second += n;
            had.extend(now.into_iter().map(|k| (k, ())));
            if i % 10 == 0 {
                peak = peak.max(second);
                second = 0;
            }
        }
        println!("  {name}: {start} at first ({first_s:.2} s on 4 threads), at most {most} drawn, {:.0} new a second, {peak} in the worst; needs {:.1} threads in the worst", new as f64 / seconds, peak as f64 * worst_mean / 1e3);
    };
    let r = p.radius_m;
    // At the ground, m/s2, for the pace of an orbit.
    let mu = a.number("--gravity", if r > 500_000.0 { 9.81 } else { r / 100_000.0 }) * r * r;
    let place = |lat: f64, lon: f64, alt: f64| scale(direction(lat, lon), r + t.height(direction(lat, lon)).max(0.0) + alt);
    let (lat, lon) = (a.number("--lat", 10.0), a.number("--lon", 40.0));
    demand("falling at 200 m/s from 6 km", &|s| place(lat, lon, 6_000.0 - 200.0 * s), 29.0);
    demand("flying at 300 m/s, 500 m up", &|s| place(lat, lon + (300.0 * s / r).to_degrees(), 500.0), 20.0);
    for alt in [15_000.0, 75_000.0] {
        let v = (mu / (r + alt)).sqrt();
        demand(&format!("orbit at {:.0} km, {v:.0} m/s", alt / 1e3), &|s| scale(direction(5.0, 20.0 + (v * s / r).to_degrees()), r + alt), 20.0);
    }
}

/// What the lava costs: `made` is how long the terrain took, lava and all.
fn lava_bench(t: &Terrain, made: std::time::Duration) {
    let l = t.lava().expect("a planet with lava");
    let p = t.planet();
    println!("the route and all else a terrain is made with: {:.0} ms", made.as_secs_f64() * 1e3);
    // In turn, best of many: others use this machine too.
    let per = |n: usize, f: &dyn Fn(usize)| {
        let once = || {
            let s = Instant::now();
            (0..n).for_each(f);
            s.elapsed().as_secs_f64() * 1e6 / n as f64
        };
        (0..25).map(|_| once()).fold(f64::MAX, f64::min)
    };
    let on: Vec<V> = l.streams().iter().flat_map(|s| s.nodes.iter()).map(|n| l.direction([n.at[0] + 40.0, n.at[1] - 25.0])).collect();
    let far: Vec<V> = (0..400).map(|i| direction(-30.0 + 0.1 * i as f64, 7.0 + 0.3 * i as f64)).collect();
    for (name, places) in [("far from it", &far), ("on it", &on)] {
        let bare = |i: usize| {
            std::hint::black_box((p.surface)(p, places[i], &mut nova_terrain::math::Detail::new(t.spacing(p.max_level))));
        };
        let whole = |i: usize| {
            std::hint::black_box(t.sample(places[i], 0.0));
        };
        let (a, b, c) = (per(places.len(), &bare), per(places.len(), &whole), per(places.len(), &|i| { std::hint::black_box(l.at(places[i], 0.0)); }));
        println!("a height {name}: the recipe {a:.2} us, with everything {b:.2} us; what flows there {c:.3} us");
    }
    for level in [6, 10, 12, 14] {
        let k = PatchKey::containing(on[on.len() / 2], level);
        println!("a patch on it, level {level}: {:.2} ms, its lava {:.2} ms", per(1, &|_| { std::hint::black_box(t.patch(k)); }) / 1e3, per(1, &|_| { std::hint::black_box(t.patch_lava(k)); }) / 1e3);
    }
}

fn main() {
    let a = Args(std::env::args().skip(1).collect());
    let (Some(what), Some(name)) = (a.0.first(), a.0.get(1)) else {
        eprintln!("terrain-view look|globe|view|map|bench <planet> ... -o out.png");
        std::process::exit(2);
    };
    let planet = recipe::by_name(name).unwrap_or_else(|| panic!("no planet {name}: there are {:?}", recipe::all().iter().map(|p| p.name).collect::<Vec<_>>()));
    let s = Instant::now();
    let t = Terrain::new(planet, Vec::new());
    let made = s.elapsed();
    match what.as_str() {
        "look" => look(&t, &a),
        "globe" => globe(&t, &a),
        "view" => view(&t, &a),
        "map" => map(&t, &a),
        "bench" => bench(&t, &a),
        "find" => find(&t),
        "lava" => {
            // Every --step points of each stream, down the flow.
            for (i, s) in t.lava().expect("a planet with lava").streams().iter().enumerate() {
                println!("{i} {:?}{}", s.age, if s.to_sea { ", into the sea" } else { "" });
                for n in s.nodes.iter().step_by(a.number("--step", 10.0) as usize) {
                    let d = t.lava().unwrap().direction(n.at);
                    println!("  {:.4} {:.4}  level {:6.1} wide {:4.0} sheet {:4.0} {:4.1} m/s crust {:.2} along {:5.0} {:5.0} s", d[2].asin().to_degrees(), d[1].atan2(d[0]).to_degrees(), n.level_m, n.wide_m, n.sheet_m, n.speed_m_s, n.crust, n.along_m, n.travel_s);
                }
            }
        }
        "lava-bench" => lava_bench(&t, made),
        "at" => {
            // What is along a line, every `--step` metres (100).
            let (turn, r) = (a.number("--heading", 90.0).to_radians(), t.planet().radius_m);
            for i in 0..a.number("--count", 40.0) as i32 {
                let far = i as f64 * a.number("--step", 100.0) / r;
                let lat = a.number("--lat", 0.0) + (far * turn.cos()).to_degrees();
                let lon = a.number("--lon", 0.0) + (far * turn.sin() / lat.to_radians().cos()).to_degrees();
                let s = t.sample(direction(lat, lon), 0.0);
                println!("{lat:.4} {lon:.4} {:8.1} m  {:?} {}", s.height_m, s.material.map(|m| (m * 100.0) as u8), t.planet().zones[s.zone as usize]);
            }
        }
        _ => panic!("look, globe, view, map, find or bench"),
    }
}
