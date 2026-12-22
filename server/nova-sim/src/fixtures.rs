//! Stock-Kerbol-shaped scenario fixtures for tests.
//!
//! Numbers come from KSP 1.12.5 stock — gravitational parameters and
//! orbits match the live game, and Kerbin's atmosphere is stock's, the
//! same keys as Nova's data (`data/Bodies/Kerbin.toml`).

use crate::atmosphere::{Atmosphere, FloatCurve, FloatCurveKey};
use crate::ephem::{Body, BodyId, BodyRotation, Ephemeris, QuadLattice, Surface};
use crate::orbit::OrbitalElements;
use crate::world_context::WorldContext;

use std::sync::OnceLock;

pub mod ids {
    use super::BodyId;
    pub const SUN: BodyId    = BodyId(0);
    pub const KERBIN: BodyId = BodyId(1);
    pub const MUN: BodyId    = BodyId(2);
    pub const MINMUS: BodyId = BodyId(3);
    pub const DUNA: BodyId   = BodyId(4);
}

/// Stock Kerbin's atmosphere: the same keys as `data/Bodies/Kerbin.toml`
/// (stock KSP 1.12.5's curves, pressure in pascals), written as Rust
/// because this crate does not read Nova's definition files. A test in
/// `nova-server` (`the_fixture_kerbin_is_stocks`) keeps the two equal.
pub fn kerbin_atmosphere() -> Atmosphere {
    let k = |time: f64, value: f64, in_tangent: f64, out_tangent: f64| FloatCurveKey { time, value, in_tangent, out_tangent };
    let pressure = FloatCurve::new(vec![
        k(0.0, 101325.0, 0.0, -15.01631),
        k(1241.025, 84029.16, -12.89846, -12.89826),
        k(2439.593, 69681.38, -11.07876, -11.07859),
        k(3597.11, 57780.01, -9.515483, -9.515338),
        k(4714.942, 47908.62, -8.17254, -8.172415),
        k(5794.409, 39721.48, -7.01892, -7.018813),
        k(6836.791, 32931.69, -6.027969, -6.027877),
        k(7843.328, 27301.09, -5.176778, -5.1767),
        k(8815.22, 22632.06, -4.445662, -4.445578),
        k(10786.42, 15368.4, -3.016528, -3.01646),
        k(12101.4, 11873.13, -2.329273, -2.32922),
        k(13417.05, 9172.798, -1.798594, -1.798554),
        k(16678.47, 4842.261, -0.9448537, -0.9448319),
        k(21143.1, 2050.097, -0.3894095, -0.3894005),
        k(26977.92, 690.5929, -0.1252565, -0.1252534),
        k(33593.82, 220.1734, -0.03626878, -0.03626788),
        k(42081.87, 57.68469, -0.009063159, -0.009062975),
        k(49312.13, 17.53794, -0.003029397, -0.003029335),
        k(56669.95, 4.591824, -0.0008827175, -0.0008826996),
        k(62300.84, 1.497072, -0.0003077091, -0.0003077031),
        k(70000.0, 0.0, 0.0, 0.0),
    ]);
    let temperature = FloatCurve::new(vec![
        k(0.0, 288.15, 0.0, -0.008125),
        k(8815.22, 216.65, -0.008096968, 0.0),
        k(16050.39, 216.65, 0.0, 0.001242164),
        k(25729.23, 228.65, 0.001237475, 0.003464929),
        k(37879.44, 270.65, 0.00344855, 0.0),
        k(41129.24, 270.65, 0.0, -0.003444189),
        k(57440.13, 214.65, -0.003422425, -0.002444589),
        k(68797.88, 186.946, -0.002433851, 0.0),
        k(70000.0, 186.946, 0.0, 0.0),
    ]);
    Atmosphere {
        depth_m: 70_000.0,
        pressure_curve_pa: pressure,
        temperature_curve_k: temperature,
        molar_mass_kg_per_mol: 0.0289644002914429,
        adiabatic_index: 1.39999997615814,
    }
}

/// Stock-Kerbol body database wrapped in an `Ephemeris`. Convenience
/// helper for unit tests that build a `Vessel` directly (without going
/// through `World::builder`) and need a `WorldContext` to call
/// `Vessel::initialize_solver` / `Vessel::tick` / `Vessel::solve`.
pub fn kerbol_ephemeris() -> Ephemeris {
    Ephemeris::new(kerbol_bodies())
}

