//! A planet's baked globe lit as KSP lights its own: in gamma space, the Sun
//! at 0.9, no relief but the normal map's, with stock's rim where there is
//! air. For judging what the tracking station will show, without KSP.
//!
//!   globe-view <planet> <map width> <threads> <out.png> <lat,lon,sun> ...
//!
//! draws one globe a view, side by side: over `lat`, `lon`, with the Sun
//! `sun` degrees east of there. Prints each disc's mean colour (inner 84 % of
//! its radius), as `task-7c` measured KSP's.

use nova_terrain::math::{add, cross, dot, normalize, scale, smoothstep, V};
use nova_terrain::{math, recipe, Terrain};

const SIZE: usize = 640;
const SUN: f64 = 0.9;
/// What the night side keeps, as KSP's pictures have it.
const NIGHT: f64 = 0.17;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = Terrain::new(recipe::by_name(&a[0]).expect("a planet"), Vec::new());
    let g = t.bake(a[1].parse().unwrap(), a[2].parse().unwrap());
    let views: Vec<Vec<f64>> = a[4..].iter().map(|v| v.split(',').map(|n| n.parse().unwrap()).collect()).collect();
    let rim: [f64; 3] = match a[0].as_str() {
        "Kerbin" => [0.42, 0.68, 0.86],
        "Duna" => [0.16, 0.10, 0.08],
        _ => [0.0; 3],
    };
    let mut out = vec![0u8; SIZE * SIZE * 3 * views.len()];
    for (k, v) in views.iter().enumerate() {
        let up = math::direction(v[0], v[1]);
        let east = normalize(cross([0.0, 0.0, 1.0], up));
        let north = cross(up, east);
        let sun = math::direction(0.0, v[1] + v[2]);
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                // Four samples a pixel.
                let mut shown = [0.0; 3];
                for s in 0..4 {
                    let at = |i: usize, o: f64| ((i as f64 + o) / SIZE as f64 * 2.0 - 1.0) * 1.04;
                    let (px, py) = (at(x, 0.25 + 0.5 * (s % 2) as f64), -at(y, 0.25 + 0.5 * (s / 2) as f64));
                    let r2 = px * px + py * py;
                    if r2 >= 1.0 {
                        continue;
                    }
                    let nv = (1.0 - r2).sqrt();
                    let d: V = add(add(scale(east, px), scale(north, py)), scale(up, nv));
                    let (lat, lon) = (libm::asin(d[2].clamp(-1.0, 1.0)), libm::atan2(d[1], d[0]));
                    let h = g.width / 2;
                    let i = (((lon / std::f64::consts::TAU + 0.5) * g.width as f64) as usize).min(g.width - 1);
                    let j = (((lat / std::f64::consts::PI + 0.5) * h as f64) as usize).min(h - 1);
                    let (c, m) = (g.colour[j * g.width + i], g.normal[j * g.width + i]);
                    let lean = m.map(|b| b as f64 / 127.5 - 1.0);
                    let e = normalize([-d[1], d[0], 0.0]);
                    let upright = (1.0 - lean[0] * lean[0] - lean[1] * lean[1]).max(0.0).sqrt();
                    let normal = add(add(scale(e, lean[0]), scale(cross(d, e), lean[1])), scale(d, upright));
                    let light = NIGHT + SUN * dot(normal, sun).max(0.0);
                    let day = smoothstep(-0.1, 0.5, dot(d, sun));
                    let edge = libm::pow(1.0 - nv, 2.6) * day;
                    for q in 0..3 {
                        shown[q] += (c[q] as f64 * light + 255.0 * rim[q] * edge).min(255.0) * 0.25;
                    }
                }
                let o = (y * SIZE * views.len() + k * SIZE + x) * 3;
                for q in 0..3 {
                    out[o + q] = shown[q] as u8;
                }
                let f = |i: usize| (i as f64 + 0.5) / SIZE as f64 * 2.08 - 1.04;
                if f(x) * f(x) + f(y) * f(y) < 0.84 * 0.84 {
                    n += 1.0;
                    for q in 0..3 {
                        sum[q] += shown[q];
                    }
                }
            }
        }
        println!("{} {:?}: {:.0} {:.0} {:.0}", a[0], v, sum[0] / n, sum[1] / n, sum[2] / n);
    }
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(&a[3]).unwrap()), (SIZE * views.len()) as u32, SIZE as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&out).unwrap();
}
