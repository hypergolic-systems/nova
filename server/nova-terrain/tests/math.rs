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
#[test]
fn gullies_are_continuous_and_within_their_depth() {
    let up = [0.0, 0.0, 1.0];
    for p in places().map(|p| scale(p, 40.0)) {
        let cut = |p: V| Detail::new(0.0).erode(3, p, up, [0.5, 0.2, 0.0], 400.0, 5, 0.12).0;
        let most: f64 = (0..5).map(|i| 0.12 * 400.0 * 0.5f64.powi(i)).sum();
        assert!(cut(p).abs() <= most);
        assert!((cut(p) - cut(add(p, [1e-6, 1e-6, 0.0]))).abs() < 1e-3, "a jump at {p:?}");
    }
}