/// Shared `'static` Kerbol ephemeris — initialised on first call,
/// reused across tests. Pair with `kerbol_ctx()` to get a one-liner
/// `&WorldContext` in tests that build a `Vessel` directly.
pub fn shared_kerbol_ephemeris() -> &'static Ephemeris {
    static E: OnceLock<Ephemeris> = OnceLock::new();
    E.get_or_init(kerbol_ephemeris)
}

/// One-liner test helper: a fresh `WorldContext` wrapping the shared
/// stock-Kerbol ephemeris. Cheap (one borrow), so tests can call it
/// at every `Vessel::tick`/`solve`/`initialize_solver` site.
pub fn kerbol_ctx() -> WorldContext<'static> {
    WorldContext::new(shared_kerbol_ephemeris())
}

/// The Kerbol system: Sun, Kerbin (with atmosphere + Mun + Minmus),
/// Duna. Each surface as stock KSP reports it: Kerbin's sea, and each
/// body's highest ground above its radius (its PQS `radiusMax` less its
/// radius). Use `World::builder().bodies(kerbol_bodies()).build()`.
pub fn kerbol_bodies() -> Vec<Body> {
    vec![
        Body {
            id: ids::SUN,
            name: "Kerbol".into(),
            parent: None,
            mu: 1.1723328e18,
            radius: 261_600_000.0,
            soi_radius: f64::INFINITY,
            atmosphere: None,
            surface: Surface::default(),
            rotation: BodyRotation { rotates: true, period_seconds: 432_000.0, ..Default::default() },
            orbit: None,
        },
        Body {
            id: ids::KERBIN,
            name: "Kerbin".into(),
            parent: Some(ids::SUN),
            mu: 3.5316e12,
            radius: 600_000.0,
            soi_radius: 84_159_286.0,
            atmosphere: Some(kerbin_atmosphere()),
            surface: Surface { ocean: true, highest_m: 6_767.0, lowest_m: 0.0, lattice: Some(QuadLattice::cube(9)) },
            rotation: BodyRotation { rotates: true, period_seconds: 21_549.425, ..Default::default() },
            orbit: Some(OrbitalElements::circular(13_599_840_256.0)),
        },
        Body {
            id: ids::MUN,
            name: "Mun".into(),
            parent: Some(ids::KERBIN),
            mu: 6.5138398e10,
            radius: 200_000.0,
            soi_radius: 2_429_559.1,
            atmosphere: None,
            surface: Surface { ocean: false, highest_m: 7_061.0, lowest_m: 0.0, lattice: Some(QuadLattice::cube(9)) },
            rotation: BodyRotation {
                rotates: true,
                period_seconds: 138_984.38,
                tidally_locked: true,
                ..Default::default()
            },
            orbit: Some(OrbitalElements::circular(12_000_000.0)),
        },
        Body {
            id: ids::MINMUS,
            name: "Minmus".into(),
            parent: Some(ids::KERBIN),
            mu: 1.7658e9,
            radius: 60_000.0,
            soi_radius: 2_247_428.4,
            atmosphere: None,
            surface: Surface { ocean: false, highest_m: 5_725.0, lowest_m: 0.0, lattice: Some(QuadLattice::cube(9)) },
            rotation: BodyRotation { rotates: true, period_seconds: 40_400.0, ..Default::default() },
            orbit: Some(OrbitalElements {
                semi_major_axis: 47_000_000.0,
                eccentricity: 0.0,
                inclination: 6.0_f64.to_radians(),
                lan: 78.0_f64.to_radians(),
                arg_periapsis: 38.0_f64.to_radians(),
                mean_anomaly_at_epoch: 0.9,
                epoch: 0.0,
            }),
        },
        Body {
            id: ids::DUNA,
            name: "Duna".into(),
            parent: Some(ids::SUN),
            mu: 3.0136321e11,
            radius: 320_000.0,
            soi_radius: 47_921_949.0,
            atmosphere: None, // simplified — real Duna has thin atmo
            surface: Surface { ocean: false, highest_m: 8_264.0, lowest_m: 0.0, lattice: Some(QuadLattice::cube(9)) },
            rotation: BodyRotation { rotates: true, period_seconds: 65_517.859, ..Default::default() },
            orbit: Some(OrbitalElements {
                semi_major_axis: 20_726_155_264.0,
                eccentricity: 0.051,
                inclination: 0.06_f64.to_radians(),
                lan: 135.5_f64.to_radians(),
                arg_periapsis: 0.0,
                mean_anomaly_at_epoch: 3.14,
                epoch: 0.0,
            }),
        },
    ]
}
