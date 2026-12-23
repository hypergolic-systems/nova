//! One number for each planet's ground, its heights and what it is made of
//! over some hundred thousand places: whether a change moved it.
use nova_terrain::{recipe, Terrain};
fn main() {
    let every = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(200_000usize);
    for name in ["Kerbin", "Mun", "Duna"] {
        let t = Terrain::new(recipe::by_name(name).unwrap(), Vec::new());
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
    }
}
