//! What the ground search looks at and what it finds: every point the whole
//! of the ground in the step's reach would give, on fine ground at any
//! slant, at any speed and turn; and how much of the ground it examines for
//! it.

use crate::ground::{everything, past_a_sliver, GroundMesh, Hull, Point, Search, ONCE, ONCE_M};
use crate::*;
use rapier3d_f64::parry::shape::ConvexPolyhedron;
use rapier3d_f64::prelude::Pose;

const R: f64 = 600_000.0;

/// How fast craft go, m/s.
const SPEEDS: [f64; 6] = [0.0, 5.0, 40.0, 200.0, 600.0, 2500.0];

/// A small deterministic generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
    fn way(&mut self) -> V3 {
        loop {
            let v = V3::new(self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0));
            if v.length() > 0.1 && v.length() < 1.0 {
                return v.normalize();
            }
        }
    }
    fn turn(&mut self) -> Q {
        Q::from_scaled_axis(self.way() * self.range(0.0, 3.1))
    }
}

/// A place on the planet, and the ways east, north and up there.
#[derive(Clone, Copy)]
struct Place {
    at: V3,
    axes: [V3; 3],
}

impl Place {
    fn new(up: V3) -> Place {
        let east = up.any_orthonormal_vector();
        Place { at: up * R, axes: [east, up.cross(east), up] }
    }
    fn way(&self, v: V3) -> V3 {
        self.axes[0] * v.x + self.axes[1] * v.y + self.axes[2] * v.z
    }
    fn point(&self, v: V3) -> V3 {
        self.at + self.way(v)
    }
}

/// How high the ground is: rough by `rough` over some 5 to 40 m, and rising
/// by `slope`.
#[derive(Clone, Copy)]
struct Relief {
    slope: (f64, f64),
    rough: f64,
}

impl Relief {
    fn height(&self, e: f64, n: f64) -> f64 {
        let waves = (e * 0.9 + 1.3).sin() * (n * 1.1).cos() * 0.3 + (e * 0.31).cos() * (n * 0.27 + 0.4).sin() + (e * 0.16 + n * 0.13).sin() * 1.5;
        self.slope.0 * e + self.slope.1 * n + self.rough * waves
    }
}

/// Square patches of 32 by 32 cells, `cell` m each, as generated ground is
/// made of, out to `far` m around the place.
fn patches(place: &Place, relief: Relief, cell: f64, far: f64) -> Vec<(Vec<V3>, Vec<[u32; 3]>)> {
    let (n, side) = (32u32, 32.0 * cell);
    let count = (far / side).ceil() as i32;
    let mut out = Vec::new();
    for y in -count..count {
        for x in -count..count {
            let (mut v, mut t) = (Vec::new(), Vec::new());
            for j in 0..=n {
                for i in 0..=n {
                    let (e, m) = ((x * 32 + i as i32) as f64 * cell, (y * 32 + j as i32) as f64 * cell);
                    v.push(place.point(V3::new(e, m, relief.height(e, m))));
                }
            }
            for j in 0..n {
                for i in 0..n {
                    let a = j * (n + 1) + i;
                    t.push([a, a + 1, a + n + 1]);
                    t.push([a + 1, a + n + 2, a + n + 1]);
                }
            }
            out.push((v, t));
        }
    }
    out
}

/// A prism, a box, a cone or a cloud of points, 0.2 to 4 m across.
fn shape(rng: &mut Rng) -> Vec<V3> {
    let size = V3::new(rng.range(0.1, 2.0), rng.range(0.1, 2.0), rng.range(0.1, 2.0));
    let ring = |sides: usize, z: f64, r: f64| (0..sides).map(move |k| std::f64::consts::TAU * k as f64 / sides as f64).map(move |a| V3::new(r * a.cos(), r * a.sin(), z));
    let points: Vec<V3> = match (rng.next() * 4.0) as usize {
        0 => ring(16, -1.0, 1.0).chain(ring(16, 1.0, 1.0)).collect(),
        1 => ring(4, -1.0, 1.0).chain(ring(4, 1.0, 1.0)).collect(),
        2 => ring(12, -1.0, 1.0).chain(ring(12, 1.0, 0.3)).collect(),
        _ => (0..12).map(|_| rng.way()).collect(),
    };
    points.into_iter().map(|p| V3::new(p.x * size.x, p.y * size.y, p.z * size.z)).collect()
}

fn with_once<T>(once: f64, f: impl FnOnce() -> T) -> T {
    let was = ONCE.replace(once);
    let out = f();
    ONCE.set(was);
    out
}

fn same(a: &[Point], b: &[Point]) -> bool {
    let bits = |p: &Point| ([p.body, p.normal].map(|v| v.to_array().map(f64::to_bits)), p.gap.to_bits(), p.key, p.part);
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| bits(a) == bits(b))
}

