//! What the editor shows of a craft before it flies, worked out by the
//! server from the document alone (specs/topic-protocol.md §5.4): its
//! power budget from rated figures (specs/design/power.md POW-28), its
//! thermal budget (specs/design/thermal.md THERM-9), and the delta-v and
//! thrust-to-weight of each stage from a burn of the craft on the server's
//! own simulation (specs/design/staging.md STAGE-29).
//!
//! The burn is the flight's: the document is launched into a scratch world
//! ([`World::launch_craft`]), so reach, feed marks and drain order are the
//! solver's, exactly as they will be in flight, and staging fires engines
//! and cuts decouplers by the flight's rules ([`World::separate`],
//! [`crate::world::Vessel::decoupler_cuts`]). Nothing is worked out a
//! second way.
//!
//! The assumptions are the old editor's (`Nova.Core/Resources/
//! DeltaVSimulation.cs`, `Nova/Telemetry/NovaStageTopic.cs`):
//! - every stage fires in order, its engines at full throttle;
//! - the craft is flown: its engines follow that throttle whether or not
//!   it would have authority (STAGE-29); the crew aboard, planned or
//!   actual, counts for its mass only (CREW-16);
//! - a stage burns until the tanks the next stage with a decoupler drops
//!   have stopped feeding anything (or, with no such stage, until nothing
//!   gives thrust): the moment a player would stage;
//! - what is dropped counts for nothing after;
//! - thrust and specific impulse are the vacuum figures (ENG-7);
//! - the thrust-to-weight ratio is against 9.80665 m/s² (standard
//!   gravity, as the old editor and stock's VAB had it).
//!
//! Where the old code is silent the choices are provisional (staging.md
//! STAGE-50 to STAGE-52): the ratio is the stage's thrust at ignition over
//! its mass at ignition; the delta-v integrates the thrust over the mass
//! the vessel actually loses, boil-off included (`F/ṁ · ln(m0/m1)`
//! between events, exact on the solver's piecewise-constant rates); a
//! stage that fires and then burns nothing shows zero.
//!
//! It is recomputed only when the document changes (its revision), never
//! per frame: [`Preview::of`] is pure and deterministic, a function of the
//! document and the catalogue.
//!
//! A vessel in flight has the same figures for its stages still to fire
//! ([`vessel_stages`], STAGE-40), from the same burn of a copy of it as it
//! is: worked out when its stages change, never per frame.

use std::collections::{BTreeMap, BTreeSet};

use nova_aero::stability::StageMasses;

use crate::catalog::{Catalog, CraftDef, PartDef};
use crate::craft::{CraftDoc, DocPart, StageId};
use crate::resources::Sims;
use crate::thermal::{radiator_ratings, Mounting};
use crate::world::{Fate, Kerbal, Kinematics, PartId, Situation, Trait, VesselId, World};

/// Standard gravity, m/s²: what the editor's thrust-to-weight ratio is
/// against (STAGE-29).
pub const G0: f64 = 9.80665;

/// A burn longer than this is taken as one that never ends: a cap on the
/// simulation, seconds (about 116 days).
const MAX_BURN: f64 = 1.0e7;

/// Thrust below this, newtons, is none.
const NO_THRUST: f64 = 1e-6;

/// A tank flowing slower than this to what draws on it, litres per
/// second, has stopped.
const STOPPED: f64 = 1e-9;

/// Events one stage may take before the burn is given up as unbounded.
const MAX_EVENTS: usize = 100_000;

/// One stage of the craft as the burn found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StagePreview {
    /// The document's stage, or the vessel's.
    pub stage: StageId,
    /// m/s.
    pub delta_v: f64,
    /// At ignition, against [`G0`]. Zero for a stage that burns nothing.
    pub twr: f64,
    /// Newtons at ignition.
    pub thrust: f64,
    /// Seconds.
    pub burn_time: f64,
    /// Kilograms, at the stage's firing (after what it drops) and at its
    /// end.
    pub start_mass: f64,
    pub end_mass: f64,
}

/// A part's rated electrical figures (POW-28).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartPower {
    /// Watts each, by kind: generation positive, consumption negative.
    pub devices: Vec<(RatedKind, f64)>,
    /// Joules.
    pub battery: f64,
}

