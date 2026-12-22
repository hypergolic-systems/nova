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
    gradient_agrees("ranges", |p| ranges(5, p, 40.0, 3, 0.03), 40.0);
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
        ("ranges", |p| ranges(5, p, 38_000.0, 4, 0.03) * 4_300.0),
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
        let cut = |p: V| Detail::new(0.0).erode(3, p, up, f(p).g, 3_800.0, 5, 0.12).0;
        for i in 0..200 {
            let p = [i as f64 * 613.0 - 60_000.0, i as f64 * 97.0 - 9_000.0, 40.0];
            let p = if name == "cones" { scale(p, 0.06) } else { p };
            assert!(cut(p).abs() <= most, "{name} at {p:?}");
            assert!(leap(p, cut) <= 0.01, "{name}: a leap of {} m by {p:?}", leap(p, cut));
        }
    }
}
/// Where the slope of the ground turns over within a few metres, as on a sharp
/// ridge, gullies that follow it would leave one side for the other as fast,
/// and the ridge be torn into walls and teeth. So the slope a landform says it
/// has turns over no faster than leaves the gullies' own sides about as steep
/// as on a plane.
#[test]
fn gullies_do_not_tear_the_ridges_they_run_from() {
    const R: f64 = 600_000.0;
    let centre = direction(10.0, 20.0);
    let (east, north) = (normalize(cross([0.0, 0.0, 1.0], centre)), normalize(cross(centre, cross([0.0, 0.0, 1.0], centre))));
    let law = CraterLaw { complex_m: 7_000.0, wear: 0.8 };
    type Ground<'a> = Box<dyn Fn(V, u64) -> V + 'a>;
    let grounds: [(&str, f64, Ground); 4] = [
        ("a horn", 8_000.0, Box::new(|p, h| horn(p, centre, R, 9_000.0, 4_000.0, h).g)),
        ("ranges", 60_000.0, Box::new(|p, h| scale(ranges(h, p, 58_000.0, 4, 0.11).g, 3_600.0))),
        ("two peaks", 6_000.0, Box::new(|p, h| {
            let mut both = Peaks::default();
            for (x, height_m) in [(-4_000.0, 3_000.0), (4_000.0, 2_500.0)] {
                both.add(horn(p, normalize(add(scale(centre, R), scale(east, x))), R, 9_000.0, height_m, h));
            }
            both.get().g
        })),
        ("a crater's rim", 2_200.0, Box::new(|p, h| law.at(p, centre, R, 2_000.0, 0.2, h).0.g)),
    ];
    let depth = 0.12;
    for (name, wide, slope) in &grounds {
        let (mut steep, mut worst) = (vec![], (0.0, 0));
        for i in 0..40_000u64 {
            let (x, y, way) = (unit(i, 1) - 0.5, unit(i, 2) - 0.5, unit(i, 3) * std::f64::consts::TAU);
            let p = scale(normalize(add(scale(centre, R), add(scale(east, 2.0 * x * wide), scale(north, 2.0 * y * wide)))), R);
            let q = add(p, add(scale(east, 2.0 * way.cos()), scale(north, 2.0 * way.sin())));
            // One size of gully, by a ridge that has many.
            let cut = |p: V| Detail::new(0.0).erode(3, p, normalize(p), slope(p, i % 7), 3_800.0, 1, depth).0;
            let s = (cut(q) - cut(p)).abs() / 2.0;
            if s > worst.0 {
                worst = (s, i);
            }
            steep.push(s);
        }
        steep.sort_by(f64::total_cmp);
        // On a plane a gully's side is about this steep at most, but by its crest.
        // (By a summit or a pass every way is down within a few metres; there
        // are few of those.)
        let side = depth * std::f64::consts::TAU;
        let most = steep[steep.len() * 999 / 1000];
        println!("{name}: {:.2} of 1000 {most:.2}, the worst {worst:?}", steep[steep.len() / 2]);
        assert!(most < 2.0 * side, "{name}: one in a thousand gully sides is steeper than {most}, the worst {worst:?}");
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