/// `found` is `all`, to the bit and in its order, but for points `spare`
/// allows it to lack; how many it lacks.
fn compare(found: &[Point], all: &[Point], spare: &dyn Fn(&Point) -> bool, of: &str) -> usize {
    let has = |a: &[Point], p: &Point| a.iter().any(|q| q.key == p.key);
    let needed: Vec<Point> = all.iter().filter(|p| has(found, p) || !spare(p)).copied().collect();
    if !same(found, &needed) {
        let not_in = |a: &[Point], b: &[Point]| a.iter().filter(|p| !has(b, p)).map(|p| (p.key, p.gap)).collect::<Vec<_>>();
        panic!("{of}: {} points found of {}\nmissed {:?}\nmore {:?}", found.len(), needed.len(), not_in(&needed, found), not_in(found, &needed));
    }
    all.len() - found.len()
}

/// A closed box and an open, bent sheet on the ground: scenery.
fn scenery(place: &Place, relief: Relief, rng: &mut Rng) -> Vec<GroundMesh> {
    let mut out = Vec::new();
    let (e, n) = (rng.range(-3.0, 3.0), rng.range(-3.0, 3.0));
    let (h, s) = (relief.height(e, n), rng.range(0.5, 4.0));
    let turn = Q::from_scaled_axis(V3::Z * rng.range(0.0, 3.0));
    let v: Vec<V3> = (0..8).map(|i| place.point(turn * V3::new(if i & 1 > 0 { s } else { -s }, if i & 2 > 0 { 1.5 * s } else { -s }, if i & 4 > 0 { 0.7 * s } else { -1.0 }) + V3::new(e, n, h))).collect();
    let t = [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    out.extend(GroundMesh::new(&v, &t, false, &[]));
    // A vault, as a cave's roof or its floor.
    let (mut v, mut t) = (Vec::new(), Vec::new());
    let k = 24u32;
    let bend = rng.range(-0.1, 0.1);
    for j in 0..=k {
        for i in 0..=k {
            let (x, y) = ((i as f64 - 12.0) * 1.2, (j as f64 - 12.0) * 1.2);
            v.push(place.point(V3::new(x - e, y - n, h + 2.0 + bend * (x * x + y * y) + 0.2 * (x * 2.0).sin() * (y * 1.7).cos())));
        }
    }
    for j in 0..k {
        for i in 0..k {
            let a = j * (k + 1) + i;
            t.push([a, a + 1, a + k + 1]);
            t.push([a + 1, a + k + 2, a + k + 1]);
        }
    }
    out.extend(GroundMesh::new(&v, &t, false, &[]));
    out
}

/// What looks have found.
#[derive(Default)]
struct Seen {
    points: usize,
    looks: usize,
    kinds: [usize; 5],
    /// Looks that said they touch nothing where there was something in reach.
    skipped: usize,
    slivers: usize,
    /// Looks at a craft knocked toward ground it had none of in reach.
    far: usize,
    /// Looks by what was found once for the step.
    slow: usize,
}

/// `count` craft begin a step at `about`, at up to one of `speeds`, and each look of it finds what
/// going through all of `meshes` in the step's reach finds.
fn looks(name: &str, count: usize, speeds: &[f64], meshes: &[&GroundMesh], place: &Place, rng: &mut Rng, about: &mut dyn FnMut(&mut Rng) -> V3, seen: &mut Seen) {
    for _ in 0..count {
        // Square to the ground, or any way round.
        let square = rng.next() < 0.3;
        let hulls: Vec<Hull> = (0..2)
            .filter_map(|i| {
                let pose = Pose::from_parts(rng.way() * rng.range(0.0, 2.0), if square { Q::IDENTITY } else { rng.turn() });
                Some(Hull::new(i, &ConvexPolyhedron::from_convex_hull(&shape(rng))?, &pose))
            })
            .collect();
        let speed = speeds[(rng.next() * speeds.len() as f64) as usize] * rng.range(0.5, 1.0);
        // Along the ground, or any way.
        let way = if rng.next() < 0.5 { place.way(V3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-0.1, 0.05)).normalize()) } else { rng.way() };
        let u = way * speed;
        let w = if square { V3::ZERO } else { rng.way() * [0.0, 0.5, 10.0, 60.0][(rng.next() * 4.0) as usize] };
        let radius = hulls.iter().map(|h| h.centre.length() + h.radius).fold(0.0, f64::max);
        let fast = u.length() + w.length() * radius;
        let (dt, h) = (0.02, 0.0025);
        let step = 0.02 + fast * (dt * 1.5 + 0.008);
        let origin = about(rng);
        let start = Pose::from_parts(V3::ZERO, if square { Q::from_mat3(&rapier3d_f64::math::Matrix::from_cols(place.axes[0], place.axes[1], place.axes[2])) } else { rng.turn() });
        // As it goes through the step; it may be knocked another way than
        // it began, at up to 25 m/s from rest, and so leave its box.
        let knocked = if rng.next() < 0.4 { rng.way() * (2.0 * speed + rng.range(0.0, 25.0)) } else { V3::ZERO };
        let at = |t: f64| Pose::from_parts(u * t + knocked * (t - 3.0 * h).max(0.0), Q::from_scaled_axis(w * t) * start.rotation);
        let still = |_: usize| V3::ZERO;
        let mut far = None;
        for once in [-1.0, ONCE_M, f64::INFINITY] {
            if once > 0.0 && step > 5.0 {
                continue; // (As at each look, or as slow as the reference.)
            }
            let mut search = with_once(once, || Search::new(&hulls, meshes, origin, &start, &still, step, &|x| (u + w.cross(x)) * 0.0225));
            // When, whether knocked by then, and what for: a substep's
            // motion, what is touched, or an impact.
            for (k, (t, hit, of)) in [(0.0, false, 0), (3.0, false, 1), (3.0, true, 0), (3.0, true, 1), (7.0, true, 2)].into_iter().enumerate() {
                let pose = at(h * t);
                let (u, fast) = if hit { (u + knocked, fast + knocked.length()) } else { (u, fast) };
                let ahead = [h, 0.0, h + 0.008][of];
                let reach = [0.005 + 2.0 * h * fast, 1e-6, fast * (h + 0.008)][of];
                let motion = |_: usize, x: V3| (u + w.cross(x - pose.translation)) * ahead;
                let spare = |p: &Point| past_a_sliver(p, meshes, origin, &pose, &motion);
                let (mut found, mut all) = (Vec::new(), Vec::new());
                everything(&hulls, meshes, origin, &start, step, &pose, reach, &motion, &mut all);
                // A craft with no ground in the whole step's reach is not
                // looked at again in it, also if it is knocked toward some.
                if hit && search.is_empty() && !all.is_empty() && *far.get_or_insert_with(|| {
                    let mut begun = Vec::new();
                    everything(&hulls, meshes, origin, &start, step, &start, step, &|_, _| V3::ZERO, &mut begun);
                    begun.is_empty()
                }) {
                    seen.far += 1;
                    continue;
                }
                if of == 0 {
                    let mut some = Vec::new();
                    search.points(&hulls, meshes, &pose, &still, reach, &motion, Some(1e-3), &mut some);
                    if some.is_empty() {
                        seen.skipped += usize::from(!all.is_empty());
                        assert!(all.iter().all(|p| p.gap > 1e-3 - p.normal.dot(motion(0, pose * p.body)) || spare(p)), "{name}: ground met and not told of");
                    } else {
                        compare(&some, &all, &spare, &format!("{name}, {speed:.0} m/s, once {once}, look {k}, free, reach {reach:.3}"));
                    }
                }
                search.points(&hulls, meshes, &pose, &still, reach, &motion, None, &mut found);
                seen.slivers += compare(&found, &all, &spare, &format!("{name}, {speed:.0} m/s, once {once}, look {k}, reach {reach:.3}"));
                seen.looks += 1;
                seen.slow += usize::from(once > 0.0 && !all.is_empty());
                seen.points += all.len();
                all.iter().for_each(|p| seen.kinds[p.key[4] as usize] += 1);
            }
        }
    }
}