/// What a rated figure is (POW-28): the kinds of the power view, and those
/// the server does not simulate yet but whose rating the design gives.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RatedKind {
    Avionics,
    Solar,
    FuelCell,
    Rtg,
    Generator,
    Cryocooler,
    Light,
    Antenna,
    ReactionWheel,
    IonEngine,
    RadiatorPump,
    LandingLeg,
}

/// A craft's rated heat against what can take it, watts, and its coolant,
/// joules (THERM-9).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ThermalBudget {
    /// Put on the heat bus with everything at full ([`rated_heat`]).
    pub made: f64,
    /// What the radiators reject in vacuum: in shadow, and in sunlight as
    /// strong as Kerbin's.
    pub rejected_vacuum: f64,
    pub rejected_sunlit: f64,
    /// What takes the ammonia it is launched with from cold to warm.
    pub coolant_j: f64,
    /// The evaporators' ratings.
    pub evaporators: f64,
}

/// The editor's previews of one revision of the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub revision: u64,
    pub stages: Vec<StagePreview>,
    /// By part, for the craft's parts that have any.
    pub power: BTreeMap<PartId, PartPower>,
    /// Watts and joules over the craft (POW-28).
    pub generation: f64,
    pub consumption: f64,
    pub storage: f64,
    pub thermal: ThermalBudget,
    /// Why the burn could not be worked out, if it could not (a craft that
    /// cannot be launched).
    pub problem: Option<String>,
}

impl Preview {
    /// The previews of `doc` as it is now.
    pub fn of(doc: &CraftDoc, catalog: &Catalog) -> Preview {
        let mut p = Preview { revision: doc.revision, ..Preview::default() };
        for part in doc.craft_parts() {
            if let Some(power) = rated(part, catalog) {
                p.generation += power.devices.iter().map(|d| d.1).filter(|w| *w > 0.0).sum::<f64>();
                p.consumption -= power.devices.iter().map(|d| d.1).filter(|w| *w < 0.0).sum::<f64>();
                p.storage += power.battery;
                p.power.insert(part.id, power);
            }
        }
        p.thermal = thermal_budget(doc, catalog);
        match burn(doc, catalog) {
            Ok(stages) => p.stages = stages,
            Err(why) => {
                p.problem = Some(why);
                p.stages = doc.stages.iter().map(|s| StagePreview { stage: s.id, ..StagePreview::default() }).collect();
            }
        }
        p
    }
}

/// A part's rated power, from its definition and loadout (POW-28): each
/// panel's rating whatever its orientation, each fuel cell's, each RTG's
/// when new; avionics, each wheel's recharge rating, lights, ion engines
/// at full, cryocoolers at their highest stage, radiator pumps at full,
/// landing-leg motors at full. Test loads are not counted.
pub fn rated(part: &DocPart, catalog: &Catalog) -> Option<PartPower> {
    let def = part.def.as_deref()?;
    let mut power = rated_def(def, part.loadout(), catalog);
    if part.config.antenna_relay {
        if let Some(a) = def.antenna.as_ref().filter(|a| a.tx_power_w > 0.0) {
            let p = power.get_or_insert_with(PartPower::default);
            p.devices.push((RatedKind::Antenna, -a.tx_power_w));
        }
    }
    power
}

/// [`rated`] for a definition and the tank loadout it is given.
pub fn rated_def(def: &PartDef, loadout: &[crate::catalog::TankDef], catalog: &Catalog) -> Option<PartPower> {
    let mut devices = Vec::new();
    if def.load_watts > 0.0 {
        devices.push((RatedKind::Avionics, -def.load_watts));
    }
    if let Some(s) = def.solar.as_ref().filter(|s| s.watts > 0.0) {
        devices.push((RatedKind::Solar, s.watts));
    }
    if let Some(c) = &def.fuel_cell {
        devices.push((RatedKind::FuelCell, c.watts));
    }
    if def.generator_watts > 0.0 {
        devices.push((if def.rtg_half_life.is_some() { RatedKind::Rtg } else { RatedKind::Generator }, def.generator_watts));
    }
    if def.light_watts > 0.0 {
        devices.push((RatedKind::Light, -def.light_watts));
    }
    if let Some(w) = def.wheel.as_ref().map(|w| w.power_w).filter(|w| *w > 0.0) {
        devices.push((RatedKind::ReactionWheel, -w));
    }
    if let Some(w) = inert(def, "ion_engine", "rated_power_w").filter(|w| *w > 0.0) {
        devices.push((RatedKind::IonEngine, -w));
    }
    if let Some(w) = def.radiator.as_ref().map(|r| r.pump_w()).filter(|w| *w > 0.0) {
        devices.push((RatedKind::RadiatorPump, -w));
    }
    if let Some(w) = def.leg.as_ref().map(|l| l.motor_power_w).filter(|w| *w > 0.0) {
        devices.push((RatedKind::LandingLeg, -w));
    }
    let cooling = coolers_at_full(loadout, catalog).0;
    if cooling > 0.0 {
        devices.push((RatedKind::Cryocooler, -cooling));
    }
    let battery = def.battery.unwrap_or(0.0);
    (!devices.is_empty() || battery > 0.0).then_some(PartPower { devices, battery })
}

