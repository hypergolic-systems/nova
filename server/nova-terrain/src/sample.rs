//! What the ground is at a place.

use crate::math::{Detail, V};
use crate::sphere::{PatchKey, CELLS};

/// How many ground materials there are. What each is, is the recipe's.
pub const MATERIALS: usize = 8;

/// The material steep ground shows, on every planet.
pub const ROCK: usize = 4;

/// What a recipe says of a place.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub height_m: f64,
    /// Weights of each material, of any sum above zero.
    pub material: [f32; MATERIALS],
    /// The geological zone: an index into [`Planet::zones`].
    pub zone: u16,
}

#[derive(Clone, Debug)]
pub struct Planet {
    pub name: &'static str,
    pub radius_m: f64,
    /// The level of the finest patches.
    pub max_level: u8,
    /// Whether there is a sea at the radius.
    pub sea: bool,
    pub seed: u64,
    /// No ground is farther from the radius than this.
    pub max_relief_m: f64,
    pub zones: &'static [&'static str],
    /// Each material's colour, linear.
    pub palette: [[f32; 3]; MATERIALS],
    pub surface: fn(&Planet, V, &mut Detail) -> Surface,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub height_m: f64,
    pub material: [f32; MATERIALS],
    pub zone: u16,
    /// The most the finest ground can differ from this height by.
    pub omitted_m: f64,
}

/// A planet's ground.
#[derive(Clone, Debug)]
pub struct Terrain {
    planet: Planet,
}

impl Terrain {
    pub fn new(planet: Planet, _edits: Vec<()>) -> Terrain {
        Terrain { planet }
    }
    pub fn planet(&self) -> &Planet {
        &self.planet
    }
    /// The widest distance between a patch's vertices at `level`, m.
    pub fn spacing(&self, level: u8) -> f64 {
        PatchKey::side(level) * self.planet.radius_m / CELLS as f64
    }
    /// The ground in direction `dir` (unit), leaving out what is too small
    /// to show at `spacing_m`; never finer than the finest patches.
    pub fn sample(&self, dir: V, spacing_m: f64) -> Sample {
        let mut detail = Detail::new(spacing_m.max(self.spacing(self.planet.max_level)));
        let s = (self.planet.surface)(&self.planet, dir, &mut detail);
        let sum: f32 = s.material.iter().sum();
        let material = if sum > 0.0 { s.material.map(|w| w / sum) } else { std::array::from_fn(|i| if i == 0 { 1.0 } else { 0.0 }) };
        Sample { height_m: s.height_m, material, zone: s.zone, omitted_m: detail.omitted_m }
    }
    /// The finest ground's height above the radius, m.
    pub fn height(&self, dir: V) -> f64 {
        self.sample(dir, 0.0).height_m
    }
}
