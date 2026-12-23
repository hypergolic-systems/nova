//! What a patch's relief costs: milliseconds of one thread, over a planet.
use nova_terrain::{recipe, PatchKey, Terrain};
fn main() {
    for name in ["Kerbin", "Mun", "Duna"] {
        let t = Terrain::new(recipe::by_name(name).unwrap(), Vec::new());
        println!("{name}: ms a patch, its mesh and its relief");
        for level in [2, 5, 7, 8, 9, 10, 11, 12].into_iter().filter(|l| t.has_relief(*l)) {
            let n = 12;
            let mut sums = [0.0; 2];
            for i in 0..n {
                let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
                let (a, s) = (2.399_963 * i as f64, (1.0 - z * z).sqrt());
                let k = PatchKey::containing([s * a.cos(), s * a.sin(), z], level);
                for (sum, f) in sums.iter_mut().zip([&(|| drop(std::hint::black_box(t.patch(k)))) as &dyn Fn(), &|| drop(std::hint::black_box(t.relief(k)))]) {
                    *sum += (0..2).map(|_| { let s = std::time::Instant::now(); f(); s.elapsed().as_secs_f64() * 1e3 }).fold(f64::MAX, f64::min);
                }
            }
            println!("  level {level:2}: {:6.2} {:6.2}", sums[0] / n as f64, sums[1] / n as f64);
        }
    }
}