/// Every look of a step finds just the points that going through all of the
/// ground in the step's reach finds, bit for bit and in the same order: any
/// hull, pose, speed to 2500 m/s and turn, terrain at any slant and scenery,
/// solid and open. However all that
/// was looked for: once for the step or at each look, also if the craft is
/// knocked within the step to a speed it did not begin with, and if it began
/// it far under the ground. (But for points beyond the tips of slivers of
/// scenery, `past_a_sliver`: contacts with no ground there.) And what it
/// leaves out of a look that says it touches nothing (`free`) the motion does
/// not get to. (A craft knocked toward ground when it had none in reach as
/// the step began does not find it until the next.)
#[test]
fn a_look_finds_what_all_the_ground_gives() {
    let mut rng = Rng(11);
    let mut seen = Seen::default();
    for ground in 0..8 {
        let place = Place::new(rng.way());
        let steep = [0.0, 0.3, 1.0, 2.5][ground % 4];
        let relief = Relief { slope: (rng.range(-steep, steep), rng.range(-steep, steep)), rough: rng.range(0.0, 1.0) };
        let mut meshes: Vec<GroundMesh> = patches(&place, relief, 1.3, 80.0).iter().filter_map(|(v, t)| GroundMesh::new(v, t, true, &[])).collect();
        if ground % 2 == 1 {
            meshes.extend(scenery(&place, relief, &mut rng));
        }
        let meshes: Vec<&GroundMesh> = meshes.iter().collect();
        let mut about = |rng: &mut Rng| {
            let (e, n) = (rng.range(-3.0, 3.0), rng.range(-3.0, 3.0));
            place.point(V3::new(e, n, relief.height(e, n) + if rng.next() < 0.2 { rng.range(-30.0, -0.5) } else { rng.range(-0.5, 4.0) }))
        };
        looks(&format!("ground {ground}"), 40, &SPEEDS, &meshes, &place, &mut rng, &mut about, &mut seen);
    }
    let Seen { points, looks, kinds, skipped, slivers, slow, far } = seen;
    println!("{points} points in {looks} looks ({slow} of them by what was found for the step), by kind {kinds:?}; {skipped} looks left out, {slivers} points past slivers, {far} too far off at first");
    // The cases are not empty ones.
    assert!(points > 10 * looks && kinds.iter().all(|&k| k > 0) && skipped > 10 && slow > 100 && slivers * 20 < points, "too little seen");
}

