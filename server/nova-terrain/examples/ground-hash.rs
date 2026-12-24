//! One number for each thing a planet's ground is made of (its heights, what a
//! coarse spacing leaves out of them, its materials, its zones, its patches
//! with what hangs from their sides, their reliefs), over many places, from
//! the finest spacing to the coarsest: whether a change moved it. And one for
//! each of its caves, with the patches of every level over its opening.
//!
//! No values are kept: they say only whether two versions differ. To compare
//! two, build this very file against each and compare what they print:
//!
//! ```text
//! mkdir -p target/base && git archive <commit> Cargo.toml Cargo.lock server tools | tar x -C target/base
//! cp server/nova-terrain/examples/ground-hash.rs target/base/server/nova-terrain/examples/
//! (cd target/base && cargo build --release -p nova-terrain --example ground-hash)
//! cargo build --release -p nova-terrain --example ground-hash
//! diff <(target/base/target/release/examples/ground-hash) <(target/release/examples/ground-hash)
//! ```
//!
//! `ground-hash [places] [planet]`: 100,000 places unless told otherwise, and
//! every planet.
use nova_terrain::{math, recipe, PatchKey, PatchMesh, Terrain};

/// From finer than any patch to as coarse as the coarsest.
const SPACINGS_M: [f64; 6] = [0.0, 20.0, 300.0, 2_500.0, 20_000.0, 100_000.0];
const PATCHES: usize = 480;
const HANDS: usize = 16;
const PARTS: [&str; 6] = ["heights", "left out", "materials", "zones", "patches", "reliefs"];

struct Sum(u64);
impl Sum {
    fn new() -> Sum {
        Sum(0xcbf2_9ce4_8422_2325)
    }
    fn take(&mut self, b: u64) {
        self.0 = (self.0 ^ b).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
    }
    fn mesh(&mut self, m: &PatchMesh) {
        m.centre.iter().for_each(|c| self.take(c.to_bits()));
        for v in [&m.positions, &m.normals, &m.morph, &m.morph_normals] {
            v.iter().flatten().for_each(|c| self.take(c.to_bits() as u64));
        }
        m.material.iter().flatten().for_each(|c| self.take(c.to_bits() as u64));
        m.triangles.iter().flatten().for_each(|i| self.take(*i as u64));
        [m.bounds_m, m.error_m].iter().for_each(|c| self.take(c.to_bits() as u64));
    }
    fn patch(&mut self, t: &Terrain, key: PatchKey) {
        let m = t.patch(key);
        self.mesh(&m);
        t.drops(key, &m).iter().flatten().for_each(|d| self.take(d.to_bits() as u64));
    }
}

/// The `i`th of `n` directions spread evenly over the sphere.
fn place(i: usize, n: usize) -> math::V {
    let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
    let (s, (c, d)) = ((1.0 - z * z).sqrt(), math::turn(2.399_963_229 * i as f64 / std::f64::consts::TAU));
    math::normalize([s * c, s * d, z])
}

/// One hand's share of a planet's places and patches.
fn share(t: &Terrain, hand: usize, places: usize) -> [u64; PARTS.len()] {
    let mut h = std::array::from_fn::<_, { PARTS.len() }, _>(|_| Sum::new());
    for d in (hand..places).step_by(HANDS).map(|i| place(i, places)) {
        for spacing in SPACINGS_M {
            let g = t.sample(d, spacing);
            h[0].take(g.height_m.to_bits());
            h[1].take(g.omitted_m.to_bits());
            g.material.iter().for_each(|m| h[2].take(m.to_bits() as u64));
            h[3].take(g.zone as u64);
        }
    }
    // Every level, each over the whole planet.
    let levels = t.planet().max_level as usize + 1;
    for i in (hand..PATCHES).step_by(HANDS) {
        let key = PatchKey::containing(place(i, PATCHES), (i / HANDS % levels) as u8);
        h[4].patch(t, key);
        for x in t.relief(key) {
            x.lean.iter().chain(&x.colour).chain([&x.rock]).for_each(|c| h[5].take(c.to_bits() as u64));
        }
    }
    h.map(|s| s.0)
}

fn main() {
    let places = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(100_000usize);
    let only = std::env::args().nth(2);
    for planet in recipe::all().into_iter().filter(|p| only.as_ref().is_none_or(|n| n == p.name)) {
        let name = planet.name;
        let t = Terrain::new(planet, Vec::new());
        let sums: Vec<_> = std::thread::scope(|s| {
            let hands: Vec<_> = (0..HANDS).map(|w| { let t = &t; s.spawn(move || share(t, w, places)) }).collect();
            hands.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for (k, part) in PARTS.iter().enumerate() {
            println!("{name}: {part} {:016x}", sums.iter().fold(0u64, |a, s| a.rotate_left(7) ^ s[k]));
        }
        for (i, v) in t.volumes().iter().enumerate() {
            let (mut cave, mut over) = (Sum::new(), Sum::new());
            cave.mesh(&t.volume_mesh(i));
            for level in 0..=t.planet().max_level {
                let key = PatchKey::containing(v.opening, level);
                over.patch(&t, key);
                if level > 8 {
                    nova_terrain::Side::ALL.into_iter().for_each(|s| over.patch(&t, key.neighbour(s)));
                }
            }
            println!("{name}'s cave {i}: {:016x}, the ground over its opening {:016x}", cave.0, over.0);
        }
    }
}
