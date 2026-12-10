//! STUB: a hard-coded part and resource catalogue, and built-in crafts.
//!
//! The server needs to know what a part *is* (dry mass, engine performance,
//! default tanks) to simulate it. In the finished design that comes from
//! KSP's part configs; how it reaches the server is not decided
//! (docs/architecture.md does not say). Until it is, the handful of parts
//! needed by the vertical slice are defined here, keyed by the same
//! `part_name` a save or craft file carries.

/// Standard gravity used to turn specific impulse into mass flow, m/s².
pub const G0: f64 = 9.80665;

pub const ELECTRIC_CHARGE: &str = "Electric Charge";

#[derive(Debug)]
pub struct ResourceDef {
    pub name: &'static str,
    /// kg per litre. Zero for electric charge (joules).
    pub density: f64,
    /// Fraction of a slice's capacity that boils off per second with no
    /// cooling. Zero for storables.
    pub boiloff_per_second: f64,
}

/// Names and densities follow `mod/Nova.Core/Resources/Resource.cs`.
pub const RESOURCES: &[ResourceDef] = &[
    ResourceDef { name: ELECTRIC_CHARGE, density: 0.0, boiloff_per_second: 0.0 },
    ResourceDef { name: "Liquid Hydrogen", density: 0.07, boiloff_per_second: 5.0e-6 },
    ResourceDef { name: "Liquid Oxygen", density: 1.2, boiloff_per_second: 0.0 },
    ResourceDef { name: "RP-1", density: 0.8, boiloff_per_second: 0.0 },
    ResourceDef { name: "Hydrazine", density: 1.0, boiloff_per_second: 0.0 },
];

pub fn resource(name: &str) -> Option<&'static ResourceDef> {
    RESOURCES.iter().find(|r| r.name == name)
}

#[derive(Debug)]
pub struct EngineDef {
    /// Newtons at full throttle.
    pub max_thrust: f64,
    /// Seconds. Vacuum only: static pressure is not modelled yet.
    pub isp: f64,
    /// Propellants and their proportions by volume.
    pub propellants: &'static [(&'static str, f64)],
}

impl EngineDef {
    /// Mass flow at full throttle, kg/s.
    pub fn max_mass_flow(&self) -> f64 {
        self.max_thrust / (self.isp * G0)
    }

    /// Volume flow of each propellant at full throttle, litres per second.
    pub fn max_volume_flows(&self) -> Vec<(&'static str, f64)> {
        let total_ratio: f64 = self.propellants.iter().map(|(_, r)| r).sum();
        let mix_density: f64 = self
            .propellants
            .iter()
            .map(|(name, ratio)| ratio * resource(name).map_or(0.0, |r| r.density))
            .sum::<f64>()
            / total_ratio;
        let total_flow = self.max_mass_flow() / mix_density;
        self.propellants.iter().map(|(name, ratio)| (*name, total_flow * ratio / total_ratio)).collect()
    }
}

/// Insulation tiers, as `nova.v1.InsulationTier` and the topic schema's.
pub const TIER_MLI: i32 = 0;
pub const TIER_BAC: i32 = 2;

/// Highest cryocooler stage a slice of this tier can run.
pub fn cooling_max_stage(tier: i32) -> u32 {
    match tier {
        2 => 1,
        3 => 2,
        _ => 0,
    }
}

#[derive(Debug)]
pub struct TankDef {
    pub resource: &'static str,
    /// Litres.
    pub capacity: f64,
    pub tier: i32,
}

#[derive(Debug)]
pub struct PartDef {
    pub name: &'static str,
    pub title: &'static str,
    /// kg.
    pub dry_mass: f64,
    pub engine: Option<EngineDef>,
    /// Default loadout: one tank volume, these slices, all full.
    pub tanks: &'static [TankDef],
    /// Joules.
    pub battery: Option<f64>,
    /// Constant electrical load, watts (a probe core's avionics).
    pub load_watts: f64,
    /// Constant electrical generation, watts (an RTG).
    pub generator_watts: f64,
    pub decoupler: bool,
}

const fn part(name: &'static str, title: &'static str, dry_mass: f64) -> PartDef {
    PartDef {
        name,
        title,
        dry_mass,
        engine: None,
        tanks: &[],
        battery: None,
        load_watts: 0.0,
        generator_watts: 0.0,
        decoupler: false,
    }
}