/// The same over the ground Nova makes: patches of the Mun's finest, and its
/// cave's floor, walls and roof with the patches round the skylight over
/// them (there as fast as a cave allows).
#[test]
fn a_look_finds_what_all_of_made_ground_gives() {
    let terrain = nova_terrain::Terrain::new(nova_terrain::recipe::by_name("Mun").unwrap(), Vec::new());
    let (level, radius) = (terrain.planet().max_level, terrain.planet().radius_m);
    let vertices = |m: &nova_terrain::PatchMesh| -> Vec<V3> { m.positions.iter().map(|p| V3::from_array(m.centre) + V3::new(p[0].into(), p[1].into(), p[2].into())).collect() };
    // The patches within some 100 m.
    let round = |up: V3| -> Vec<GroundMesh> {
        let axes = Place::new(up).axes;
        let mut keys: Vec<_> = (-10..=10).flat_map(|i| (-10..=10).map(move |j| (i, j))).map(|(i, j)| nova_terrain::PatchKey::containing((up + (axes[0] * i as f64 + axes[1] * j as f64) * 10.0 / radius).normalize().to_array(), level)).collect();
        keys.sort_unstable_by_key(|k| (k.face, k.x, k.y));
        keys.dedup();
        keys.into_iter().filter_map(|k| { let m = terrain.patch(k); GroundMesh::new(&vertices(&m), &m.triangles, true, &[]) }).collect()
    };
    let mut rng = Rng(7);

    let mut seen = Seen::default();
    for i in 0..6 {
        let up = rng.way();
        let ground = round(up);
        let place = Place::new(up);
        let mut about = |rng: &mut Rng| {
            let up = (up + (place.axes[0] * rng.range(-9.0, 9.0) + place.axes[1] * rng.range(-9.0, 9.0)) / radius).normalize();
            up * (radius + terrain.height(up.to_array()) + if rng.next() < 0.2 { rng.range(-30.0, -0.5) } else { rng.range(-0.5, 4.0) })
        };
        looks(&format!("the Mun, {i}"), 20, &SPEEDS, &ground.iter().collect::<Vec<_>>(), &place, &mut rng, &mut about, &mut seen);
    }
    println!("the Mun: {} points in {} looks, by kind {:?}; {} left out, {} too far off at first", seen.points, seen.looks, seen.kinds, seen.skipped, seen.far);
    assert!(seen.points > 10 * seen.looks && seen.slow > 20, "too little seen");

    let up = V3::from_array(terrain.volumes()[0].opening);
    let cave = terrain.volume_mesh(0);
    let walls = vertices(&cave);
    let mut ground = round(up);
    ground.extend(GroundMesh::new(&walls, &cave.triangles, false, &[]));
    let meshes: Vec<&GroundMesh> = ground.iter().collect();
    // Its floor, its sides and its roof, by the way they face.
    for (what, from, to) in [("floor", 0.7, 1.01), ("walls", -0.5, 0.5), ("roof", -1.01, -0.7)] {
        let mut seen = Seen::default();
        let of: Vec<(V3, V3)> = cave.triangles.iter().map(|t| t.map(|i| walls[i as usize])).map(|[a, b, c]| ((a + b + c) / 3.0, (b - a).cross(c - a).normalize_or_zero())).filter(|(x, n)| (from..to).contains(&n.dot(x.normalize()))).collect();
        assert!(of.len() > 100, "the cave has a {what}");
        let mut about = |rng: &mut Rng| {
            let (x, n) = of[(rng.next() * of.len() as f64) as usize];
            x + n * rng.range(-0.2, 3.0)
        };
        looks(&format!("the cave's {what}"), 30, &SPEEDS[..4], &meshes, &Place::new(up), &mut rng, &mut about, &mut seen);
        println!("the cave's {what}: {} points in {} looks, by kind {:?}; {} left out, {} past slivers", seen.points, seen.looks, seen.kinds, seen.skipped, seen.slivers);
        assert!(seen.points > 4 * seen.looks && seen.slow > 20, "too little seen");
    }
}

