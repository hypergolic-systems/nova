//! What holds of the noise the ground is made with.

use nova_terrain::landform::{horn, CraterLaw, Peaks};
use nova_terrain::math::*;

fn places() -> impl Iterator<Item = V> {
    (0..3000).map(|i| {
        let x = i as f64 * 0.377 - 500.0;
        [x, 0.61 * x + 3.1, -0.83 * x + 0.2]
    })
}
fn gradient_agrees(name: &str, f: impl Fn(V) -> Field, scale_m: f64) {
    for p in places().map(|p| scale(p, scale_m)) {
        let here = f(p);
        for k in 0..3 {
            let e = scale_m * 1e-5;
            let (mut a, mut b) = (p, p);
            a[k] -= e;
            b[k] += e;
            let rise = (f(b).v - f(a).v) / (2.0 * e);
            // A crease within the step has no slope to agree with.
            let bend = (f(b).v + f(a).v - 2.0 * here.v).abs() / e;
            assert!((rise - here.g[k]).abs() * scale_m < 1e-3 + 2.0 * bend * scale_m, "{name} at {p:?}: rises {rise}, says {}", here.g[k]);
        }
    }
}

#[test]
fn a_fields_gradient_is_how_it_rises() {
    gradient_agrees("noise", |p| noise_field(5, p), 1.0);
    gradient_agrees("mask", |p| mask_field(5, p, 40.0, 5, 0.5), 40.0);
    gradient_agrees("ranges", |p| ranges(5, p, 40.0, 3), 40.0);
    gradient_agrees("step", |p| mask_field(5, p, 40.0, 3, 0.5).step(-0.2, 0.3), 40.0);
    gradient_agrees("warped", |p| { let w = warp_field(9, p, 60.0, 20.0, 2); w.back(mask_field(5, w.at, 40.0, 3, 0.5)) }, 40.0);
}
#[test]
fn a_field_is_the_same_noise() {
    for p in places() {
        assert!((noise_field(3, p).v - noise(3, p)).abs() < 1e-12);
    }
}
#[test]
fn sines_are_sines() {
    for i in -4000..4000 {
        let t = i as f64 * 0.00137;
        assert!((sin_turns(t) - (t * std::f64::consts::TAU).sin()).abs() < 1e-6);
    }
}
/// Walks from `p`, halving each steep step until what rises is a leap.
fn leap(p: V, f: impl Fn(V) -> f64) -> f64 {
    let at = |m: f64| add(p, [0.8 * m, 0.6 * m, 0.0]);
    let mut worst = 0f64;
    for i in 0..200 {
        let (mut a, mut b) = (i as f64 * 2.0, i as f64 * 2.0 + 2.0);
        while b - a > 1e-6 && (f(at(b)) - f(at(a))).abs() > 0.01 {
            let m = 0.5 * (a + b);
            if (f(at(m)) - f(at(a))).abs() > (f(at(b)) - f(at(m))).abs() { b = m } else { a = m }
        }
        worst = worst.max((f(at(b)) - f(at(a))).abs());
    }
    worst
}
#[test]
fn gullies_are_continuous_and_within_their_depth() {
    let up = [0.0, 0.0, 1.0];
    let most: f64 = (0..5).map(|i| 0.12 * 3_800.0 * 0.5f64.powi(i)).sum();
    let ground: [(&str, fn(V) -> Field); 5] = [
        ("a plane", |_| Field { v: 0.0, g: [0.5, 0.2, 0.0] }),
        ("hills", |p| mask_field(5, p, 9_000.0, 3, 0.5) * 2_000.0),
        ("ranges", |p| ranges(5, p, 38_000.0, 4) * 4_300.0),
        ("hills over a plain", |p| (mask_field(5, p, 9_000.0, 2, 0.5) * 2_000.0).over(Field::flat(100.0), 60.0)),
        ("cones", |p| {
            let mut cones = Highest::default();
            for x in [-3_000.0, 0.0, 3_000.0] {
                let q = sub(p, [x, 0.0, 0.0]);
                let far = (dot(q, q) + 1e4).sqrt();
                cones.add(Field { v: far, g: scale(q, 1.0 / far) }.step(4_000.0, 500.0) * 1_500.0);
            }
            cones.get()
        }),
    ];
    for (name, f) in ground {
        let cut = |p: V| Detail::new(0.0).erode(3, p, up, f(p).g, 0.0, 3_800.0, 5, 0.12).0;
        for i in 0..200 {
            let p = [i as f64 * 613.0 - 60_000.0, i as f64 * 97.0 - 9_000.0, 40.0];
            let p = if name == "cones" { scale(p, 0.06) } else { p };
            assert!(cut(p).abs() <= most, "{name} at {p:?}");
            assert!(leap(p, cut) <= 0.01, "{name}: a leap of {} m by {p:?}", leap(p, cut));
        }
    }
}

