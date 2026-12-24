//! The patches nova-terrain gives for a view, in a file for `Pictures.cs`,
//! and with --relief the relief of each, in another beside it (.relief).
//!
//!   terrain-export <planet> --lat --lon --alt [--heading --pitch] -o view.bin
//!
//! Axes are Unity's: body (x, y, z north) becomes (x, z, y), which what is
//! north to the eye stays so: triangles anticlockwise from the sky still are,
//! and Unity's front is clockwise, so their order is reversed.
//! Each patch is the mesh the client draws, skirts and all.
//! Positions are about the camera, as KSP's are about its floating origin.
use nova_terrain::math::{add, cross, direction, dot, length, normalize, scale, sub, V};
use nova_terrain::{recipe, PatchKey, Terrain};
use nova_terrain_ffi::mesh::{build, Indices, Job, WHOLE};

const PERIOD: f64 = 12_500.0;

fn select(t: &Terrain, eye: V, ahead: V, out: &mut Vec<PatchKey>, key: PatchKey) {
    let r = t.planet().radius_m;
    let side = PatchKey::side(key.level) * r;
    // On the ground, as the client's: on a small moon that is far from the ball.
    let middle = scale(key.centre(), r + t.sample(key.centre(), side).height_m);
    let most = t.planet().max_relief_m;
    let (away, bound) = (sub(middle, eye), side * 0.75 + most.min(side * 0.5));
    let d = length(away);
    let low = r - most;
    let horizon = (dot(eye, eye) - low * low).max(0.0).sqrt() + ((r + most).powi(2) - low * low).sqrt();
    // Behind the camera, or over the horizon.
    if d - bound > horizon || (dot(away, ahead) < 0.35 * d - 1.6 * bound && key.level > 2) {
        return;
    }
    // As the client's PatchTree.ReachOf does, at its highest terrain detail.
    let curved = (t.planet().max_level - 6).min(7);
    let rough = |t: &Terrain| if key.level < curved { 0.0 } else { (t.sample(key.centre(), t.spacing(key.level)).omitted_m / 0.012).min(3.0 * side) };
    if key.level < t.planet().max_level && (key.level < 3 || d < 1.7 * side || d < 3.0 * side && d < rough(t)) {
        key.children().into_iter().for_each(|c| select(t, eye, ahead, out, c));
    } else {
        out.push(key);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let text = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1));
    let number = |n: &str, or: f64| text(n).map_or(or, |s| s.parse().expect(n));
    let t = Terrain::new(recipe::by_name(&a[0]).expect("a planet"), Vec::new());
    let planet = t.planet();
    let up = direction(number("--lat", 0.0), number("--lon", 0.0));
    let eye = scale(up, planet.radius_m + t.height(up).max(if planet.sea.is_some() { 0.0 } else { f64::MIN }) + number("--alt", 1_000.0));
    let east = normalize([-up[1], up[0], 0.0]);
    let north = cross(up, east);
    let (hd, pt) = (number("--heading", 0.0).to_radians(), number("--pitch", -12.0).to_radians());
    // Which way it looks across the ground, also when it looks straight down.
    let level = add(scale(north, hd.cos()), scale(east, hd.sin()));
    let ahead = add(scale(level, pt.cos()), scale(up, pt.sin()));

    let mut keys = Vec::new();
    (0..6).for_each(|f| select(&t, eye, ahead, &mut keys, PatchKey::root(f)));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| while let Some(k) = keys.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let p = build(&t, Job::Patch(*k));
                done.lock().unwrap().push((*k, p));
            });
        }
    });
    let mut patches = done.into_inner().unwrap();
    patches.sort_by_key(|p| p.0);

    let mut out: Vec<u8> = Vec::new();
    let v3 = |out: &mut Vec<u8>, v: V| [v[0], v[2], v[1]].iter().for_each(|c| out.extend((*c as f32).to_le_bytes()));
    out.extend((patches.len() as i32).to_le_bytes());
    out.extend((planet.radius_m as f32).to_le_bytes());
    v3(&mut out, up);
    v3(&mut out, ahead);
    v3(&mut out, level);
    planet.palette.iter().flatten().for_each(|c| out.extend(c.to_le_bytes()));
    for (_, p) in &patches {
        v3(&mut out, sub(p.centre, eye));
        v3(&mut out, p.centre.map(|c| c.rem_euclid(PERIOD)));
        v3(&mut out, normalize(p.centre));
        out.extend((length(p.centre) as f32).to_le_bytes());
        out.extend((p.vertices.len() as i32).to_le_bytes());
        out.extend((p.indices.len() as i32).to_le_bytes());
        for v in &p.vertices {
            [v.position, v.normal, v.morph].iter().flatten().for_each(|c| out.extend(c.to_le_bytes()));
            v.material.iter().for_each(|w| out.extend((*w as f32 / WHOLE as f32).to_le_bytes()));
        }
        match &p.indices {
            Indices::Short(all) => all.iter().for_each(|i| out.extend((*i as i32).to_le_bytes())),
            Indices::Long(all) => all.iter().for_each(|i| out.extend((*i as i32).to_le_bytes())),
        }
    }
    // For the sea: each centre above its level, which the sum of its three
    // coordinates is too coarse to give in single precision.
    patches.iter().for_each(|(_, p)| out.extend(((length(p.centre) - planet.radius_m) as f32).to_le_bytes()));
    // For the lava: where the eye is, each patch's figures (none: 0), and the
    // streams' nodes, as nova-terrain-ffi gives both.
    eye.iter().for_each(|c| out.extend(c.to_le_bytes()));
    for (_, p) in &patches {
        out.extend((p.lava.is_some() as i32).to_le_bytes());
        for v in p.lava.iter().flat_map(|l| &l.vertices) {
            v.flow.iter().chain(&[v.speed_m_s, v.along_m, v.travel_s, v.across_m, v.edge_m, v.share, v.crust, v.parents_edge_m, v.parents_share]).for_each(|c| out.extend(c.to_le_bytes()));
        }
    }
    let live: Vec<_> = t.lava().map_or(&[][..], |l| l.streams()).iter().filter(|s| s.age == nova_terrain::lava::Age::Live).collect();
    out.extend((live.iter().map(|s| s.nodes.len()).sum::<usize>() as i32).to_le_bytes());
    for (i, s) in live.iter().enumerate() {
        for n in &s.nodes {
            let d = t.lava().unwrap().direction(n.at);
            [d[0], d[1], d[2], n.level_m].iter().for_each(|c| out.extend(c.to_le_bytes()));
            [n.wide_m, n.speed_m_s, n.crust, n.along_m, n.travel_s].iter().for_each(|c| out.extend((*c as f32).to_le_bytes()));
            out.extend((i as i32).to_le_bytes());
            out.extend((n.wide_m > 300.0).then_some(1i32).unwrap_or(0).to_le_bytes());
        }
    }
    let path = text("-o").expect("-o");
    std::fs::write(path, out).unwrap();
    let relief = path.replace(".bin", ".relief");
    let _ = std::fs::remove_file(&relief);
    if a.iter().any(|x| x == "--relief") {
        // Each one's key; its centre, in doubles; the key its relief is of
        // (level 255: none) and that.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let made: Vec<std::sync::OnceLock<Vec<u8>>> = patches.iter().map(|_| Default::default()).collect();
        std::thread::scope(|s| {
            for _ in 0..16 {
                s.spawn(|| while let Some((k, p)) = patches.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let i = patches.binary_search_by_key(k, |p| p.0).unwrap();
                    let mut of = *k;
                    while !t.has_relief(of.level) {
                        of = of.parent().unwrap();
                    }
                    let mut out = Vec::new();
                    for k in [*k, of] {
                        [k.face as i32, k.level as i32, k.x as i32, k.y as i32].iter().for_each(|c| out.extend(c.to_le_bytes()));
                    }
                    [p.centre[0], p.centre[2], p.centre[1]].iter().for_each(|c| out.extend(c.to_le_bytes()));
                    let r = nova_terrain_ffi::relief::relief(&t, of);
                    out.extend(r.colour);
                    out.extend(r.lean);
                    made[i].set(out).unwrap();
                });
            }
        });
        std::fs::write(relief, made.into_iter().flat_map(|m| m.into_inner().unwrap()).collect::<Vec<u8>>()).unwrap();
    }
    println!("{} patches, levels {} to {}", patches.len(), patches.iter().map(|p| p.0.level).min().unwrap(), patches.iter().map(|p| p.0.level).max().unwrap());
}