fn prism(sides: usize, bottom: f64, top: f64, r: f64) -> Vec<V3> {
    (0..2 * sides).map(|i| (std::f64::consts::TAU * (i / 2) as f64 / sides as f64, if i % 2 == 0 { bottom } else { top })).map(|(a, y)| V3::new(r * a.cos(), y, r * a.sin())).collect()
}

/// A stack of `n` tanks, of what breaks and what does not.
fn stack(n: usize, tolerance: f64) -> Vec<PartSpec> {
    (0..n)
        .map(|i| {
            let y = -1.8 * i as f64;
            let at = V3::new(0.0, y + 0.9, 0.0);
            PartSpec {
                id: i as u32 + 1,
                parent: i.checked_sub(1),
                pose: (V3::new(0.0, y, 0.0), Q::IDENTITY),
                hulls: vec![prism(12, -0.9, 0.9, 0.6 + 0.05 * i as f64)],
                mass_kg: 900.0,
                joint: (i > 0).then_some(JointSpec { at, axis: V3::Y, node_size: 1, breaking_force_kn: 50.0, breaking_torque_knm: 50.0, surface: false }),
                crash_tolerance_m_s: tolerance,
            }
        })
        .collect()
}

struct Flight {
    parts: Vec<PartSpec>,
    legs: bool,
    place: Place,
    relief: Relief,
    /// Over the ground, m, and its velocity, east, north and up.
    height: f64,
    velocity: V3,
    rotation: Q,
    spin: V3,
    steps: usize,
}

impl Flight {
    fn fly(&self, mut each: impl FnMut(&World, VesselHandle, &StepReport)) {
        let mut world = World::new(Params::default());
        for (i, (v, t)) in patches(&self.place, self.relief, 1.3, 150.0).into_iter().enumerate() {
            world.add_terrain(i as u64, v, t);
        }
        let position = self.place.point(V3::new(0.0, 0.0, self.relief.height(0.0, 0.0) + self.height));
        let v = world.add_vessel(self.parts.clone(), RigidState { position, velocity: self.place.way(self.velocity), rotation: self.rotation, angular_velocity: self.spin }, false);
        if self.legs {
            let leg = |k: usize| {
                let a = std::f64::consts::TAU * k as f64 / 3.0;
                let out = V3::new(a.cos(), 0.0, a.sin());
                let foot = out * 1.8 - V3::Y * 2.2;
                let strut: Vec<V3> = prism(6, 0.0, 0.6, 0.15).into_iter().map(|p| p + foot).collect();
                LegSpec { foot, up: V3::Y, strut, housing: vec![], travel_m: 0.5, preload_n: 2000.0, spring_n_m: 40_000.0, damping_in_n_s_m: 8000.0, damping_out_n_s_m: 12_000.0, strength_n: 200_000.0, stop_m: 0.05, out: true, short_m: 0.0, up_m: 0.0 }
            };
            let last = self.parts.len() - 1;
            world.fit_legs(v, vec![(last, leg(0))], None);
        }
        for _ in 0..self.steps {
            let gravity = -world.centre_of_mass(v).normalize() * 3.0;
            let report = world.step(&[VesselInput { handle: v, gravity, loads: vec![] }]);
            each(&world, v, &report);
        }
    }

    /// Everything the steps did, to the bit.
    fn bytes(&self, once: f64) -> Vec<String> {
        with_once(once, || {
            let mut out = Vec::new();
            self.fly(|world, v, report| {
                // (Rust writes a float so that it reads back the same.)
                out.push(format!("{:?} {:?} {:?} {report:?}", world.state(v), world.contacts(v), world.legs(v)));
            });
            out
        })
    }
}

