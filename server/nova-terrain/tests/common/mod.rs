//! The planets a test of what every planet promises goes through: all of them,
//! or with `NOVA_PLANET=Eve` only that one, while it is being made.

use nova_terrain::{recipe, Planet, Terrain};

pub fn planets() -> Vec<Planet> {
    let only = std::env::var("NOVA_PLANET").ok();
    let some: Vec<Planet> = recipe::all().into_iter().filter(|p| only.as_ref().is_none_or(|o| p.name.eq_ignore_ascii_case(o))).collect();
    assert!(!some.is_empty(), "no planet is named {only:?}");
    some
}
#[allow(dead_code)]
pub fn terrains() -> Vec<Terrain> {
    planets().into_iter().map(|p| Terrain::new(p, Vec::new())).collect()
}
