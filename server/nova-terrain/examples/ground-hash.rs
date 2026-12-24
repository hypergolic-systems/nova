//! One number for each planet's ground, its heights and what it is made of
//! over some hundred thousand places: whether a change moved it. And one for
//! each of its caves, with the patches of every level over its opening and
//! what hangs from their sides.
use nova_terrain::{recipe, PatchKey, PatchMesh, Terrain};

fn of_mesh(h: &mut u64, m: &PatchMesh) {
    let mut take = |b: u64| *h = (*h ^ b).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
    m.centre.iter().for_each(|c| take(c.to_bits()));
    for v in [&m.positions, &m.normals, &m.morph, &m.morph_normals] {
        v.iter().flatten().for_each(|c| take(c.to_bits() as u64));
    }
    m.material.iter().flatten().for_each(|c| take(c.to_bits() as u64));
    m.triangles.iter().flatten().for_each(|i| take(*i as u64));
    [m.bounds_m, m.error_m].iter().for_each(|c| take(c.to_bits() as u64));
}

fn main() {
    let every = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(200_000usize);
    for planet in recipe::all() {
        let name = planet.name;
        let t = Terrain::new(planet, Vec::new());
        let sums: Vec<[u64; 2]> = std::thread::scope(|s| {
            let hands: Vec<_> = (0..16).map(|w| { let t = &t; s.spawn(move || {
                let mut h = [0xcbf2_9ce4_8422_2325u64; 2];
                for i in (w..every).step_by(16) {
                    let z = 1.0 - 2.0 * (i as f64 + 0.5) / every as f64;
                    let (s, a) = ((1.0 - z * z).sqrt(), 2.399_963_229 * i as f64);
                    let at = [s * nova_terrain::math::turn(a / std::f64::consts::TAU).0, s * nova_terrain::math::turn(a / std::f64::consts::TAU).1, z];
                    let l = nova_terrain::math::normalize(at);
                    let g = t.sample(l, [0.0, 20.0, 300.0][i / 16 % 3]);
                    let mut take = |k: usize, b: u64| h[k] = (h[k] ^ b).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
                    take(0, g.height_m.to_bits());
                    take(0, g.omitted_m.to_bits());
                    g.material.iter().for_each(|m| take(1, m.to_bits() as u64));
                }
                h
            }) }).collect();
            hands.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let all = |k: usize| sums.iter().fold(0u64, |a, s| a.rotate_left(7) ^ s[k]);
        println!("{name}: heights {:016x}, materials {:016x}", all(0), all(1));
        for (i, v) in t.volumes().iter().enumerate() {
            let (mut cave, mut over) = (0xcbf2_9ce4_8422_2325u64, 0xcbf2_9ce4_8422_2325u64);
            of_mesh(&mut cave, &t.volume_mesh(i));
            for level in 0..=t.planet().max_level {
                let key = PatchKey::containing(v.opening, level);
                let mut keys = vec![key];
                if level > 8 {
                    keys.extend(nova_terrain::Side::ALL.map(|s| key.neighbour(s)));
                }
                for k in keys {
                    let m = t.patch(k);
                    of_mesh(&mut over, &m);
                    t.drops(k, &m).iter().flatten().for_each(|d| over = (over ^ d.to_bits() as u64).wrapping_mul(0x0100_0000_01b3).rotate_left(5));
                }
            }
            println!("{name}'s cave {i}: {cave:016x}, the ground over its opening {over:016x}");
        }
    }
}