/// The craft's thermal budget (THERM-9), by the rules a flight's radiators
/// and coolant go by ([`crate::thermal`]), everything that unfolds out.
fn thermal_budget(doc: &CraftDoc, catalog: &Catalog) -> ThermalBudget {
    let parts = || doc.craft_parts().filter_map(|p| Some((p, p.def.as_deref()?)));
    let shares = Mounting::designed(parts().map(|(p, def)| (p.id, def, &p.placement))).shares(1.0);
    let mut out = ThermalBudget::default();
    for (p, def) in parts() {
        out.made += rated_heat(def, p.loadout(), catalog);
        if let Some(r) = &def.radiator {
            let (sunlit, shaded) = radiator_ratings(r, shares.radiator(p.id), 0.0);
            out.rejected_sunlit += sunlit;
            out.rejected_vacuum += shaded;
        }
        out.coolant_j += p.loadout().iter().filter_map(|t| Some(t.amount * catalog.resource(&t.resource)?.coolant?.held_j_per_l)).sum::<f64>();
        out.evaporators += def.evaporator.map_or(0.0, |e| e.cooling_w);
    }
    out
}

/// What a part puts on the heat bus with everything at the figures its
/// rated power is given at ([`rated_def`]), watts: a fuel cell at its
/// rating, coolers at their highest stage, an ion engine at full throttle,
/// and an RTG when new, less what it sheds by itself in vacuum, which goes
/// first (THERM-5).
fn rated_heat(def: &PartDef, loadout: &[crate::catalog::TankDef], catalog: &Catalog) -> f64 {
    let rtg = def.rtg_heat.as_ref().map_or(0.0, |h| (h.waste_w(def.generator_watts) - h.vacuum_rejection_w).clamp(0.0, h.max_heat_out_w.max(0.0)));
    let cell = def.fuel_cell.as_ref().map_or(0.0, |c| c.waste_heat_w);
    let ion = (|| Some((inert(def, "ion_engine", "rated_power_w")? * (1.0 - inert(def, "ion_engine", "jet_efficiency")?)).min(inert(def, "ion_engine", "max_heat_rejection_w")?)))();
    rtg + cell + ion.unwrap_or(0.0) + coolers_at_full(loadout, catalog).1
}

/// A figure of a component the server does not simulate yet.
fn inert(def: &PartDef, table: &str, key: &str) -> Option<f64> {
    def.inert.get(table).and_then(|t| t.get(key)).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)))
}

/// What the cryocoolers of a loadout draw and give off, watts, at the
/// highest stage each tank's tier has.
fn coolers_at_full(loadout: &[crate::catalog::TankDef], catalog: &Catalog) -> (f64, f64) {
    loadout.iter().fold((0.0, 0.0), |(power, heat), t| {
        let top = crate::catalog::cooling_max_stage(t.tier);
        let (p, h) = catalog.resource(&t.resource).map_or((0.0, 0.0), |r| crate::catalog::cooler_watts_per_litre(r, t.tier, top));
        (power + p * t.capacity, heat + h * t.capacity)
    })
}

/// Burn the craft stage by stage (see the module notes).
fn burn(doc: &CraftDoc, catalog: &Catalog) -> Result<Vec<StagePreview>, String> {
    burn_watched(doc, catalog, |_, _, _, _| {})
}

