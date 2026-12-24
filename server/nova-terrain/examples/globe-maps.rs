//! A planet's globe maps as pictures, and how long they took.
//!
//!   globe-maps <planet> <width> <threads> <out prefix>

use std::time::Instant;

use nova_terrain::{recipe, Terrain};

fn save(path: &str, w: usize, pixels: impl Fn(usize) -> [u8; 3]) {
    let h = w / 2;
    let bytes: Vec<u8> = (0..h).rev().flat_map(|j| (0..w).map(move |i| j * w + i)).flat_map(pixels).collect();
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&bytes).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = Terrain::new(recipe::by_name(&a[0]).expect("a planet"), Vec::new());
    let start = Instant::now();
    let g = t.bake(a[1].parse().unwrap(), a[2].parse().unwrap());
    println!("{} {} on {}: {:.2} s, {:.0} m a pixel", a[0], g.width, a[2], start.elapsed().as_secs_f64(), g.pixel_m(t.planet().radius_m));
    if let Some(out) = a.get(3) {
        save(&format!("{out}-colour.png"), g.width, |i| [g.colour[i][0], g.colour[i][1], g.colour[i][2]]);
        save(&format!("{out}-normal.png"), g.width, |i| [g.normal[i][0], g.normal[i][1], 255]);
    }
}
