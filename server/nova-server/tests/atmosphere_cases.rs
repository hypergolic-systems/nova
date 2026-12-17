//! The cases KSP's evaluation of the air is checked against (AERO-2, D29):
//! `tests/atmosphere-cases.txt` is what `nova_sim::Atmosphere` gives now,
//! for every shipped body, the fixture's Kerbin and tables a reader would
//! refuse, at every key, between keys and at the edges. `just aero-cases`
//! evaluates the same with `plugins/Nova.Client/Aero/Air.cs` and must agree.

use std::fmt::Write;
use std::path::PathBuf;

use nova_sim::{Atmosphere, FloatCurve, FloatCurveKey};

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/atmosphere-cases.txt")
}

/// Every altitude a table is checked at: each key's, the midpoint of each
/// segment, and the edges (below the surface, the surface, just under the
/// top, the top, above it, far above it, no altitude, both infinities).
fn altitudes(a: &Atmosphere) -> Vec<f64> {
    let mut xs = Vec::new();
    for c in [&a.pressure_curve_pa, &a.temperature_curve_k] {
        xs.extend(c.keys.iter().map(|k| k.time));
        xs.extend(c.keys.windows(2).map(|w| (w[0].time + w[1].time) / 2.0));
    }
    xs.extend([-1.0, 0.0, a.depth_m - 1e-9, a.depth_m, a.depth_m + 1.0, 1e9, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| a.to_bits() == b.to_bits());
    xs
}

/// The tables: every file in `data/Bodies`, the fixture's Kerbin, and
/// tables nothing read lets through but the evaluation must survive.
fn atmospheres() -> Vec<(String, Atmosphere)> {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let shipped = nova_server::catalog::Catalog::from_dirs(None, &[data]);
    let mut out: Vec<(String, Atmosphere)> = shipped.atmospheres().iter().map(|(n, a)| (n.clone(), a.clone())).collect();
    assert!(out.len() >= 6, "the shipped bodies: {:?}", shipped.atmospheres().keys());
    let fixture = nova_sim::fixtures::kerbin_atmosphere();
    out.push(("fixture-Kerbin".into(), fixture.clone()));

    out.push(("no-gas".into(), Atmosphere { molar_mass_kg_per_mol: 0.0, adiabatic_index: 0.0, ..fixture.clone() }));
    let mut disordered = fixture.clone();
    disordered.pressure_curve_pa.keys.swap(1, 3);
    disordered.temperature_curve_k.keys.swap(0, 2);
    out.push(("out-of-order".into(), disordered));
    let mut repeated = fixture.clone();
    repeated.pressure_curve_pa.keys[2].time = repeated.pressure_curve_pa.keys[1].time;
    repeated.temperature_curve_k.keys[3].time = repeated.temperature_curve_k.keys[2].time;
    out.push(("repeated-altitude".into(), repeated));
    let key = |time, value| FloatCurveKey { time, value, in_tangent: 0.0, out_tangent: 0.0 };
    out.push((
        "empty-and-single".into(),
        Atmosphere {
            pressure_curve_pa: FloatCurve::default(),
            temperature_curve_k: FloatCurve::new(vec![key(0.0, 250.0)]),
            ..fixture.clone()
        },
    ));
    out.push((
        "single-and-empty".into(),
        Atmosphere {
            pressure_curve_pa: FloatCurve::new(vec![key(0.0, 50_000.0)]),
            temperature_curve_k: FloatCurve::default(),
            ..fixture
        },
    ));
    out
}

fn write() -> String {
    let mut s = String::new();
    s.push_str("# nova atmosphere cases v1: written by server/nova-server/tests/atmosphere_cases.rs\n");
    s.push_str("# atmosphere <name> <depth_m> <molar_mass_kg_per_mol> <adiabatic_index> <pressure keys> <temperature keys>\n");
    s.push_str("# key <altitude_m> <value> <in_tangent> <out_tangent>        (the pressure keys, then the temperature keys)\n");
    s.push_str("# at <altitude_m> <pressure_pa> <temperature_k> <density_kg_m3> <speed_of_sound_m_s>\n");
    for (name, a) in atmospheres() {
        let (p, t) = (&a.pressure_curve_pa.keys, &a.temperature_curve_k.keys);
        writeln!(s, "atmosphere {name} {:?} {:?} {:?} {} {}", a.depth_m, a.molar_mass_kg_per_mol, a.adiabatic_index, p.len(), t.len()).unwrap();
        for k in p.iter().chain(t.iter()) {
            writeln!(s, "key {:?} {:?} {:?} {:?}", k.time, k.value, k.in_tangent, k.out_tangent).unwrap();
        }
        for x in altitudes(&a) {
            writeln!(
                s,
                "at {x:?} {:?} {:?} {:?} {:?}",
                a.pressure_pa(x),
                a.temperature_k(x),
                a.density_kg_m3(x),
                a.speed_of_sound_m_s(x)
            )
            .unwrap();
        }
    }
    s
}

/// AERO-2: the checked-in cases are what the server's air gives now.
/// Regenerate with
/// `NOVA_WRITE_ATMOSPHERE_CASES=1 cargo test -p nova-server --test atmosphere_cases`.
#[test]
fn atmosphere_cases_are_current() {
    let now = write();
    if std::env::var_os("NOVA_WRITE_ATMOSPHERE_CASES").is_some() {
        std::fs::write(path(), &now).expect("tests/atmosphere-cases.txt is writable");
        return;
    }
    let checked_in = std::fs::read_to_string(path()).unwrap_or_default();
    assert!(
        checked_in == now,
        "tests/atmosphere-cases.txt is stale: regenerate it with \
         `NOVA_WRITE_ATMOSPHERE_CASES=1 cargo test -p nova-server --test atmosphere_cases`"
    );
    // No air is never a NaN: every figure is a number at least 0.
    for line in now.lines().filter(|l| l.starts_with("at ")) {
        for x in line.split(' ').skip(2) {
            let v: f64 = x.parse().unwrap();
            assert!(v.is_finite() && v >= 0.0, "{line}");
        }
    }
}