pub const PARTS: &[PartDef] = &[
    PartDef { battery: Some(18_000.0), load_watts: 30.0, ..part("probeCore", "OKTO Probe Core", 100.0) },
    PartDef { generator_watts: 40.0, ..part("rtg", "PB-NUK Generator", 80.0) },
    PartDef {
        tanks: &[
            TankDef { resource: "Liquid Hydrogen", capacity: 2000.0, tier: TIER_BAC },
            TankDef { resource: "Liquid Oxygen", capacity: 700.0, tier: TIER_MLI },
        ],
        ..part("cryoTank", "CT-2 Cryogenic Tank", 350.0)
    },
    PartDef {
        tanks: &[TankDef { resource: "Hydrazine", capacity: 250.0, tier: TIER_MLI }],
        ..part("monoTank", "FL-R25 RCS Tank", 40.0)
    },
    PartDef {
        engine: Some(EngineDef {
            max_thrust: 30_000.0,
            isp: 420.0,
            propellants: &[("Liquid Hydrogen", 60.0), ("Liquid Oxygen", 21.0)],
        }),
        ..part("vacEngine", "LV-H Vacuum Engine", 250.0)
    },
    PartDef { decoupler: true, ..part("decoupler", "TD-25 Decoupler", 50.0) },
    PartDef {
        tanks: &[
            TankDef { resource: "RP-1", capacity: 1350.0, tier: TIER_MLI },
            TankDef { resource: "Liquid Oxygen", capacity: 1650.0, tier: TIER_MLI },
        ],
        ..part("boosterTank", "FL-T800 Booster Tank", 400.0)
    },
    PartDef {
        engine: Some(EngineDef {
            max_thrust: 200_000.0,
            isp: 300.0,
            propellants: &[("RP-1", 45.0), ("Liquid Oxygen", 55.0)],
        }),
        ..part("boosterEngine", "LV-T45 Engine", 600.0)
    },
];

pub fn part_def(name: &str) -> Option<&'static PartDef> {
    PARTS.iter().find(|p| p.name == name)
}

/// One part of a built-in craft.
#[derive(Debug)]
pub struct CraftPart {
    pub part: &'static str,
    /// Index of the parent within the craft; `None` for the root.
    pub parent: Option<usize>,
    /// Index into the firing order (0 fires first); `None` if not staged.
    pub stage: Option<usize>,
}

#[derive(Debug)]
pub struct CraftDef {
    pub name: &'static str,
    pub title: &'static str,
    pub parts: &'static [CraftPart],
}

const fn cp(part: &'static str, parent: Option<usize>, stage: Option<usize>) -> CraftPart {
    CraftPart { part, parent, stage }
}

/// Built-in crafts, standing in for server-side craft files.
///
/// `two-stage`: a probe core with an RTG on a hydrolox upper stage, over a
/// kerolox booster. Firing order: booster engine; decoupler; upper engine.
pub const CRAFTS: &[CraftDef] = &[
    CraftDef {
        name: "two-stage",
        title: "Nova Explorer",
        parts: &[
            cp("probeCore", None, None),
            cp("rtg", Some(0), None),
            cp("cryoTank", Some(0), None),
            cp("monoTank", Some(2), None),
            cp("vacEngine", Some(2), Some(2)),
            cp("decoupler", Some(4), Some(1)),
            cp("boosterTank", Some(5), None),
            cp("boosterEngine", Some(6), Some(0)),
        ],
    },
    CraftDef {
        name: "probe",
        title: "Nova Probe",
        parts: &[cp("probeCore", None, None)],
    },
];

pub fn craft(name: &str) -> Option<&'static CraftDef> {
    CRAFTS.iter().find(|c| c.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_volume_flows_carry_exactly_the_engine_mass_flow() {
        for p in PARTS {
            let Some(e) = &p.engine else { continue };
            let mass: f64 = e
                .max_volume_flows()
                .iter()
                .map(|(name, flow)| flow * resource(name).unwrap().density)
                .sum();
            assert!((mass - e.max_mass_flow()).abs() < 1e-9 * e.max_mass_flow(), "{}", p.name);
        }
    }

    #[test]
    fn every_built_in_craft_refers_to_known_parts_and_earlier_parents() {
        for c in CRAFTS {
            for (i, p) in c.parts.iter().enumerate() {
                assert!(part_def(p.part).is_some(), "{}: {}", c.name, p.part);
                match p.parent {
                    None => assert_eq!(i, 0),
                    Some(parent) => assert!(parent < i),
                }
            }
        }
    }
}
