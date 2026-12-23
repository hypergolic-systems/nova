//! Heights over a square, m, single precision, for a look at how rough the
//! ground is at each scale: <planet> <lat> <lon> <places a side> <m apart> <file>.
use nova_terrain::{math::direction, recipe, Terrain};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize| a[i].parse::<f64>().expect("a number");
    let t = Terrain::new(recipe::by_name(&a[0]).expect("a planet"), Vec::new());
    let (lat, lon, side, step) = (n(1), n(2), n(3) as usize, n(4));
    let degrees = step / t.planet().radius_m * 180.0 / std::f64::consts::PI;
    let rows: Vec<Vec<f32>> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..16).map(|w| { let t = &t; s.spawn(move || (w..side).step_by(16).map(|j| (j, (0..side).map(|i| t.height(direction(lat + (j as f64 - side as f64 / 2.0) * degrees, lon + (i as f64 - side as f64 / 2.0) * degrees)) as f32).collect::<Vec<f32>>())).collect::<Vec<_>>()) }).collect();
        let mut all: Vec<_> = hands.into_iter().flat_map(|h| h.join().unwrap()).collect();
        all.sort_by_key(|r| r.0);
        all.into_iter().map(|r| r.1).collect()
    });
    std::fs::write(&a[5], rows.concat().iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
}