/// Gullies follow the slope. Where it turns about within less than their
/// width, as on a sharp ridge, a top or a pass, they would stand as walls and
/// teeth. So wherever one is, its sides are not much steeper than on a plane.
/// Each ground is searched uphill for its steepest side, as the few worst
/// places are what a player sees.
#[test]
fn gullies_do_not_tear_the_ridges_they_run_from() {
    const R: f64 = 600_000.0;
    let centre = direction(10.0, 20.0);
    let (east, north) = (normalize(cross([0.0, 0.0, 1.0], centre)), normalize(cross(centre, cross([0.0, 0.0, 1.0], centre))));
    let law = CraterLaw { complex_m: 7_000.0, wear: 0.8 };
    let peaks = |p: V, h: u64, tops: &[(f64, f64)]| {
        let mut all = Peaks::default();
        for &(x, height_m) in tops {
            all.add(horn(p, normalize(add(scale(centre, R), scale(east, x))), R, 9_000.0, height_m, h), 0.0, &Detail::new(0.0));
        }
        let (up, bend) = all.get();
        (up.g, bend)
    };
    // A slope, and how fast it turns about: a crater's does so slowly enough
    // by itself.
    type Ground<'a> = Box<dyn Fn(V, u64) -> (V, f64) + 'a>;
    let grounds: [(&str, f64, Ground); 5] = [
        ("a plane", 8_000.0, Box::new(|_, h| (scale(east, 0.3 * h as f64), 0.0))),
        ("a horn", 8_000.0, Box::new(|p, h| peaks(p, h, &[(0.0, 4_000.0)]))),
        ("ranges", 60_000.0, Box::new(|p, h| {
            let (ridge, bend) = bent_ranges(h, p, 58_000.0, 4);
            (scale(ridge.g, 3_600.0), 3_600.0 * bend)
        })),
        ("two peaks", 6_000.0, Box::new(|p, h| peaks(p, h, &[(-4_000.0, 3_000.0), (4_000.0, 2_500.0)]))),
        ("a crater's rim", 2_200.0, Box::new(|p, h| (law.at(p, centre, R, 2_000.0, 0.2, h).0.g, 0.0))),
    ];
    let (depth, wide_m) = (0.12, 3_800.0);
    let mut plane = 0.0;
    for (name, wide, ground) in &grounds {
        let mut worst = (0.0, 0);
        for i in 0..1_500u64 {
            // One size of gully, by a ridge that has many.
            let cut = |x: f64, y: f64| {
                let p = scale(normalize(add(scale(centre, R), add(scale(east, x), scale(north, y)))), R);
                let (slope, bend) = ground(p, i % 7);
                Detail::new(0.0).erode(3, p, normalize(p), slope, bend, wide_m, 1, depth).0
            };
            let e = wide_m / 128.0;
            let side = |x: f64, y: f64| (cut(x + e, y) - cut(x - e, y)).hypot(cut(x, y + e) - cut(x, y - e)) / (2.0 * e);
            let (mut x, mut y) = ((2.0 * unit(i, 1) - 1.0) * wide, (2.0 * unit(i, 2) - 1.0) * wide);
            let (mut most, mut step, mut k) = (side(x, y), 600.0, 0);
            while step > 4.0 {
                let to = (0..8).find_map(|_| {
                    k += 1;
                    let (a, b) = (x + step * (2.0 * unit(i, 2 * k + 1) - 1.0), y + step * (2.0 * unit(i, 2 * k + 2) - 1.0));
                    let s = side(a, b);
                    (s > most).then_some((a, b, s))
                });
                match to {
                    Some(to) => (x, y, most) = to,
                    None => step *= 0.6,
                }
            }
            if most > worst.0 {
                worst = (most, i);
            }
        }
        println!("{name}: the steepest side {:.2}, from {}", worst.0, worst.1);
        if *name == "a plane" {
            plane = worst.0;
        }
        assert!(worst.0 < 1.5 * plane, "{name}: a gully's side of {:.2}, from {}; a plane's are {plane:.2} at most", worst.0, worst.1);
    }
}
#[test]
fn a_crease_is_filled_only_where_it_is() {
    for i in -300..300 {
        let (a, b) = (Field::flat(i as f64 * 0.1), Field::flat(3.0));
        let (over, under) = (a.over(b, 4.0).v, a.under(b, 4.0).v);
        assert!(over >= a.v.max(b.v) - 1e-9 && over <= a.v.max(b.v) + 1.0 && under <= a.v.min(b.v) + 1e-9 && under >= a.v.min(b.v) - 1.0);
        if (a.v - b.v).abs() >= 4.0 {
            assert!((over - a.v.max(b.v)).abs() + (under - a.v.min(b.v)).abs() < 1e-9);
        }
    }
    gradient_agrees("over", |p| mask_field(5, p, 40.0, 3, 0.5).over(mask_field(6, p, 30.0, 3, 0.5), 0.2), 40.0);
    gradient_agrees("rounded", |p| mask_field(5, p, 40.0, 3, 0.5).rounded(0.1), 40.0);
}

