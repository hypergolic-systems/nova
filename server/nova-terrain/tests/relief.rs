//! What holds of a patch's relief, whatever the recipe.

use nova_terrain::math::{add, cross, direction, dot, length, scale, sub};
use nova_terrain::{recipe, PatchKey, Side, Terrain, Texel, BORDER, CELLS, INNER, TEXELS};

/// Patches of a few sizes in unlike country: the space centre's, the hills
/// and mountains beyond, and some spread over the planet.
fn patches(t: &Terrain) -> Vec<PatchKey> {
    let finest = (0..=t.planet().max_level).rev().find(|l| t.has_relief(*l)).unwrap();
    let mut out = Vec::new();
    for (lat, lon) in [(-0.1, -74.6), (-0.3, -75.6), (1.5, -78.0), (43.0, 12.0), (-61.0, 140.0)] {
        for level in [4, 7, 9, finest] {
            out.push(PatchKey::containing(direction(lat, lon), level));
        }
    }
    out
}
fn terrains() -> Vec<Terrain> {
    recipe::all().into_iter().map(|p| Terrain::new(p, Vec::new())).collect()
}
fn normal(key: PatchKey, t: &Texel) -> [f64; 3] {
    let [x, y, up] = key.axes();
    let [a, b] = t.lean.map(|l| l as f64);
    add(add(scale(x, a), scale(y, b)), scale(up, (1.0 - a * a - b * b).max(0.0).sqrt()))
}
/// The place of a texel's middle, in the patch's cells.
fn place(i: usize) -> f64 {
    (i as f64 + 0.5 - BORDER as f64) * CELLS as f64 / INNER as f64
}

#[test]
fn a_relief_is_a_slope_a_colour_and_a_share() {
    for t in terrains() {
        for key in patches(&t) {
            let relief = t.relief(key);
            assert_eq!(relief.len(), TEXELS * TEXELS);
            for r in relief {
                let [a, b] = r.lean;
                assert!(a * a + b * b <= 1.0 + 1e-5, "{} {key:?}: leans {a}, {b}", t.planet().name);
                assert!(r.colour.iter().all(|c| (0.0..=1.0).contains(c)), "{} {key:?}: {:?}", t.planet().name, r.colour);
                assert!((-1e-5..=1.0 + 1e-5).contains(&r.rock), "{} {key:?}: rock {}", t.planet().name, r.rock);
            }
        }
    }
}

/// It is filled in between in part, so it is the ground's not to the bit; but
/// what differs is little beside what it shows.
#[test]
fn a_relief_leans_as_the_ground_does() {
    for t in terrains() {
        let (mut off, mut all) = (0.0, 0.0);
        for key in patches(&t) {
            let spacing = (t.spacing(key.level) * CELLS as f64 / INNER as f64).max(t.spacing(t.planet().max_level));
            let relief = t.relief(key);
            let step = CELLS as f64 / INNER as f64;
            let at = |x: f64, y: f64| {
                let d = key.between(x, y);
                scale(d, t.planet().radius_m + t.sample(d, spacing).height_m)
            };
            for k in 0..150 {
                let (i, j) = (BORDER + k * 37 % INNER, BORDER + k * 53 % INNER);
                let (x, y) = (place(i), place(j));
                let n = cross(sub(at(x, y + step), at(x, y - step)), sub(at(x + step, y), at(x - step, y)));
                let n = scale(n, 1.0 / length(n));
                let up = key.between(x, y);
                let lean = |n: [f64; 3]| sub(n, scale(up, dot(n, up)));
                off += length(sub(normal(key, &relief[j * TEXELS + i]), n)).powi(2);
                all += length(lean(n)).powi(2);
            }
        }
        let share = (off / all).sqrt();
        println!("{}: {share:.3} of the slopes is off", t.planet().name);
        assert!(share < 0.25, "{}: a relief's slopes are {share} off the ground's", t.planet().name);
    }
}

/// Where one patch ends its neighbour's relief goes on: the border of one has
/// what the other has there.
#[test]
fn neighbours_agree_about_the_ground_between_them() {
    for t in terrains() {
        let (mut off, mut all, mut hue) = (0.0, 0.0, 0.0);
        let mut n = 0.0;
        for key in patches(&t) {
            let next = key.neighbour(Side::XPlus);
            if next.face != key.face {
                continue;
            }
            let (a, b) = (t.relief(key), t.relief(next));
            for j in BORDER..TEXELS - BORDER {
                for i in 0..2 * BORDER {
                    let (p, q) = (&a[j * TEXELS + INNER + i], &b[j * TEXELS + i]);
                    let (u, v) = (normal(key, p), normal(next, q));
                    let up = key.between(place(INNER + i), place(j));
                    off += length(sub(u, v)).powi(2);
                    all += 1.0 - dot(u, up).powi(2);
                    hue += (0..3).map(|c| (p.colour[c] - q.colour[c]).abs() as f64).sum::<f64>() / 3.0;
                    n += 1.0;
                }
            }
        }
        let share = (off / all).sqrt();
        println!("{}: slopes {share:.3}, colour {:.4}", t.planet().name, hue / n);
        assert!(share < 0.25, "{}: neighbours' slopes differ by {share} of themselves", t.planet().name);
        assert!(hue / n < 0.01, "{}: neighbours' colours differ by {}", t.planet().name, hue / n);
    }
}