/// A craft's steps are the same to the bit however its ground is looked
/// for: all that is in the step's reach found once and gone through at
/// every look, only what each look needs, or as it is for its speed. Strikes
/// flat and steep, tumbling, standing on legs or lying, slow to 2500 m/s.
#[test]
fn how_the_ground_is_looked_for_changes_nothing() {
    let mut rng = Rng(5);
    let mut touched = 0;
    for i in 0..30 {
        let speed = [2.0, 15.0, 60.0, 250.0, 600.0, 2500.0][i % 6];
        let steep = [0.0, 0.2, 0.8][i / 6 % 3];
        let flight = Flight {
            parts: stack(1 + i % 4, if i % 2 == 0 { 1e9 } else { 8.0 }),
            legs: i % 5 == 1,
            place: Place::new(rng.way()),
            relief: Relief { slope: (rng.range(-steep, steep), rng.range(-steep, steep)), rough: rng.range(0.0, 0.8) },
            height: 6.0,
            velocity: V3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, -0.2)).normalize() * speed,
            rotation: rng.turn(),
            spin: rng.way() * rng.range(0.0, 3.0),
            steps: if speed < 20.0 { 150 } else { 14 },
        };
        let all = flight.bytes(f64::INFINITY);
        touched += usize::from(all.iter().any(|s| s.contains("ContactPoint")));
        for once in [-1.0, ONCE.get()] {
            let each = flight.bytes(once);
            let differs = all.iter().zip(&each).position(|(a, b)| a != b);
            assert!(differs.is_none(), "flight {i}, {speed} m/s, found per look above {once} m: step {differs:?}\n{}\n{}", all[differs.unwrap()], each[differs.unwrap()]);
        }
    }
    assert!(touched > 24, "{touched} of 30 touched the ground");
}

/// A craft standing still, struck from above by another within a step: what
/// each has under it was found for the speed it began the step with.
struct Knock {
    struck: &'static str,
    on: &'static str,
    speed: f64,
    place: Place,
}

/// What a knock did: the state of everything at each step, to the bit, and
/// of the struck craft how fast it went down at most at a step's end and how
/// far under the ground a corner of it was; and the most kinetic energy
/// there was in the two over what they had and what they fell for.
struct Knocked {
    bytes: Vec<String>,
    down: f64,
    under: f64,
    gained: f64,
    moved: f64,
}