/// Calls in `code` of what `std` takes from the platform, or may work out
/// otherwise there, with the line each is on: `x.sin()` or `f64::sin`,
/// however it is split over lines.
fn platforms_own(code: &str) -> Vec<(usize, &'static str)> {
    const THEIRS: [&str; 29] = [
        "hypot", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sin_cos", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "exp", "exp2", "exp_m1", "ln", "ln_1p", "log", "log2",
        "log10", "powf", "powi", "cbrt", "gamma", "ln_gamma", "mul_add",
    ];
    // Without its tests and what is said about it, the lines kept.
    let code = code.split("#[cfg(test)]\nmod ").next().unwrap();
    let code: Vec<&str> = code.lines().map(|l| l.split("//").next().unwrap()).collect();
    let code = code.join("\n");
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    for name in THEIRS {
        for (at, _) in code.match_indices(name) {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            if before.ends_with(is_word) || after.starts_with(is_word) {
                continue;
            }
            let before = before.trim_end();
            let method = before.ends_with('.') && after.trim_start().starts_with('(');
            let path = before.strip_suffix("::").map(|b| b.trim_end().trim_end_matches('>').trim_end());
            if method || path.is_some_and(|b| b.ends_with("f64") || b.ends_with("f32")) {
                found.push((before.lines().count().max(1), name));
            }
        }
    }
    found
}
#[test]
fn the_platforms_functions_are_found_however_they_are_called() {
    for code in ["x.sin()", "x\n    .sin()", "x.\n    sin\n(1.0)", "f64::sin(x)", "f64::\n sin(x)", "map(f32::exp)", "<f64>::powi(x, 2)", "a.mul_add(b, c)"] {
        assert_eq!(platforms_own(code).len(), 1, "{code}");
    }
    for code in ["libm::sin(x)", "// x.sin()", "x.sine()", "self.sin", "let sin = 1.0;", "a_sin(x)", "#[cfg(test)]\nmod tests { x.sin() }"] {
        assert_eq!(platforms_own(code), [], "{code}");
    }
    assert_eq!(platforms_own("a\n\nb.exp()"), [(3, "exp")]);
}
/// The server and KSP make the same ground on different machines, so nothing
/// here may ask `std` for what it takes from the platform: `libm` has it. Nor
/// may what hands the ground to KSP.
#[test]
fn no_function_is_the_platforms_own() {
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
            if f.is_dir() { files(&f, out) } else { out.push(f) }
        }
    }
    let mut found = Vec::new();
    for of in ["src", "../nova-terrain-ffi/src"] {
        let mut all = Vec::new();
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(of), &mut all);
        assert!(!all.is_empty(), "nothing in {of}");
        for f in all {
            found.extend(platforms_own(&std::fs::read_to_string(&f).unwrap()).into_iter().map(|(line, name)| format!("{}:{line}: {name}", f.display())));
        }
    }
    assert!(found.is_empty(), "libm's instead:\n{}", found.join("\n"));
}
