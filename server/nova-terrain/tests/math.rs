//! What holds of the noise the ground is made with.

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
        let cut = |p: V| Detail::new(0.0).erode(3, p, up, f(p).g, 3_800.0, 5, 0.12).0;
        for i in 0..200 {
            let p = [i as f64 * 613.0 - 60_000.0, i as f64 * 97.0 - 9_000.0, 40.0];
            let p = if name == "cones" { scale(p, 0.06) } else { p };
            assert!(cut(p).abs() <= most, "{name} at {p:?}");
            assert!(leap(p, cut) <= 0.01, "{name}: a leap of {} m by {p:?}", leap(p, cut));
        }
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