impl Knock {
    fn fly(&self, once: f64) -> Knocked {
        with_once(once, || {
            let mut world = World::new(Params::default());
            let up = self.place.axes[2];
            let relief = Relief { slope: (0.0, 0.0), rough: if self.on == "rough ground" { 0.15 } else { 0.0 } };
            for (i, (v, t)) in patches(&self.place, relief, 1.3, 40.0).into_iter().enumerate() {
                world.add_terrain(i as u64, v, t);
            }
            if self.on == "scenery" {
                // A slab a metre high.
                let v = (0..8).map(|i| self.place.point(V3::new(if i & 1 > 0 { 9.0 } else { -9.0 }, if i & 2 > 0 { 9.0 } else { -9.0 }, if i & 4 > 0 { 1.0 } else { -1.0 }))).collect();
                world.add_scenery(1000, v, vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
            }
            let upright = Q::from_rotation_arc(V3::Y, up);
            let (parts, rotation) = match self.struck {
                "a tank" => (stack(1, 1e9), upright),
                "a stack" => (stack(3, 1e9), upright),
                _ => (stack(3, 1e9), Q::from_rotation_arc(V3::Y, self.place.axes[0])),
            };
            let corners = |parts: &[PartSpec], s: &RigidState| -> Vec<V3> { parts.iter().flat_map(|p| p.hulls[0].iter().map(|&x| s.position + s.rotation * (p.pose.0 + x))).collect() };
            let over = |world: &World, x: V3| world.cast_ground(x + up * 40.0, -up, 1000.0).map_or(f64::INFINITY, |d| d - 40.0);
            let mut s = RigidState { position: self.place.point(V3::Z * 20.0), velocity: V3::ZERO, rotation, angular_velocity: V3::ZERO };
            let low = corners(&parts, &s).into_iter().map(|x| over(&world, x)).fold(f64::INFINITY, f64::min);
            s.position -= up * (low - 1e-3);
            let struck = world.add_vessel(parts.clone(), s, false);
            let gravity = -up * 3.0;
            // (Until it stands still.)
            for _ in 0..200 {
                world.step(&[VesselInput { handle: struck, gravity, loads: vec![] }]);
            }
            let still = world.centre_of_mass_velocity(struck).length();
            assert!(still < 0.05, "{} on {} does not stand: {still} m/s", self.struck, self.on);
            // The striker, a step and a half of its way over it.
            let top = corners(&parts, &world.state(struck)).into_iter().map(|x| (x - self.place.at).dot(up)).fold(f64::NEG_INFINITY, f64::max);
            let axis = world.centre_of_mass(struck) - self.place.at;
            let at = self.place.at + axis - up * axis.dot(up) + up * (top + 0.9 + 3.6 + self.speed * 0.03) + self.place.axes[1] * 0.1;
            let striker = world.add_vessel(stack(3, 1e9), RigidState { position: at, velocity: -up * self.speed, rotation: upright, angular_velocity: V3::ZERO }, false);
            let energy = |world: &World| {
                [struck, striker]
                    .iter()
                    .map(|&v| {
                        let w = world.state(v).angular_velocity;
                        0.5 * (world.mass(v) * world.centre_of_mass_velocity(v).length_squared() + w.dot(world.angular_momentum(v))) - world.mass(v) * gravity.dot(world.centre_of_mass(v) - self.place.at)
                    })
                    .sum::<f64>()
            };
            let before = energy(&world);
            let mut out = Knocked { bytes: vec![], down: 0.0, under: f64::NEG_INFINITY, gained: f64::NEG_INFINITY, moved: 0.0 };
            for _ in 0..30 {
                let report = world.step(&[struck, striker].map(|handle| VesselInput { handle, gravity, loads: vec![] }));
                let s = world.state(struck);
                out.down = out.down.max(-world.centre_of_mass_velocity(struck).dot(up));
                out.under = corners(&parts, &s).into_iter().map(|x| -over(&world, x)).fold(out.under, f64::max);
                out.gained = out.gained.max(energy(&world) - before);
                out.moved = out.moved.max(world.centre_of_mass_velocity(struck).length());
                out.bytes.push(format!("{:?} {:?} {:?} {:?} {report:?}", s, world.state(striker), world.contacts(struck), world.contacts(striker)));
            }
            out
        })
    }
}

/// A craft that stands is not driven into the ground by another that falls
/// on it, whatever each has under it: it has its ground through the step it
/// is struck in, though it was at rest when that began. What the ground does
/// adds no energy; and it is the same to the bit however it is looked for.
#[test]
fn a_knock_drives_nothing_into_the_ground() {
    let mut rng = Rng(31);
    let mut failed = Vec::new();
    for struck in ["a tank", "a stack", "a stack on its side"] {
        for on in ["flat ground", "rough ground", "scenery"] {
            if struck != "a stack on its side" && on == "rough ground" {
                continue; // (It would not stand.)
            }
            for speed in [1.0, 4.0, 10.0, 25.0] {
                let knock = Knock { struck, on, speed, place: Place::new(rng.way()) };
                let k = knock.fly(ONCE_M);
                let had = 0.5 * 2700.0 * speed * speed;
                println!("{struck} on {on}, struck at {speed} m/s: down {:.3} m/s, {:.4} m under, energy {:+.4} of the striker's, moved {:.2} m/s", k.down, k.under, k.gained / had, k.moved);
                let differs = [f64::INFINITY, -1.0].map(|once| knock.fly(once).bytes.iter().zip(&k.bytes).position(|(a, b)| a != b));
                if k.down > 0.05 + 0.05 * speed || k.under > 1e-3 || k.gained > 0.01 * had || differs != [None; 2] {
                    failed.push((struck, on, speed, k.down, k.under, k.gained / had, differs));
                }
            }
        }
    }
    assert!(failed.is_empty(), "driven into the ground: {failed:#?}");
}

/// Nothing goes through the ground at any speed, grazing it or diving at it,
/// on even ground and rough: the middle of the craft is never under it at a
/// step's end. A corner can be, for a while, where the ground rises beyond
/// what it struck first in a substep or where the contacts' solution ran out
/// of iterations: never by more than a part of a substep's way.
#[test]
fn nothing_strikes_through_the_ground() {
    let mut rng = Rng(23);
    let mut struck = 0;
    for i in 0..48 {
        let speed = [150.0, 600.0, 1200.0, 2500.0][i % 4];
        let dive = [0.03, 0.2, 0.7, 1.5][i / 4 % 4];
        let rough = if i / 16 == 0 { 0.0 } else { rng.range(0.1, 0.8) };
        let a = rng.range(0.0, 6.28);
        let flight = Flight {
            parts: stack(1 + i % 3, 1e9),
            legs: false,
            place: Place::new(rng.way()),
            relief: Relief { slope: (rng.range(-0.5, 0.5), rng.range(-0.5, 0.5)), rough },
            height: 9.0,
            velocity: V3::new(a.cos() * f64::cos(dive), a.sin() * f64::cos(dive), -f64::sin(dive)) * speed,
            rotation: rng.turn(),
            spin: rng.way() * rng.range(0.0, 5.0),
            steps: 12,
        };
        let corners: Vec<V3> = flight.parts.iter().flat_map(|p| p.hulls[0].iter().map(|&x| p.pose.0 + x)).collect();
        let allowed = 0.01 + 0.4 * speed * 0.0025;
        let (mut step, mut met) = (0, false);
        flight.fly(|world, v, _| {
            let under = |x: V3| {
                let up = x.normalize();
                // Off the end of the ground there is nothing to be under.
                world.cast_ground(x + up * 400.0, -up, 1000.0).map_or(f64::NEG_INFINITY, |d| 400.0 - d)
            };
            let s = world.state(v);
            let deepest = corners.iter().map(|&c| under(s.position + s.rotation * c)).fold(f64::NEG_INFINITY, f64::max);
            assert!(deepest < allowed, "flight {i}, {speed} m/s, step {step}: {deepest:.3} m under the ground");
            assert!(under(world.centre_of_mass(v)) < 0.0, "flight {i}, {speed} m/s, step {step}: through the ground");
            met |= !world.contacts(v).is_empty();
            step += 1;
        });
        struck += usize::from(met);
    }
    assert!(struck > 30, "{struck} of 48 struck the ground");
}

/// What stops a craft is a strike: the ground never takes much more out of
/// its motion in a step than its parts can bear with none of them struck,
/// and destroyed. However the step falls: here one point is on the ground
/// and all the push may be at others that were about to strike with it.
#[test]
fn nothing_is_stopped_by_the_ground_unharmed() {
    const TOLERANCE: f64 = 8.0;
    let mut rng = Rng(77);
    let (mut strikes, mut failed) = (0, Vec::new());
    for i in 0..160 {
        let speed = [60.0, 200.0, 600.0, 2500.0][i % 4];
        let dive = [0.1, 0.4, 1.0, 1.5][i / 4 % 4];
        let a = rng.range(0.0, 6.28);
        let flight = Flight {
            parts: stack(2 + i % 3, TOLERANCE),
            legs: false,
            place: Place::new(rng.way()),
            relief: Relief { slope: (0.0, 0.0), rough: rng.range(0.0, 0.5) },
            height: 8.0,
            velocity: V3::new(a.cos() * f64::cos(dive), a.sin() * f64::cos(dive), -f64::sin(dive)) * speed,
            rotation: rng.turn(),
            spin: rng.way() * rng.range(0.0, 1.0),
            steps: (12.0 / (speed * f64::sin(dive) * 0.02)).ceil().min(60.0) as usize,
        };
        let (mut was, mut step, mut over) = (flight.place.way(flight.velocity), 0, false);
        flight.fly(|world, v, report| {
            let now = world.centre_of_mass_velocity(v);
            let stopped = (now - was).length();
            // (Until the first strike: what is destroyed stays here.)
            if !over && !report.vessels[0].crashed.is_empty() {
                (strikes, over) = (strikes + 1, true);
            }
            if !over && stopped > 3.0 * TOLERANCE {
                failed.push((i, speed, dive, step, stopped));
                over = true;
            }
            (was, step) = (now, step + 1);
        });
    }
    println!("{strikes} strikes, {} stopped unharmed", failed.len());
    assert!(strikes > 120, "{strikes} struck");
    assert!(failed.is_empty(), "stopped by the ground with no part struck (flight, m/s, dive, step, change m/s): {failed:?}");
}

/// The work of a level pass a few metres over fine ground: what a craft
/// sweeps grows with its speed, not with its square.
#[test]
fn a_fast_pass_looks_at_what_it_flies_over() {
    let work = |speed: f64, height: f64, once: f64| {
        let flight = Flight {
            parts: stack(4, 1e9),
            legs: false,
            place: Place::new(V3::new(0.6, -0.5, 0.4).normalize()),
            relief: Relief { slope: (0.0, 0.0), rough: 0.3 },
            height,
            velocity: V3::new(speed, 0.0, 0.0),
            rotation: Q::from_rotation_arc(V3::Y, Place::new(V3::new(0.6, -0.5, 0.4).normalize()).axes[0]),
            spin: V3::ZERO,
            steps: 1,
        };
        let mut most = 0;
        with_once(once, || flight.fly(|world, v, _| {
            assert!(world.contacts(v).is_empty(), "it passes over");
            most = most.max(world.contact_work(v));
        }));
        most
    };
    for height in [2.0, 4.0, 10.0] {
        let by_speed = [300.0, 600.0, 1200.0, 2400.0].map(|v| work(v, height, ONCE.get()));
        let all = work(600.0, height, f64::INFINITY);
        println!("{height} m up, 300 to 2400 m/s: {by_speed:?}; going through all in reach at 600: {all}");
        // (Clear of the ground a step looks at none of it: against no less
        // than each of the craft's 96 corners once a look.)
        assert!(by_speed[3] <= 8 * by_speed[0].max(16 * 96), "{height} m up: {by_speed:?}");
        assert!(100 * by_speed[1] < all, "{height} m up: {} of {all}", by_speed[1]);
    }
}
