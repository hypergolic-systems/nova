//! The planets.

use crate::math::{scale, Detail, V};
use crate::sample::{Planet, Surface};

pub fn all() -> Vec<Planet> {
    vec![kerbin(), mun(), duna()]
}
pub fn by_name(name: &str) -> Option<Planet> {
    all().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

pub fn kerbin() -> Planet {
    Planet { name: "Kerbin", radius_m: 600_000.0, max_level: 14, sea: true, seed: 0x4b45_5242, max_relief_m: 9_000.0, zones: &["Hills"], surface: hills }
}
pub fn mun() -> Planet {
    Planet { name: "Mun", radius_m: 200_000.0, max_level: 13, sea: false, seed: 0x4d55_4e00, max_relief_m: 9_000.0, zones: &["Hills"], surface: hills }
}
pub fn duna() -> Planet {
    Planet { name: "Duna", radius_m: 320_000.0, max_level: 13, sea: false, seed: 0x4455_4e41, max_relief_m: 12_000.0, zones: &["Hills"], surface: hills }
}

fn hills(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let p = scale(dir, planet.radius_m);
    let height_m = detail.fbm(planet.seed, p, planet.radius_m * 0.5, 2_500.0, 16, 0.5);
    Surface { height_m, material: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], zone: 0 }
}