/// Each stage's masses as the preview's burn finds them (AERO-14,
/// AERO-19): every part still on the craft, its mass and rest position
/// ([`crate::aero::mass_points`]), when the stage has fired (after what it
/// drops) and when its burn ends; first stage first. The burn is
/// [`Preview::of`]'s, so the centre of mass moves as the propellant the
/// delta-v counts is spent. A craft with no stage that fires has one entry,
/// stage 0, of the craft as launched.
pub fn stage_masses(doc: &CraftDoc, catalog: &Catalog) -> Result<Vec<StageMasses>, String> {
    let mut out: Vec<StageMasses> = Vec::new();
    burn_watched(doc, catalog, |world, v, stage, end| {
        let points = world.vessels.get(&v).map_or_else(Vec::new, |x| crate::aero::mass_points(x, world.ut, world.kerbal_mass_kg));
        if end {
            if let Some(last) = out.last_mut() {
                last.end = points;
            }
        } else {
            out.push(StageMasses { stage, start: points.clone(), end: points });
        }
    })?;
    if out.is_empty() {
        let craft = doc.to_craft(catalog)?;
        let (world, v) = scratch_launch(catalog, &craft, &planned_crew(catalog, &craft))?;
        let points = world.vessels.get(&v).map_or_else(Vec::new, |x| crate::aero::mass_points(x, world.ut, world.kerbal_mass_kg));
        out.push(StageMasses { stage: 0, start: points.clone(), end: points });
    }
    Ok(out)
}

/// [`burn`], telling `at` of the vessel when each stage has fired
/// (`false`) and when its burn has ended (`true`).
fn burn_watched(doc: &CraftDoc, catalog: &Catalog, mut at: impl FnMut(&World, VesselId, StageId, bool)) -> Result<Vec<StagePreview>, String> {
    let craft = doc.to_craft(catalog)?;
    // The document's stages that hold parts of the craft, in firing order:
    // the craft's stage indices count those (`CraftDoc::to_craft`).
    let in_craft: BTreeSet<PartId> = doc.craft_parts().map(|p| p.id).collect();
    let fired: Vec<StageId> = doc.stages.iter().filter(|s| s.parts.iter().any(|p| in_craft.contains(p))).map(|s| s.id).collect();
    let mut out: BTreeMap<StageId, StagePreview> = doc.stages.iter().map(|s| (s.id, StagePreview { stage: s.id, ..Default::default() })).collect();

    let (mut world, v) = scratch_launch(catalog, &craft, &planned_crew(catalog, &craft))?;
    world.vessels.get_mut(&v).ok_or("no vessel")?.throttle = 1.0;
    let bodies = nova_sim::Ephemeris::new(Vec::new());
    let mut sims = Sims::with_workers(1);
    sims.sync(&mut world, &bodies);

    for stage_id in fired {
        let preview = out.get_mut(&stage_id).ok_or("no stage")?;
        if !fire(&mut world, &mut sims, &bodies, v) {
            break;
        }
        at(&world, v, stage_id, false);
        burn_stage(&mut world, &mut sims, &bodies, v, preview)?;
        at(&world, v, stage_id, true);
    }
    Ok(doc.stages.iter().filter_map(|s| out.remove(&s.id)).collect())
}

/// The planned crew (CREW-16): a kerbal in every titled seat, as the
/// pre-fill would seat them ((part index in the craft, seat)).
fn planned_crew(catalog: &Catalog, craft: &CraftDef) -> Vec<(usize, u32)> {
    crate::crew::seat_rows(catalog, craft, &[]).iter().filter(|r| !r.title.is_empty()).map(|r| (r.index, r.seat)).collect()
}

