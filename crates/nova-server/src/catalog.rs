//! The catalogue: what a part *is* (dry mass, engine performance, default
//! tanks), what the resources weigh, which crafts can be launched and from
//! where.
//!
//! In the game it comes from KSP's part configs: the mod derives it and
//! uploads it with `SetCatalogue` (proto/nova_control.proto), and
//! [`Catalog::from_proto`] checks it. Until a client does that, the server
//! runs on the fixture in [`Catalog::builtin`] (STUB: ten parts, four crafts,
//! two launch sites on the fixture Kerbin), which is what the scripted client
//! and the tests use.
//!
//! A world's parts hold their definition (`Arc<PartDef>`), resolved when the
//! part is created or loaded, so nothing below the core looks a name up.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use nova_proto::control as cp;
use nova_proto::save as pb;

/// Standard gravity used to turn specific impulse into mass flow, m/s².
pub const G0: f64 = 9.80665;

pub const ELECTRIC_CHARGE: &str = "Electric Charge";

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceDef {
    pub name: String,
    /// kg per litre. Zero for electric charge (joules).
    pub density: f64,
    /// Fraction of a slice's capacity that boils off per second with no
    /// cooling. Zero for storables.
    pub boiloff_per_second: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Propellant {
    pub resource: String,
    /// Proportion by volume.
    pub ratio: f64,
    /// kg per litre, from the resource definition.
    pub density: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineDef {
    /// Newtons at full throttle.
    pub max_thrust: f64,
    /// Seconds. Vacuum only: static pressure is not modelled yet.
    pub isp: f64,
    pub propellants: Vec<Propellant>,
}

impl EngineDef {
    /// Mass flow at full throttle, kg/s.
    pub fn max_mass_flow(&self) -> f64 {
        self.max_thrust / (self.isp * G0)
    }

    /// Volume flow of each propellant at full throttle, litres per second.
    pub fn max_volume_flows(&self) -> Vec<(&str, f64)> {
        let total_ratio: f64 = self.propellants.iter().map(|p| p.ratio).sum();
        let mix_density: f64 = self.propellants.iter().map(|p| p.ratio * p.density).sum::<f64>() / total_ratio;
        let total_flow = self.max_mass_flow() / mix_density;
        self.propellants.iter().map(|p| (p.resource.as_str(), total_flow * p.ratio / total_ratio)).collect()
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

#[derive(Clone, Debug, PartialEq)]
pub struct TankDef {
    pub resource: String,
    /// Litres.
    pub capacity: f64,
    pub tier: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartDef {
    pub name: String,
    pub title: String,
    /// kg.
    pub dry_mass: f64,
    pub engine: Option<EngineDef>,
    /// Default loadout: one tank volume, these slices, all full.
    pub tanks: Vec<TankDef>,
    /// Joules.
    pub battery: Option<f64>,
    /// Constant electrical load, watts (a probe core's avionics).
    pub load_watts: f64,
    /// Constant electrical generation, watts (an RTG).
    pub generator_watts: f64,
    /// Electrical generation in sunlight, watts.
    pub solar_watts: f64,
    pub fuel_cell: Option<FuelCellDef>,
    pub decoupler: bool,
}

/// A fuel cell on a two-level controller: it starts when a battery falls to
/// `start_below` of its capacity and stops when one rises to `stop_above`.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelCellDef {
    /// Electrical output at full activity, watts.
    pub watts: f64,
    /// Reactants and their consumption at full activity, litres per second.
    pub reactants: Vec<(String, f64)>,
    pub start_below: f64,
    pub stop_above: f64,
}

/// A battery raises its low-charge alarm when it falls to this fraction of
/// its capacity, and clears it when it has risen back to [`BATTERY_OK`].
pub const BATTERY_LOW: f64 = 0.10;
pub const BATTERY_OK: f64 = 0.15;

/// One part of a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftPart {
    pub part: String,
    /// Index of the parent within the craft; `None` for the root.
    pub parent: Option<usize>,
    /// Index into the firing order (0 fires first); `None` if not staged.
    pub stage: Option<usize>,
    /// Stages this part's tanks are marked as also feeding (see
    /// [`crate::world::Part::feeds`]).
    pub feeds: Vec<i32>,
    /// Where the part sits; the server carries it for the client.
    pub placement: Placement,
}

/// A part's rest pose and how it is attached to its parent, as the client
/// described it (`nova.v1.PartStructure`). The server does not interpret
/// it: it is part of the structure, and so of the structure hash, and is
/// handed back in every definition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub org_pos: Option<pb::Vec3>,
    pub org_rot: Option<pb::Quat>,
    pub attachment: Option<pb::Attachment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CraftDef {
    pub name: String,
    pub title: String,
    pub parts: Vec<CraftPart>,
    /// Height of the root part's origin above the craft's lowest point, m.
    pub root_height: f64,
}

/// Where `Launch` puts a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchSite {
    pub name: String,
    pub body: u32,
    /// Radians.
    pub latitude: f64,
    pub longitude: f64,
    /// Of the ground, metres above the body's radius.
    pub altitude: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    resources: BTreeMap<String, Arc<ResourceDef>>,
    parts: BTreeMap<String, Arc<PartDef>>,
    crafts: BTreeMap<String, Arc<CraftDef>>,
    sites: Vec<LaunchSite>,
}

impl Catalog {
    pub fn resource(&self, name: &str) -> Option<&ResourceDef> {
        self.resources.get(name).map(Arc::as_ref)
    }

    pub fn part(&self, name: &str) -> Option<&Arc<PartDef>> {
        self.parts.get(name)
    }

    pub fn craft(&self, name: &str) -> Option<&Arc<CraftDef>> {
        self.crafts.get(name)
    }

    pub fn parts(&self) -> impl Iterator<Item = &Arc<PartDef>> {
        self.parts.values()
    }

    pub fn crafts(&self) -> impl Iterator<Item = &Arc<CraftDef>> {
        self.crafts.values()
    }

    /// The site with this name, or the first one: an unknown name launches
    /// from the default site.
    pub fn site(&self, name: &str) -> Option<&LaunchSite> {
        self.sites.iter().find(|s| s.name == name).or(self.sites.first())
    }

    fn add_resource(&mut self, name: &str, density: f64, boiloff_per_second: f64) {
        self.resources
            .insert(name.to_string(), Arc::new(ResourceDef { name: name.to_string(), density, boiloff_per_second }));
    }

    fn add_part(&mut self, part: PartDef) {
        self.parts.insert(part.name.clone(), Arc::new(part));
    }

    fn engine(&self, max_thrust: f64, isp: f64, propellants: &[(&str, f64)]) -> EngineDef {
        EngineDef {
            max_thrust,
            isp,
            propellants: propellants
                .iter()
                .map(|(name, ratio)| Propellant {
                    resource: name.to_string(),
                    ratio: *ratio,
                    density: self.resource(name).map_or(0.0, |r| r.density),
                })
                .collect(),
        }
    }

    /// The fixture every server starts with: see the module documentation.
    ///
    /// Resource names and densities follow `mod/Nova.Core/Resources/Resource.cs`.
    ///
    /// Crafts:
    ///
    /// `two-stage`: a probe core with an RTG on a hydrolox upper stage, over
    /// a kerolox booster. Firing order: booster engine; decoupler; upper
    /// engine.
    ///
    /// `probe`: a probe core alone, running its battery down.
    ///
    /// `power-sat`: a probe core with a solar panel, a fuel cell and a
    /// cryogenic tank for it: the battery cycles with day and night, and
    /// the fuel cell carries it through the night.
    ///
    /// `drop-tanks`: a kerolox core with two radial drop tanks marked as
    /// feeding the core. Firing order: engine; both decouplers.
    pub fn builtin() -> &'static Catalog {
        static BUILTIN: OnceLock<Catalog> = OnceLock::new();
        BUILTIN.get_or_init(Catalog::build_builtin)
    }

    fn build_builtin() -> Catalog {
        let mut c = Catalog::default();
        c.add_resource(ELECTRIC_CHARGE, 0.0, 0.0);
        c.add_resource("Liquid Hydrogen", 0.07, 5.0e-6);
        c.add_resource("Liquid Oxygen", 1.2, 0.0);
        c.add_resource("RP-1", 0.8, 0.0);
        c.add_resource("Hydrazine", 1.0, 0.0);

        let part = |name: &str, title: &str, dry_mass: f64| PartDef {
            name: name.to_string(),
            title: title.to_string(),
            dry_mass,
            ..Default::default()
        };
        let tank = |resource: &str, capacity: f64, tier: i32| TankDef { resource: resource.to_string(), capacity, tier };

        c.add_part(PartDef { battery: Some(18_000.0), load_watts: 30.0, ..part("probeCore", "OKTO Probe Core", 100.0) });
        c.add_part(PartDef { generator_watts: 40.0, ..part("rtg", "PB-NUK Generator", 80.0) });
        c.add_part(PartDef {
            tanks: vec![tank("Liquid Hydrogen", 2000.0, TIER_BAC), tank("Liquid Oxygen", 700.0, TIER_MLI)],
            ..part("cryoTank", "CT-2 Cryogenic Tank", 350.0)
        });
        c.add_part(PartDef {
            tanks: vec![tank("Hydrazine", 250.0, TIER_MLI)],
            ..part("monoTank", "FL-R25 RCS Tank", 40.0)
        });
        c.add_part(PartDef {
            engine: Some(c.engine(30_000.0, 420.0, &[("Liquid Hydrogen", 60.0), ("Liquid Oxygen", 21.0)])),
            ..part("vacEngine", "LV-H Vacuum Engine", 250.0)
        });
        c.add_part(PartDef { decoupler: true, ..part("decoupler", "TD-25 Decoupler", 50.0) });
        c.add_part(PartDef {
            tanks: vec![tank("RP-1", 1350.0, TIER_MLI), tank("Liquid Oxygen", 1650.0, TIER_MLI)],
            ..part("boosterTank", "FL-T800 Booster Tank", 400.0)
        });
        c.add_part(PartDef {
            engine: Some(c.engine(200_000.0, 300.0, &[("RP-1", 45.0), ("Liquid Oxygen", 55.0)])),
            ..part("boosterEngine", "LV-T45 Engine", 600.0)
        });
        c.add_part(PartDef { solar_watts: 60.0, ..part("solarPanel", "OX-STAT Solar Panel", 5.0) });
        c.add_part(PartDef {
            // Hydrogen and oxygen at 2:1 by moles; about 4 MJ of electricity
            // per litre of liquid hydrogen.
            fuel_cell: Some(FuelCellDef {
                watts: 50.0,
                reactants: vec![("Liquid Hydrogen".to_string(), 1.25e-5), ("Liquid Oxygen".to_string(), 5.8e-6)],
                start_below: 0.20,
                stop_above: 0.80,
            }),
            ..part("fuelCell", "FC-50 Fuel Cell", 20.0)
        });

        let cp = |part: &str, parent: Option<usize>, stage: Option<usize>| CraftPart {
            part: part.to_string(),
            parent,
            stage,
            feeds: Vec::new(),
            placement: Placement::default(),
        };
        let feeding = |part: &str, parent: Option<usize>, feeds: &[i32]| CraftPart {
            part: part.to_string(),
            parent,
            stage: None,
            feeds: feeds.to_vec(),
            placement: Placement::default(),
        };
        let mut craft = |name: &str, title: &str, parts: Vec<CraftPart>| {
            c.crafts.insert(
                name.to_string(),
                Arc::new(CraftDef { name: name.to_string(), title: title.to_string(), parts, root_height: 0.0 }),
            );
        };
        craft(
            "two-stage",
            "Nova Explorer",
            vec![
                cp("probeCore", None, None),
                cp("rtg", Some(0), None),
                cp("cryoTank", Some(0), None),
                cp("monoTank", Some(2), None),
                cp("vacEngine", Some(2), Some(2)),
                cp("decoupler", Some(4), Some(1)),
                cp("boosterTank", Some(5), None),
                cp("boosterEngine", Some(6), Some(0)),
            ],
        );
        craft("probe", "Nova Probe", vec![cp("probeCore", None, None)]);
        craft(
            "power-sat",
            "Nova Relay",
            vec![
                cp("probeCore", None, None),
                cp("solarPanel", Some(0), None),
                cp("cryoTank", Some(0), None),
                cp("fuelCell", Some(2), None),
            ],
        );
        craft(
            "drop-tanks",
            "Nova Hauler",
            vec![
                cp("probeCore", None, None),
                cp("rtg", Some(0), None),
                cp("boosterTank", Some(0), None),
                cp("boosterEngine", Some(2), Some(0)),
                cp("decoupler", Some(2), Some(1)),
                feeding("boosterTank", Some(4), &[crate::world::NEVER_DISCARDED]),
                cp("decoupler", Some(2), Some(1)),
                feeding("boosterTank", Some(6), &[crate::world::NEVER_DISCARDED]),
            ],
        );

        // Launch pad and runway of the stock KSC, on the fixture's Kerbin.
        let kerbin = nova_sim::fixtures::ids::KERBIN.0;
        let site = |name: &str, lat: f64, lon: f64, altitude: f64| LaunchSite {
            name: name.to_string(),
            body: kerbin,
            latitude: lat.to_radians(),
            longitude: lon.to_radians(),
            altitude,
        };
        c.sites = vec![site("LaunchPad", -0.0972, -74.5577, 75.0), site("Runway", -0.0486, -74.7244, 70.0)];
        c
    }

    /// A catalogue and body table from a client's upload, checked: every
    /// name is unique and resolves, every number is finite and in range,
    /// and the bodies form one tree. `Err` says what is wrong.
    pub fn from_proto(msg: &cp::Catalogue) -> Result<(Catalog, Vec<nova_sim::Body>), String> {
        fn num(x: f64, what: &str, min: f64) -> Result<f64, String> {
            if x.is_finite() && x >= min {
                Ok(x)
            } else {
                Err(format!("{what} is {x}"))
            }
        }
        fn positive(x: f64, what: &str) -> Result<f64, String> {
            if x.is_finite() && x > 0.0 {
                Ok(x)
            } else {
                Err(format!("{what} is {x}"))
            }
        }
        const MAX_ENTRIES: usize = 100_000;
        if msg.resources.len() > MAX_ENTRIES || msg.parts.len() > MAX_ENTRIES || msg.crafts.len() > MAX_ENTRIES {
            return Err("the catalogue is too large".into());
        }

        let mut c = Catalog::default();
        for r in &msg.resources {
            if r.name.is_empty() {
                return Err("a resource has no name".into());
            }
            let def = ResourceDef {
                name: r.name.clone(),
                density: num(r.density, &format!("density of {}", r.name), 0.0)?,
                boiloff_per_second: num(r.boiloff_per_second, &format!("boil-off of {}", r.name), 0.0)?,
            };
            if c.resources.insert(r.name.clone(), Arc::new(def)).is_some() {
                return Err(format!("resource {:?} is defined twice", r.name));
            }
        }
        let known = |c: &Catalog, resource: &str, part: &str| -> Result<f64, String> {
            c.resource(resource).map(|r| r.density).ok_or_else(|| format!("part {part:?} uses unknown resource {resource:?}"))
        };
        for p in &msg.parts {
            if p.name.is_empty() {
                return Err("a part has no name".into());
            }
            let what = |field: &str| format!("{field} of part {:?}", p.name);
            let engine = match &p.engine {
                None => None,
                Some(e) => {
                    let mut propellants = Vec::new();
                    for pr in &e.propellants {
                        let density = known(&c, &pr.resource, &p.name)?;
                        propellants.push(Propellant {
                            resource: pr.resource.clone(),
                            ratio: positive(pr.ratio, &what("a propellant ratio"))?,
                            density,
                        });
                    }
                    // An engine must burn something that has mass, or its
                    // volume flow is undefined.
                    if !propellants.iter().any(|x| x.density > 0.0) {
                        return Err(format!("engine {:?} has no propellant with mass", p.name));
                    }
                    Some(EngineDef {
                        max_thrust: positive(e.max_thrust, &what("thrust"))?,
                        isp: positive(e.isp, &what("specific impulse"))?,
                        propellants,
                    })
                }
            };
            let mut tanks = Vec::new();
            for t in &p.tanks {
                known(&c, &t.resource, &p.name)?;
                tanks.push(TankDef {
                    resource: t.resource.clone(),
                    capacity: num(t.capacity, &what("a tank capacity"), 0.0)?,
                    tier: t.tier,
                });
            }
            let fuel_cell = match &p.fuel_cell {
                None => None,
                Some(f) => {
                    let mut reactants = Vec::new();
                    for r in &f.reactants {
                        known(&c, &r.resource, &p.name)?;
                        reactants.push((r.resource.clone(), positive(r.litres_per_second, &what("a reactant flow"))?));
                    }
                    let start_below = num(f.start_below, &what("fuel cell start level"), 0.0)?;
                    let stop_above = num(f.stop_above, &what("fuel cell stop level"), 0.0)?;
                    if !(start_below < stop_above && stop_above <= 1.0) {
                        return Err(format!("fuel cell {:?} must start below where it stops, within 0..1", p.name));
                    }
                    Some(FuelCellDef { watts: positive(f.watts, &what("fuel cell power"))?, reactants, start_below, stop_above })
                }
            };
            let def = PartDef {
                name: p.name.clone(),
                title: if p.title.is_empty() { p.name.clone() } else { p.title.clone() },
                dry_mass: num(p.dry_mass, &what("dry mass"), 0.0)?,
                engine,
                tanks,
                battery: (p.battery != 0.0).then_some(positive(p.battery, &what("battery capacity"))).transpose()?,
                load_watts: num(p.load_watts, &what("load"), 0.0)?,
                generator_watts: num(p.generator_watts, &what("generation"), 0.0)?,
                solar_watts: num(p.solar_watts, &what("solar generation"), 0.0)?,
                fuel_cell,
                decoupler: p.decoupler,
            };
            if c.parts.insert(p.name.clone(), Arc::new(def)).is_some() {
                return Err(format!("part {:?} is defined twice", p.name));
            }
        }

        // Bodies: one tree, every parent present.
        if msg.bodies.is_empty() || msg.bodies.len() > 10_000 {
            return Err(format!("{} bodies", msg.bodies.len()));
        }
        let indices: BTreeSet<u32> = msg.bodies.iter().map(|b| b.index).collect();
        if indices.len() != msg.bodies.len() || indices.iter().next_back().is_some_and(|m| *m as usize >= msg.bodies.len()) {
            return Err("body indices must be 0..n, each once".into());
        }
        let parent_of: BTreeMap<u32, i32> = msg.bodies.iter().map(|b| (b.index, b.parent)).collect();
        if parent_of.values().filter(|p| **p < 0).count() != 1 {
            return Err("exactly one body must have no parent".into());
        }
        let mut bodies = Vec::new();
        for b in &msg.bodies {
            let what = |field: &str| format!("{field} of body {:?}", b.name);
            let parent = match b.parent {
                p if p < 0 => None,
                p if indices.contains(&(p as u32)) && p as u32 != b.index => Some(nova_sim::BodyId(p as u32)),
                p => return Err(format!("body {:?} has parent {p}", b.name)),
            };
            // No cycles: walking up must reach the root within n steps.
            let mut at = b.index;
            let mut steps = 0;
            while let Some(p) = parent_of.get(&at).copied().filter(|p| *p >= 0) {
                at = p as u32;
                steps += 1;
                if steps > msg.bodies.len() {
                    return Err(format!("body {:?} is its own ancestor", b.name));
                }
            }
            let orbit = match (&b.orbit, parent) {
                (_, None) => None,
                (None, Some(_)) => return Err(format!("body {:?} has a parent but no orbit", b.name)),
                (Some(o), Some(_)) => {
                    let e = num(o.eccentricity, &what("eccentricity"), 0.0)?;
                    if e >= 1.0 {
                        return Err(format!("body {:?} is not on a closed orbit", b.name));
                    }
                    for (x, field) in [
                        (o.inclination, "inclination"),
                        (o.lan, "LAN"),
                        (o.argument_of_periapsis, "argument of periapsis"),
                        (o.mean_anomaly_at_epoch, "mean anomaly"),
                        (o.epoch, "epoch"),
                    ] {
                        if !x.is_finite() {
                            return Err(format!("{} is {x}", what(field)));
                        }
                    }
                    Some(nova_sim::OrbitalElements {
                        semi_major_axis: positive(o.semi_major_axis, &what("semi-major axis"))?,
                        eccentricity: e,
                        inclination: o.inclination,
                        lan: o.lan,
                        arg_periapsis: o.argument_of_periapsis,
                        mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
                        epoch: o.epoch,
                    })
                }
            };
            if !b.initial_rotation.is_finite() {
                return Err(format!("{} is {}", what("initial rotation"), b.initial_rotation));
            }
            let rotates = b.rotates && b.rotation_period.is_finite() && b.rotation_period != 0.0;
            bodies.push(nova_sim::Body {
                id: nova_sim::BodyId(b.index),
                name: b.name.clone(),
                parent,
                mu: positive(b.mu, &what("mu"))?,
                radius: positive(b.radius, &what("radius"))?,
                soi_radius: if parent.is_none() { f64::INFINITY } else { positive(b.soi_radius, &what("sphere of influence"))? },
                atmosphere: None,
                rotation: nova_sim::BodyRotation {
                    rotates,
                    period_seconds: if rotates { b.rotation_period } else { 0.0 },
                    initial_rotation_rad: b.initial_rotation,
                    tidally_locked: b.tidally_locked,
                },
                orbit,
            });
        }
        bodies.sort_by_key(|b| b.id.0);

        for s in &msg.launch_sites {
            if !indices.contains(&s.body) {
                return Err(format!("launch site {:?} is on unknown body {}", s.name, s.body));
            }
            for x in [s.latitude, s.longitude, s.altitude] {
                if !x.is_finite() {
                    return Err(format!("launch site {:?} has a coordinate of {x}", s.name));
                }
            }
            c.sites.push(LaunchSite {
                name: s.name.clone(),
                body: s.body,
                latitude: s.latitude,
                longitude: s.longitude,
                altitude: s.altitude,
            });
        }

        for cd in &msg.crafts {
            if cd.name.is_empty() || cd.parts.is_empty() || cd.parts.len() > MAX_ENTRIES {
                return Err(format!("craft {:?} has no name or no parts", cd.name));
            }
            let mut parts = Vec::new();
            for (i, p) in cd.parts.iter().enumerate() {
                let Some(s) = &p.structure else {
                    return Err(format!("craft {:?}: part {i} has no structure", cd.name));
                };
                if c.part(&s.part_name).is_none() {
                    return Err(format!("craft {:?} uses unknown part {:?}", cd.name, s.part_name));
                }
                let parent = match s.parent_index {
                    -1 if i == 0 => None,
                    x if x >= 0 && (x as usize) < i => Some(x as usize),
                    x => return Err(format!("craft {:?}: part {i} has parent index {x}", cd.name)),
                };
                let floats = s
                    .org_pos
                    .iter()
                    .flat_map(|v| [v.x, v.y, v.z])
                    .chain(s.org_rot.iter().flat_map(|q| [q.x, q.y, q.z, q.w]))
                    .chain(s.attachment.iter().flat_map(|a| {
                        a.srf_attach_pos.iter().chain(a.srf_attach_normal.iter()).flat_map(|v| [v.x, v.y, v.z])
                    }));
                for x in floats {
                    if !x.is_finite() {
                        return Err(format!("craft {:?}: part {i} is placed at {x}", cd.name));
                    }
                }
                parts.push(CraftPart {
                    part: s.part_name.clone(),
                    parent,
                    stage: match p.stage {
                        x if x < 0 => None,
                        x if (x as usize) < cd.parts.len() => Some(x as usize),
                        x => return Err(format!("craft {:?}: part {i} is in stage {x}", cd.name)),
                    },
                    feeds: p.feeds_stages.clone(),
                    placement: Placement {
                        org_pos: s.org_pos.clone(),
                        org_rot: s.org_rot.clone(),
                        attachment: s.attachment.clone(),
                    },
                });
            }
            let def = CraftDef {
                name: cd.name.clone(),
                title: if cd.title.is_empty() { cd.name.clone() } else { cd.title.clone() },
                parts,
                root_height: num(cd.root_height, &format!("root height of craft {:?}", cd.name), 0.0)?,
            };
            if c.crafts.insert(cd.name.clone(), Arc::new(def)).is_some() {
                return Err(format!("craft {:?} is defined twice", cd.name));
            }
        }
        Ok((c, bodies))
    }
}

/// A part of the built-in fixture. For tests.
pub fn part_def(name: &str) -> Option<&'static PartDef> {
    Catalog::builtin().part(name).map(Arc::as_ref)
}

/// A resource of the built-in fixture. For tests.
pub fn resource(name: &str) -> Option<&'static ResourceDef> {
    Catalog::builtin().resource(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_volume_flows_carry_exactly_the_engine_mass_flow() {
        for p in Catalog::builtin().parts() {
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
        for c in Catalog::builtin().crafts() {
            for (i, p) in c.parts.iter().enumerate() {
                assert!(part_def(&p.part).is_some(), "{}: {}", c.name, p.part);
                match p.parent {
                    None => assert_eq!(i, 0),
                    Some(parent) => assert!(parent < i),
                }
            }
        }
    }
}