/// The craft launched into a world of its own, nowhere, with a kerbal in
/// each of `crew`'s seats ((part index in the craft, seat)): what a
/// preview burns.
///
/// The kerbals are stand-ins, there for their mass (CREW-16): who they are
/// changes nothing. The vessel is burnt as flown whoever is aboard
/// (STAGE-29: authority never enters the figures).
fn scratch_launch(catalog: &Catalog, craft: &CraftDef, crew: &[(usize, u32)]) -> Result<(World, VesselId), String> {
    let mut world = World::new("preview");
    world.kerbal_mass_kg = catalog.kerbal_mass_kg();
    let v = world.launch_craft(catalog, craft, nowhere()).map_err(|e| e.to_string())?;
    world.vessels.get_mut(&v).ok_or("no vessel")?.assume_flown = true;
    let mut seated = Vec::new();
    for (i, (part, seat)) in crew.iter().enumerate() {
        let name = format!("Preview Crew {}", i + 1);
        world.roster.push(Kerbal { name: name.clone(), r#trait: Trait::Tourist, gender: 0, veteran: false, fate: Fate::Alive });
        seated.push((*part, *seat, name));
    }
    world.seat_crew(v, &seated).map_err(|e| e.to_string())?;
    Ok((world, v))
}

/// What a craft that is not the editor's document gives (the Launch
/// dialog's composed vehicle) with a kerbal in each of `crew`'s seats
/// ((part index in the craft, seat)): each stage's figures, in firing
/// order, as [`vessel_stages`] gives them for the vessel it launches as,
/// and its mass at launch, kg.
pub fn craft_stages(catalog: &Catalog, craft: &CraftDef, crew: &[(usize, u32)]) -> Result<(Vec<StagePreview>, f64), String> {
    let (world, v) = scratch_launch(catalog, craft, crew)?;
    let mass = world.vessel_mass(v);
    let figures = vessel_stages(&world, v);
    match figures.problem {
        Some(why) => Err(why),
        None => Ok((figures.stages, mass)),
    }
}

/// Nowhere in particular: no body, always lit, nothing to orbit.
fn nowhere() -> Kinematics {
    Kinematics {
        body: u32::MAX,
        position: [0.0; 3],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Orbiting,
    }
}

/// Fire the vessel's next stage, as `core::op_stage` does. `false` if
/// there was none to fire.
fn fire(world: &mut World, sims: &mut Sims, bodies: &nova_sim::Ephemeris, v: VesselId) -> bool {
    let Some(vessel) = world.vessels.get_mut(&v) else { return false };
    if vessel.stages.is_empty() {
        return false;
    }
    let stage = vessel.stages.remove(0);
    let cuts = vessel.decoupler_cuts();
    let mut separate = Vec::new();
    for id in &stage.parts {
        let Some(part) = vessel.part_mut(*id) else { continue };
        part.fired = true;
        if part.def().is_some_and(|d| d.engine.is_some()) {
            part.ignited = true;
        }
        if let Some(cut) = cuts.get(id) {
            separate.push(*cut);
        }
    }
    vessel.dirty = true;
    for part in separate {
        if world.find_part(part) != Some(v) || world.vessels.get(&v).is_some_and(|x| x.root() == part) {
            continue;
        }
        // What is dropped counts for nothing after.
        if let Ok(piece) = world.separate(v, part) {
            world.vessels.remove(&piece);
        }
    }
    sims.sync(world, bodies);
    true
}

/// A vessel's figures in flight: what is burning now and what each stage
/// still to fire gives from here on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VesselFigures {
    /// In the order of `Vessel::stages`.
    pub stages: Vec<StagePreview>,
    /// What is burning already, from now until the next stage would be
    /// fired (STAGE-60); `None` when nothing gives thrust. Its `stage` is 0:
    /// it is no stage's, that stage has fired.
    pub burning: Option<StagePreview>,
    /// Why the burn could not be worked out (the figures are then zero).
    pub problem: Option<String>,
}

/// What a vessel in flight gives (specs/design/staging.md STAGE-40,
/// STAGE-29): the editor's burn, on a copy of the vessel as it is now, at
/// full throttle. What is burning already burns first, until the next
/// stage would be fired; then each stage fires in order and burns.
///
/// Pure and deterministic, a function of the vessel and the world's UT.
pub fn vessel_stages(world: &World, vessel: VesselId) -> VesselFigures {
    let Some(live) = world.vessels.get(&vessel) else { return VesselFigures::default() };
    let zero = || live.stages.iter().map(|s| StagePreview { stage: s.id, ..StagePreview::default() }).collect::<Vec<_>>();
    match burn_vessel(world, live) {
        Ok((burning, stages)) => VesselFigures { stages, burning: (burning.delta_v > 0.0).then_some(burning), problem: None },
        Err(why) => VesselFigures { stages: zero(), burning: None, problem: Some(why) },
    }
}

fn burn_vessel(world: &World, live: &crate::world::Vessel) -> Result<(StagePreview, Vec<StagePreview>), String> {
    let mut scratch = World::new("preview");
    // Whoever is aboard weighs what they weigh (CREW-16); the vessel is
    // burnt as flown, with authority or without (STAGE-29).
    scratch.roster = world.roster.clone();
    scratch.kerbal_mass_kg = world.kerbal_mass_kg;
    scratch.ut = world.ut;
    scratch.next_vessel_id = world.next_vessel_id;
    scratch.next_part_id = world.next_part_id;
    let mut v = live.clone();
    v.kinematics = nowhere();
    v.orbit = None;
    v.trajectory = Default::default();
    v.surface = None;
    v.throttle = 1.0;
    v.dirty = true;
    v.sunlit = true;
    v.sunlight = 1.0;
    v.ambient_atm = 0.0;
    v.fault = None;
    v.assume_flown = true;
    let id = v.id;
    let order: Vec<StageId> = v.stages.iter().map(|s| s.id).collect();
    scratch.vessels.insert(id, v);
    let bodies = nova_sim::Ephemeris::new(Vec::new());
    let mut sims = Sims::with_workers(1);
    sims.sync(&mut scratch, &bodies);
    // Its own fault says what failed in the solver's terms; the player is
    // told what it means.
    if scratch.vessels.get(&id).is_some_and(|x| x.fault.is_some()) {
        return Err("the vessel's resources cannot be simulated".to_string());
    }
    // What is burning already, to the moment the next stage would fire.
    let mut burning = StagePreview::default();
    burn_stage(&mut scratch, &mut sims, &bodies, id, &mut burning)?;
    let mut out = Vec::with_capacity(order.len());
    for stage in order {
        let mut preview = StagePreview { stage, ..StagePreview::default() };
        if fire(&mut scratch, &mut sims, &bodies, id) {
            burn_stage(&mut scratch, &mut sims, &bodies, id, &mut preview)?;
        }
        out.push(preview);
    }
    Ok((burning, out))
}

/// Burn the vessel's current stage until the next stage that drops tanks
/// would be fired, or nothing gives thrust.
fn burn_stage(world: &mut World, sims: &mut Sims, bodies: &nova_sim::Ephemeris, v: VesselId, p: &mut StagePreview) -> Result<(), String> {
    let mass = |w: &World| w.vessel_mass(v);
    let thrust = |w: &World| w.vessels.get(&v).map_or(0.0, |x| x.parts.iter().map(|q| q.thrust()).sum::<f64>());
    p.start_mass = mass(world);
    // The tanks whose emptying ends the stage: those the next firing that
    // cuts something drops; without one, every tank.
    let trigger: BTreeSet<PartId> = {
        let x = world.vessels.get(&v).ok_or("no vessel")?;
        let cuts = x.decoupler_cuts();
        let discard = x.discard_stages();
        let next = x.stages.iter().enumerate().find(|(_, s)| s.parts.iter().any(|id| cuts.contains_key(id))).map(|(i, _)| x.stage_number(i));
        x.parts.iter().filter(|q| next.is_none_or(|n| discard.get(&q.id) == Some(&n))).map(|q| q.id).collect()
    };
    let flowing = |w: &World| -> bool {
        w.vessels.get(&v).is_some_and(|x| {
            x.parts.iter().filter(|q| trigger.contains(&q.id)).flat_map(|q| &q.tanks).any(|t| t.density > 0.0 && (t.level.rate + t.boiloff_rate).abs() > STOPPED)
        })
    };
    let started = world.ut;
    let mut first = true;
    for _ in 0..MAX_EVENTS {
        let f = thrust(world);
        if !(f > NO_THRUST) || !flowing(world) {
            break;
        }
        if first {
            p.thrust = f;
            p.twr = f / (p.start_mass * G0);
            first = false;
        }
        let m0 = mass(world);
        let rate = -world.vessels.get(&v).map_or(0.0, |x| x.parts.iter().map(|q| q.mass(world.ut, world.kerbal_mass_kg).rate).sum::<f64>());
        let next = sims.next_event(v).filter(|t| t.is_finite() && *t > world.ut).unwrap_or(started + MAX_BURN).min(started + MAX_BURN);
        let ut = world.ut;
        sims.advance(world, bodies, next);
        let m1 = mass(world);
        p.delta_v += if rate > 0.0 && m1 > 0.0 && m0 > m1 { f / rate * (m0 / m1).ln() } else if m0 > 0.0 { f / m0 * (next - ut) } else { 0.0 };
        if next >= started + MAX_BURN {
            return Err("a stage burns without end".into());
        }
    }
    p.burn_time = world.ut - started;
    p.end_mass = mass(world);
    if p.delta_v == 0.0 {
        p.twr = 0.0;
        p.thrust = 0.0;
    }
    Ok(())
}
