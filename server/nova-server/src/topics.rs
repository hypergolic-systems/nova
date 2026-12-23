//! The topic channel's server side, without the transport: what each topic's
//! payload is, which subscriptions a connection holds, and how a set of
//! world changes becomes the events of one `ServerMessage`
//! (specs/topic-protocol.md).

use std::collections::{BTreeMap, BTreeSet};

use nova_proto::topics as pb;
use pb::server_event::Kind as Ev;
use pb::topic_data::Payload;
use pb::{AbsentReason, TopicKind};

use crate::catalog::Catalog;
use crate::craft::CraftDoc;
use crate::orbit;
use crate::trajectory::{self, EventKind, PatchEnd};
use crate::world::{self, Orbit, PartId, Scene, Situation, Vessel, VesselId, VesselKind, World};
use nova_sim::Ephemeris;

/// What a topic's payload is made from, besides the clock.
pub struct View<'a> {
    pub world: &'a World,
    pub catalog: &'a Catalog,
    pub bodies: &'a Ephemeris,
    /// The vessels the KSP client has materialised.
    pub bubble: &'a BTreeSet<VesselId>,
    /// The osculating orbit of each vessel KSP's physics holds, as last
    /// looked at.
    pub osculating: &'a BTreeMap<VesselId, Orbit>,
    /// The open craft document's history: how far it can be undone and
    /// redone.
    pub history: (usize, usize),
    /// Whether it differs from what was last saved or opened, and the
    /// file that was (`EditorCraft.unsaved`, `saved_file`).
    pub unsaved: bool,
    pub saved_file: &'a str,
    /// The craft files there are.
    pub craft_files: &'a [nova_proto::control::CraftSummary],
    /// The launch being set up, if one is (LAUNCH_SETUP).
    pub launch_setup: Option<&'a pb::LaunchSetup>,
    /// The editor's previews of the open document, as of its revision.
    pub preview: Option<&'a crate::preview::Preview>,
    /// The editor's aerodynamic analysis of the open document at the
    /// session's condition (EDITOR_AERO), if it is worked out.
    pub editor_aero: Option<&'a pb::EditorAero>,
    /// The figures of the stages still to fire of the vessels whose
    /// staging is to be sent ([`crate::preview::vessel_stages`]).
    pub staging: &'a BTreeMap<VesselId, VesselPreview>,
    /// The world-level communications network (COMM-1..COMM-16).
    pub comms: &'a crate::comms::CommsNetwork,
    /// The file each vessel is sending home, as its packet (science.md SCI-7).
    pub science_packets: &'a BTreeMap<VesselId, (crate::comms::JobId, String)>,
    /// The joint gauges KSP has been told (PartUpdates), by the part on
    /// the child's side: those at a tenth of their strength or more
    /// (design §5.6). `VESSEL_STRESS` lists the same.
    pub gauges: &'a BTreeMap<PartId, (f32, f32)>,
}

/// What [`crate::preview::vessel_stages`] gives for a vessel.
pub type VesselPreview = crate::preview::VesselFigures;

pub type ConnId = u64;

/// Most subscriptions one connection may hold. A UI holds a few dozen.
pub const MAX_SUBSCRIPTIONS: usize = 4096;

/// The clock as the topic reports it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ClockFrame {
    pub ut: f64,
    pub rate: f64,
    pub paused: bool,
    pub server_time: f64,
    pub epoch: u32,
}

/// One connection's protocol state.
#[derive(Debug, Default)]
pub struct TopicConn {
    pub welcomed: bool,
    /// Wire subscription id to topic.
    pub subs: BTreeMap<u32, (TopicKind, u32)>,
}

/// World changes since the last flush, from one cause. Everything here goes
/// out in one `ServerMessage` per connection.
#[derive(Debug, Default)]
pub struct Pending {
    /// The timeline was replaced: re-answer everything, clock first.
    pub reset: bool,
    pub clock: bool,
    pub session: bool,
    /// Vessels created or renamed.
    pub upserted: BTreeSet<VesselId>,
    /// Vessels that ceased to exist: why, and what they merged into.
    pub removed: BTreeMap<VesselId, (AbsentReason, VesselId)>,
    /// Vessels whose part set or tree changed.
    pub structure: BTreeSet<VesselId>,
    /// Vessels whose summary changed (a fault raised or cleared, its
    /// situation, its orbit, whether it is materialised).
    pub summary: BTreeSet<VesselId>,
    /// Vessels whose trajectory changed.
    pub orbit: BTreeSet<VesselId>,
    /// Vessels whose stages still to fire changed (a stage fired, a
    /// reorder). A structure change counts as one too.
    pub staging: BTreeSet<VesselId>,
    /// Vessels whose communications state (path-to-home or antenna status)
    /// changed.
    pub comms: BTreeSet<VesselId>,
    /// Vessels whose engines changed what they are doing (state, thrust),
    /// or whose throttle moved.
    pub propulsion: BTreeSet<VesselId>,
    /// Vessels whose stage figures are to be worked out again (an engine
    /// burning: §5.7), though their stages have not changed.
    pub figures: BTreeSet<VesselId>,
    /// Vessels whose heat changed (thermal.md).
    pub thermal: BTreeSet<VesselId>,
    /// Vessels whose instruments, files or transmission changed (science.md).
    pub science: BTreeSet<VesselId>,
    /// Vessels whose SAS or RCS switch, or whose authority, changed
    /// (control.md).
    pub control: BTreeSet<VesselId>,
    /// Vessels whose loaded joints changed, due a `VESSEL_STRESS` frame
    /// (the core caps the rate).
    pub stress: BTreeSet<VesselId>,
    /// Vessels whose landing legs are due a `VESSEL_LEGS` frame (as
    /// `stress`).
    pub legs: BTreeSet<VesselId>,
    /// The editor's craft document changed, appeared or went.
    pub editor: bool,
    /// The definitions in use changed.
    pub catalog: bool,
    /// The set of craft files changed.
    pub craft_files: bool,
    /// The launch being set up changed, appeared or went.
    pub launch_setup: bool,
    /// The editor's aerodynamic analysis was worked out again, or went.
    pub editor_aero: bool,
    /// Per vessel: parts whose tank state changed, and parts that left.
    pub tanks: BTreeMap<VesselId, (BTreeSet<PartId>, BTreeSet<PartId>)>,
    /// Per vessel: parts whose electrical state changed, and parts that left.
    pub power: BTreeMap<VesselId, (BTreeSet<PartId>, BTreeSet<PartId>)>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        !self.reset
            && !self.clock
            && !self.session
            && !self.editor
            && !self.catalog
            && !self.craft_files
            && !self.launch_setup
            && !self.editor_aero
            && self.upserted.is_empty()
            && self.removed.is_empty()
            && self.structure.is_empty()
            && self.summary.is_empty()
            && self.orbit.is_empty()
            && self.staging.is_empty()
            && self.comms.is_empty()
            && self.propulsion.is_empty()
            && self.figures.is_empty()
            && self.thermal.is_empty()
            && self.science.is_empty()
            && self.control.is_empty()
            && self.stress.is_empty()
            && self.legs.is_empty()
            && self.tanks.is_empty()
            && self.power.is_empty()
    }

    pub fn power_changed(&mut self, vessel: VesselId, parts: impl IntoIterator<Item = PartId>) {
        self.power.entry(vessel).or_default().0.extend(parts);
    }

    /// Parts that left a vessel leave every keyed topic of it.
    pub fn parts_removed(&mut self, vessel: VesselId, parts: &[PartId]) {
        self.tanks.entry(vessel).or_default().1.extend(parts.iter().copied());
        self.power.entry(vessel).or_default().1.extend(parts.iter().copied());
    }

    pub fn tanks_changed(&mut self, vessel: VesselId, parts: impl IntoIterator<Item = PartId>) {
        self.tanks.entry(vessel).or_default().0.extend(parts);
    }

}

pub fn scene_to_proto(scene: Scene) -> pb::Scene {
    match scene {
        Scene::MainMenu => pb::Scene::MainMenu,
        Scene::SpaceCenter => pb::Scene::SpaceCenter,
        Scene::Editor => pb::Scene::Editor,
        Scene::Flight => pb::Scene::Flight,
        Scene::TrackingStation => pb::Scene::TrackingStation,
    }
}

fn data(sub: u32, delta: bool, payload: Payload) -> pb::ServerEvent {
    pb::ServerEvent { kind: Some(Ev::Data(pb::TopicData { sub, delta, payload: Some(payload) })) }
}

fn absent(sub: u32, reason: AbsentReason, successor: u32) -> pb::ServerEvent {
    pb::ServerEvent { kind: Some(Ev::Absent(pb::TopicAbsent { sub, reason: reason as i32, successor })) }
}

fn clock_payload(c: &ClockFrame) -> Payload {
    Payload::Clock(pb::Clock { ut: c.ut, rate: c.rate, paused: c.paused, server_time: c.server_time, epoch: c.epoch })
}

fn situation(s: Situation) -> pb::Situation {
    match s {
        Situation::Prelaunch => pb::Situation::Prelaunch,
        Situation::Landed => pb::Situation::Landed,
        Situation::Splashed => pb::Situation::Splashed,
        Situation::Flying => pb::Situation::Flying,
        Situation::SubOrbital => pb::Situation::SubOrbital,
        Situation::Orbiting => pb::Situation::Orbiting,
        Situation::Escaping => pb::Situation::Escaping,
    }
}

fn kind(k: VesselKind) -> pb::VesselKind {
    match k {
        VesselKind::Debris => pb::VesselKind::Debris,
        VesselKind::Probe => pb::VesselKind::Probe,
        VesselKind::Ship => pb::VesselKind::Ship,
    }
}

fn elements(el: &nova_sim::OrbitalElements) -> pb::Elements {
    pb::Elements {
        semi_major_axis: el.semi_major_axis,
        eccentricity: el.eccentricity,
        inclination: el.inclination,
        lan: el.lan,
        argument_of_periapsis: el.arg_periapsis,
        mean_anomaly_at_epoch: el.mean_anomaly_at_epoch,
        epoch: el.epoch,
    }
}

/// The orbit shown for a vessel: its rails', or the osculating one.
fn shown_orbit(view: &View, v: &Vessel) -> Option<Orbit> {
    v.orbit.or_else(|| view.osculating.get(&v.id).copied())
}

/// Apoapsis (if the orbit comes back within the sphere of influence),
/// periapsis, both above the body's radius, and the period.
fn extent(bodies: &Ephemeris, o: &Orbit) -> (Option<f64>, f64, Option<f64>) {
    let Some(b) = trajectory::body(bodies, o.body) else { return (None, 0.0, None) };
    let returns = orbit::closed(&o.elements) && orbit::apoapsis(&o.elements) <= b.soi_radius;
    (
        returns.then(|| orbit::apoapsis(&o.elements) - b.radius),
        orbit::periapsis(&o.elements) - b.radius,
        returns.then(|| orbit::period(b.mu, &o.elements)),
    )
}

fn summary(view: &View, v: &Vessel) -> pb::VesselSummary {
    let body = v.orbit.map(|o| o.body).or(v.surface.map(|s| s.body)).unwrap_or(v.kinematics.body);
    pb::VesselSummary {
        id: v.id,
        name: v.name.clone(),
        fault: v.fault.clone().unwrap_or_default(),
        kind: kind(v.kind) as i32,
        situation: situation(v.kinematics.situation) as i32,
        body,
        body_name: trajectory::body(view.bodies, body).map(|b| b.name.clone()).unwrap_or_default(),
        orbit: shown_orbit(view, v).filter(|_| !v.landed()).map(|o| {
            let (apoapsis, periapsis, period) = extent(view.bodies, &o);
            pb::OrbitSummary {
                apoapsis,
                periapsis,
                period,
                inclination: o.elements.inclination,
                eccentricity: o.elements.eccentricity,
            }
        }),
        part_count: v.parts.len() as u32,
        crew: v.crew_count() as u32,
        launched_ut: v.launched_ut,
        on_rails: v.on_rails(),
        materialised: view.bubble.contains(&v.id),
    }
}

fn bodies_payload(bodies: &Ephemeris) -> Payload {
    Payload::Bodies(pb::BodyList {
        bodies: bodies
            .bodies()
            .iter()
            .map(|b| pb::Body {
                index: b.id.0,
                name: b.name.clone(),
                parent: b.parent.map_or(-1, |p| p.0 as i32),
                mu: b.mu,
                radius: b.radius,
                soi_radius: if b.soi_radius.is_finite() { b.soi_radius } else { 0.0 },
                atmosphere_depth: world::atmosphere_depth(b),
                rotation_period: if b.rotation.rotates { b.rotation.period_seconds } else { 0.0 },
                initial_rotation: b.rotation.initial_rotation_rad,
                orbit: b.orbit.as_ref().map(elements),
            })
            .collect(),
    })
}

fn patch(bodies: &Ephemeris, p: &trajectory::Patch) -> pb::OrbitPatch {
    let (apoapsis, periapsis, period) = extent(bodies, &p.orbit);
    let (end, next_body) = match p.end_kind {
        PatchEnd::Final => (pb::PatchEnd::Final, 0),
        PatchEnd::Escape { to } => (pb::PatchEnd::Escape, to),
        PatchEnd::Encounter { to } => (pb::PatchEnd::Encounter, to),
        PatchEnd::Impact => (pb::PatchEnd::Impact, 0),
        PatchEnd::Horizon => (pb::PatchEnd::Horizon, 0),
    };
    pb::OrbitPatch {
        body: p.orbit.body,
        elements: Some(elements(&p.orbit.elements)),
        mu: trajectory::body(bodies, p.orbit.body).map_or(0.0, |b| b.mu),
        start_ut: p.start,
        end_ut: p.end.is_finite().then_some(p.end),
        end: end as i32,
        next_body,
        periapsis,
        apoapsis,
        period,
    }
}

fn orbit_payload(view: &View, v: &Vessel) -> Payload {
    let bodies = view.bodies;
    let ut = view.world.ut;
    let mut out = pb::VesselOrbit { vessel: v.id, on_rails: v.on_rails(), ..Default::default() };
    if v.landed() {
        let (body, p) = v.position_at(bodies, ut);
        if let Some(b) = trajectory::body(bodies, body) {
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            if r > 0.0 {
                out.surface = Some(pb::SurfacePosition {
                    body,
                    latitude: (p[2] / r).clamp(-1.0, 1.0).asin(),
                    longitude: (p[1].atan2(p[0]) - world::meridian(b, ut)).rem_euclid(std::f64::consts::TAU),
                    altitude: r - b.radius,
                });
            }
        }
        return Payload::Orbit(out);
    }
    // On rails: the patches worked out. Under physics: the osculating orbit
    // alone, as a patch with no end in sight.
    let patches: Vec<trajectory::Patch> = if v.orbit.is_some() {
        v.trajectory.patches.clone()
    } else {
        view.osculating
            .get(&v.id)
            .map(|o| trajectory::Patch { orbit: *o, start: ut, end: f64::INFINITY, end_kind: PatchEnd::Final, ground_sought: false })
            .into_iter()
            .collect()
    };
    for (i, p) in patches.iter().enumerate() {
        out.patches.push(patch(bodies, p));
        let Some(b) = trajectory::body(bodies, p.orbit.body) else { continue };
        for e in trajectory::events(bodies, p, ut, world::atmosphere_depth(b)) {
            let recurring = matches!(e.kind, EventKind::Periapsis | EventKind::Apoapsis);
            // Of later patches only what ends them, and their periapsis.
            if i > 0 && e.kind == EventKind::Apoapsis {
                continue;
            }
            let (kind, body) = match e.kind {
                EventKind::Periapsis => (pb::OrbitEventKind::Periapsis, e.body),
                EventKind::Apoapsis => (pb::OrbitEventKind::Apoapsis, e.body),
                EventKind::Escape { to } => (pb::OrbitEventKind::Escape, to),
                EventKind::Encounter { to } => (pb::OrbitEventKind::Encounter, to),
                EventKind::AtmosphereEntry => (pb::OrbitEventKind::AtmosphereEntry, e.body),
                EventKind::Impact => (pb::OrbitEventKind::Impact, e.body),
            };
            let period = orbit::period(b.mu, &p.orbit.elements);
            let recurs = recurring && period.is_finite();
            out.events.push(pb::OrbitEvent {
                kind: kind as i32,
                ut: e.ut,
                body,
                period: if recurs { period } else { 0.0 },
                until: (recurs && p.end.is_finite() && p.end_kind != PatchEnd::Horizon).then_some(p.end),
            });
        }
    }
    out.events.sort_by(|a, b| a.ut.total_cmp(&b.ut));
    Payload::Orbit(out)
}

pub(crate) fn stage_preview(x: &crate::preview::StagePreview) -> pb::StagePreview {
    pb::StagePreview {
        delta_v: x.delta_v,
        twr: x.twr,
        thrust: x.thrust,
        burn_time: x.burn_time,
        start_mass: x.start_mass,
        end_mass: x.end_mass,
    }
}

/// A vessel's stages still to fire (STAGE-40), with their figures if they
/// have been worked out.
fn staging_payload(v: &Vessel, preview: Option<&VesselPreview>) -> Payload {
    let figures: BTreeMap<u32, &crate::preview::StagePreview> =
        preview.map(|p| p.stages.iter().map(|s| (s.stage, s)).collect()).unwrap_or_default();
    Payload::Staging(pb::VesselStaging {
        vessel: v.id,
        stages: v
            .stages
            .iter()
            .map(|s| pb::CraftStage { id: s.id, parts: s.parts.clone(), loose_parts: 0, preview: figures.get(&s.id).map(|x| stage_preview(x)) })
            .collect(),
        next: v.stages.first().map_or(0, |s| s.id),
        preview_problem: preview.and_then(|p| p.problem.clone()).unwrap_or_default(),
        burning: preview.and_then(|p| p.burning.as_ref()).map(stage_preview),
    })
}

fn structure_payload(v: &Vessel) -> Payload {
    Payload::Structure(pb::VesselStructure {
        vessel: v.id,
        name: v.name.clone(),
        revision: v.revision,
        parts: v
            .parts
            .iter()
            .map(|p| pb::PartNode { id: p.id, parent: p.parent, name: p.name.clone(), title: p.title().to_string() })
            .collect(),
    })
}

fn part_tanks(p: &crate::world::Part) -> pb::PartTanks {
    pb::PartTanks {
        part: p.id,
        tanks: p
            .tanks
            .iter()
            .enumerate()
            .map(|(i, t)| pb::Tank {
                index: i as u32,
                resource: t.resource.clone(),
                amount: Some(pb::Ramp {
                    ut: t.level.ut,
                    value: t.level.value,
                    rate: t.level.rate,
                    min: Some(0.0),
                    max: Some(t.capacity),
                }),
                capacity: t.capacity,
                tier: t.tier,
                cooling_stage: t.cooling_stage,
                cooling_max_stage: t.cooling_max_stage(),
                boiloff_rate: t.boiloff_rate,
                cooler_power: t.cooler_power().0,
                cooler_rated_power: t.cooler_power().1,
                cooler_heat: t.cooler_heat(),
            })
            .collect(),
    }
}

fn has_power(p: &crate::world::Part) -> bool {
    p.battery.is_some()
        || p.tanks.iter().any(|t| !t.cooler_stages.is_empty())
        || p.def().is_some_and(|d| {
            d.load_watts > 0.0
                || d.test_load_watts > 0.0
                || d.light_watts > 0.0
                || d.generator_watts > 0.0
                || d.solar.is_some()
                || d.fuel_cell.is_some()
                || d.antenna.is_some()
                || d.radiator.as_ref().is_some_and(|r| r.pump_w_per_w > 0.0)
                || d.thermometer_watts.is_some()
                || d.leg.as_ref().is_some_and(|l| l.motor_power_w > 0.0)
        })
}

fn ramp(l: &crate::world::Level, max: f64) -> pb::Ramp {
    pb::Ramp { ut: l.ut, value: l.value, rate: l.rate, min: Some(0.0), max: Some(max) }
}

fn gauge(g: crate::world::Gauge) -> i32 {
    (match g {
        crate::world::Gauge::Nominal => pb::ChargeGauge::Nominal,
        crate::world::Gauge::Caution => pb::ChargeGauge::Caution,
        crate::world::Gauge::Alert => pb::ChargeGauge::Alert,
    }) as i32
}

/// The vessel's batteries together, for `VesselPower.bus`.
fn bus(v: &Vessel) -> Option<pb::BusCharge> {
    let capacity: f64 = v.parts.iter().filter_map(|p| p.battery.as_ref()).map(|b| b.capacity).sum();
    v.parts.iter().any(|p| p.battery.is_some()).then(|| pb::BusCharge { capacity, gauge: gauge(v.bus_gauge) })
}

/// What each of a vessel's panels that is making power could give now, as a
/// share of its rating (POW-10, POW-11). It depends on the whole vessel:
/// worked out once for all the parts of a payload.
pub(crate) fn panel_share(v: &Vessel) -> f64 {
    let panels = v.sunlit && v.parts.iter().any(|p| p.def().is_some_and(|d| d.solar.is_some()));
    if panels { crate::thermal::layout(v, v.sunlight).solar * v.sunlight } else { 0.0 }
}

/// A part on the bus; `sun` is its vessel's [`panel_share`].
pub(crate) fn part_power(v: &Vessel, p: &crate::world::Part, ut: f64, sun: f64) -> pb::PartPower {
    use pb::PowerDeviceKind as Kind;
    let device = |kind: Kind, rated: f64, activity: f64, sign: f64, on: bool| pb::PowerDevice {
        kind: kind as i32,
        power: if activity == 0.0 { 0.0 } else { sign * rated * activity },
        rated_power: rated,
        on,
        available_power: rated,
        ..Default::default()
    };
    let mut devices = Vec::new();
    if let Some(d) = p.def() {
        let running = v.fault.is_none();
        if d.load_watts > 0.0 {
            devices.push(device(Kind::Load, d.load_watts, p.devices.load, -1.0, running));
        }
        if d.test_load_watts > 0.0 {
            devices.push(device(Kind::TestLoad, d.test_load_watts, p.devices.test_load, -1.0, running && p.test_load));
        }
        if d.light_watts > 0.0 {
            devices.push(device(Kind::Light, d.light_watts, p.devices.light, -1.0, running));
        }
        if let Some(l) = d.leg.as_ref().filter(|l| l.motor_power_w > 0.0) {
            devices.push(device(Kind::LandingLeg, l.motor_power_w, p.devices.leg, -1.0, running && p.leg.is_some_and(|l| l.wants())));
        }
        if d.generator_watts > 0.0 {
            match (d.rtg_half_life, p.rtg_since) {
                (Some(half_life), Some(since)) => {
                    // What it can give now; the solver's activity is a
                    // fraction of its output when new.
                    let factor = crate::catalog::rtg_decay(half_life, since, ut).0;
                    let now = d.generator_watts * factor;
                    devices.push(pb::PowerDevice {
                        power: d.generator_watts * p.devices.generator,
                        rtg: Some(pb::RtgDecay {
                            new_power: d.generator_watts,
                            year_loss: now * (1.0 - 2f64.powf(-crate::catalog::KERBIN_YEAR_SECONDS / half_life)),
                        }),
                        ..device(Kind::Rtg, now, 0.0, 1.0, running)
                    });
                }
                _ => devices.push(device(Kind::Generator, d.generator_watts, p.devices.generator, 1.0, running)),
            }
        }
        if let Some(solar) = &d.solar {
            let making = p.deploy.as_ref().is_none_or(|x| x.generating());
            let available = if running && v.sunlit && making { solar.watts * sun } else { 0.0 };
            devices.push(pb::PowerDevice {
                available_power: available,
                deploy: solar.deploy.as_ref().map(|dd| {
                    let x = p.deploy.unwrap_or(crate::world::Deploy::extended(0.0));
                    let state = if x.position.rate > 0.0 {
                        pb::DeployState::Extending
                    } else if x.position.rate < 0.0 {
                        pb::DeployState::Retracting
                    } else if x.position.value >= 1.0 {
                        pb::DeployState::Extended
                    } else {
                        pb::DeployState::Folded
                    };
                    pb::Deploy { state: state as i32, position: Some(ramp(&x.position, 1.0)), retractable: dd.retractable }
                }),
                ..device(Kind::SolarPanel, solar.watts, p.devices.solar, 1.0, running && v.sunlit && making)
            });
        }
        if let Some(cell) = &d.fuel_cell {
            devices.push(pb::PowerDevice {
                start_below: cell.start_below,
                stop_above: cell.stop_above,
                manifold: p.manifold.as_ref().map(|m| pb::Manifold {
                    level: Some(ramp(&m.level, m.capacity)),
                    capacity: m.capacity,
                    refilling: m.refilling,
                }),
                held_back: p.devices.fuel_cell_held_back,
                ..device(Kind::FuelCell, cell.watts, p.devices.fuel_cell, 1.0, running && p.fuel_cell_running)
            });
        }
        if let Some(ant) = &d.antenna {
            devices.push(device(Kind::Antenna, ant.tx_power_w, p.devices.antenna, -1.0, running && p.antenna_wants_power()));
        }
        if let Some(w) = d.thermometer_watts.filter(|w| *w > 0.0) {
            let on = p.thermometer.as_ref().is_some_and(|t| t.atm_enabled);
            devices.push(device(Kind::Thermometer, w, p.devices.thermometer, -1.0, running && on));
        }
        // A radiator's pump draws for the heat it rejects (POW-24, THERM-2).
        if let Some(r) = d.radiator.as_ref().filter(|r| r.pump_w_per_w > 0.0) {
            let rated = r.pump_w();
            let now = r.vacuum_w * r.pump_w_per_w * p.devices.radiator;
            devices.push(pb::PowerDevice {
                power: if now == 0.0 { 0.0 } else { -now },
                ..device(Kind::RadiatorPump, rated, 0.0, -1.0, running && p.radiator_out())
            });
        }
    }
    // The cryocoolers of its tanks, as one consumer.
    if p.tanks.iter().any(|t| !t.cooler_stages.is_empty()) {
        let (now, rated) = p.tanks.iter().map(|t| t.cooler_power()).fold((0.0, 0.0), |a, x| (a.0 + x.0, a.1 + x.1));
        devices.push(pb::PowerDevice {
            kind: Kind::Cryocooler as i32,
            power: if now == 0.0 { 0.0 } else { -now },
            rated_power: rated,
            available_power: rated,
            on: v.fault.is_none() && rated > 0.0,
            ..Default::default()
        });
    }
    pb::PartPower {
        part: p.id,
        battery: p.battery.as_ref().map(|b| pb::BatteryCharge {
            charge: Some(ramp(&b.level, b.capacity)),
            capacity: b.capacity,
            low: b.low,
            low_below: crate::catalog::BATTERY_LOW * b.capacity,
            ok_above: crate::catalog::BATTERY_OK * b.capacity,
            gauge: gauge(b.gauge),
            max_rate: p.def().and_then(|d| d.battery_max_rate).unwrap_or(0.0),
        }),
        devices,
    }
}

fn deploy_proto(d: crate::world::Deploy, retractable: bool) -> pb::Deploy {
    let state = if d.position.rate > 0.0 {
        pb::DeployState::Extending
    } else if d.position.rate < 0.0 {
        pb::DeployState::Retracting
    } else if d.position.value >= 1.0 {
        pb::DeployState::Extended
    } else {
        pb::DeployState::Folded
    };
    pb::Deploy { state: state as i32, position: Some(ramp(&d.position, 1.0)), retractable }
}

/// How a vessel is flown (control.md): the switches, the control point,
/// whether it is in control and its authority.
pub fn control_payload(v: &Vessel, roster: &[crate::world::Kerbal]) -> Payload {
    let vec = |a: [f64; 3]| Some(pb::Vec3d { x: a[0], y: a[1], z: a[2] });
    let a = &v.attitude.authority;
    Payload::Control(pb::VesselControl {
        vessel: v.id,
        sas: v.attitude.sas,
        sas_mode: pb::SasMode::Hold as i32,
        rcs: v.attitude.rcs,
        control_point: v.control_point(roster).unwrap_or(0),
        in_control: v.in_control(roster),
        torque_pos: vec(a.torque_pos),
        torque_neg: vec(a.torque_neg),
        force_pos: vec(a.force_pos),
        force_neg: vec(a.force_neg),
        frame: match v.attitude.frame {
            crate::world::ReferenceFrame::Surface => pb::ReferenceFrame::Surface,
            crate::world::ReferenceFrame::Orbit => pb::ReferenceFrame::Orbit,
        } as i32,
    })
}

fn comms_payload(v: &Vessel, roster: &[crate::world::Kerbal], net: &crate::comms::CommsNetwork, ut: f64) -> Payload {
    let s = net.summary(v.id);
    let primary = v.primary_probe().map(|p| p.id);
    // Its consoles' broadcast (COMM-19): target and delivered.
    let remote = net.jobs().iter().find_map(|j| match j {
        crate::comms::CommsJob::Broadcast { source, topic, target_rate_bps, allocated_rate_bps, status: crate::comms::JobStatus::Active, .. }
            if *source == crate::comms::EndpointId::Vessel(v.id) && topic == crate::core::COMMAND_TOPIC =>
        {
            Some((*target_rate_bps, *allocated_rate_bps))
        }
        _ => None,
    });
    let antennas = v
        .parts
        .iter()
        .filter_map(|p| {
            let ant = p.def()?.antenna.as_ref()?;
            let deploy = ant.deploy.as_ref().map(|dd| {
                let d = p.antenna_deploy.unwrap_or_else(|| crate::world::Deploy::folded(0.0));
                deploy_proto(d, dd.retractable)
            });
            Some(pb::AntennaStatus {
                part: p.id,
                tx_power_w: ant.tx_power_w,
                gain: ant.gain,
                max_rate_bps: ant.max_rate_bps,
                ref_distance_m: ant.ref_distance_m,
                deploy,
                relay_mode: p.antenna_relay,
                tripped: p.antenna_tripped,
                originating: p.antenna_originating,
                power_w: ant.tx_power_w * p.devices.antenna,
            })
        })
        .collect();
    Payload::Comms(pb::VesselComms {
        vessel: v.id,
        has_path: s.is_some_and(|x| x.has_path),
        peer_label: s.map(|x| x.peer_label.clone()).unwrap_or_default(),
        link_rate_bps: s.map_or(0.0, |x| x.link_rate_bps),
        link_max_rate_bps: s.map_or(0.0, |x| x.link_max_rate_bps),
        link_snr: s.map_or(0.0, |x| x.link_snr),
        link_snr_floor: s.map_or(0.0, |x| x.link_snr_floor),
        bottleneck_bps: s.map_or(0.0, |x| x.bottleneck_bps),
        slowest_hop: s.map(|x| x.slowest_hop.clone()).unwrap_or_default(),
        direct_snr: s.map_or(0.0, |x| x.direct_snr),
        direct_rate_bps: s.map_or(0.0, |x| x.direct_rate_bps),
        direct_max_rate_bps: s.map_or(0.0, |x| x.direct_max_rate_bps),
        antennas,
        stores: v
            .parts
            .iter()
            .filter_map(|p| p.commands.map(|l| (p, l)))
            .map(|(p, l)| pb::CommandStore {
                part: p.id,
                held: Some(ramp(&l.level, l.capacity)),
                capacity: l.capacity,
                refill: l.refill,
                decay: l.decay,
                primary: primary == Some(p.id),
            })
            .collect(),
        authority: v.authority(roster, ut),
        authority_source: v.authority_source(roster, ut).key().to_string(),
        remote_budget: v.remote_budget(roster),
        remote_onboard: v.primary_probe().and_then(|p| p.commands).map_or(0.0, |l| l.onboard),
        remote_broadcast_offered: remote.map_or(0.0, |j| j.0 / 8.0),
        remote_broadcast_delivered: remote.map_or(0.0, |j| j.1 / 8.0),
    })
}

/// A vessel's engines and what each is doing (ENG-20).
fn propulsion_payload(v: &Vessel, roster: &[crate::world::Kerbal], ut: f64) -> Payload {
    use crate::world::EngineState as S;
    Payload::Propulsion(pb::VesselPropulsion {
        vessel: v.id,
        engines: v
            .parts
            .iter()
            .filter_map(|p| p.def().and_then(|d| d.engine.as_ref()).map(|e| (p, e)))
            .map(|(p, e)| pb::EngineStatus {
                part: p.id,
                state: match crate::world::engine_state(v, p, roster, ut) {
                    S::Off => pb::EngineState::Off,
                    S::Idle => pb::EngineState::Idle,
                    S::Burning => pb::EngineState::Burning,
                    S::FlamedOut => pb::EngineState::FlamedOut,
                } as i32,
                thrust: p.thrust(),
                rated_thrust: e.max_thrust,
                solid: e.solid,
                shut_down: p.ignited && p.shut_down,
            })
            .collect(),
        throttle: v.throttle,
    })
}

/// A vessel's heat: what makes it, what takes it away and its coolant
/// (thermal.md THERM-6).
fn thermal_payload(v: &Vessel, ut: f64) -> Payload {
    let mut out = pb::VesselThermal { vessel: v.id, ..Default::default() };
    let coolant = crate::thermal::coolant_def(&v.parts);
    out.coolant = v.coolant.map(|c| pb::CoolantStatus { litres: c.litres, capacity: c.capacity_j, cold: Some(ramp(&c.cold, c.capacity_j)) });
    let shares = crate::thermal::layout(v, v.sunlight);
    for p in &v.parts {
        let Some(d) = p.def() else { continue };
        if let (Some(h), Some(held)) = (&d.rtg_heat, p.rtg_heat) {
            let factor = match (d.rtg_half_life, p.rtg_since) {
                (Some(half_life), Some(since)) => crate::catalog::rtg_decay(half_life, since, ut).0,
                _ => 1.0,
            };
            let made = h.waste_w(d.generator_watts) * factor;
            let passive = h.vacuum_rejection_w * p.devices.rtg_passive;
            let outlet = h.max_heat_out_w * p.devices.rtg_outlet;
            out.rtgs.push(pb::RtgThermal {
                part: p.id,
                heat: made,
                passive,
                outlet,
                held: Some(ramp(&held, h.capacity_j())),
                thermal_mass: h.thermal_mass_j_per_k,
                max_temp_c: h.max_temp_c,
                max_passive: crate::thermal::rating_w(h.vacuum_rejection_w, h.atm_rejection_w, 1.0, v.ambient_atm),
                max_outlet: h.max_heat_out_w,
            });
            // Only what it passes on reaches the bus the totals are of.
            out.made += outlet;
        }
        if let Some(cell) = d.fuel_cell.as_ref().filter(|c| c.waste_heat_w > 0.0) {
            let heat = cell.waste_heat_w * p.devices.fuel_cell;
            out.fuel_cells.push(pb::FuelCellHeat { part: p.id, heat, held_back: p.devices.fuel_cell_held_back });
            out.made += heat;
        }
        if let Some(e) = &d.evaporator {
            let cooling = e.cooling_w * p.devices.evaporator;
            out.evaporators.push(pb::EvaporatorStatus {
                part: p.id,
                on: p.evaporator_on,
                cooling,
                rated: e.cooling_w,
                litres_per_s: coolant.map_or(0.0, |c| cooling / c.evaporation_j_per_l),
            });
        }
        if let Some(r) = &d.radiator {
            let rejecting = r.vacuum_w * p.devices.radiator;
            // Its rating where the vessel is now, in sunlight or shadow.
            let (sunlit, shaded) = crate::thermal::radiator_ratings(r, shares.radiator(p.id), v.ambient_atm);
            let rating = if v.sunlit { sunlit } else { shaded };
            out.radiators.push(pb::RadiatorStatus {
                part: p.id,
                rejecting,
                capacity: rating,
                pump: rejecting * r.pump_w_per_w,
                out: p.radiator_out(),
                rated: r.vacuum_w.max(r.atm_w),
                deploy: r.deploy.as_ref().map(|dd| deploy_proto(p.deploy.unwrap_or(crate::world::Deploy::extended(0.0)), dd.retractable)),
            });
            out.rejecting += rejecting;
            if p.radiator_out() {
                out.capacity += rating;
            }
        }
        for (ti, t) in p.tanks.iter().enumerate().filter(|(_, t)| !t.cooler_stages.is_empty()) {
            let heat = t.cooler_heat();
            let wanted: f64 = t.cooler_stages.iter().take(t.cooling_stage as usize).map(|c| c.heat).sum();
            out.coolers.push(pb::CoolerHeat { part: p.id, tank: ti as u32, heat, wanted });
            out.made += heat;
        }
    }
    Payload::Thermal(out)
}

/// Who is aboard, part by part (crew.md CREW-7).
fn crew_payload(world: &crate::world::World, v: &Vessel) -> Payload {
    Payload::Crew(pb::VesselCrew {
        vessel: v.id,
        parts: v
            .parts
            .iter()
            .filter(|p| p.def().is_some_and(|d| !d.seats.is_empty()) || p.crew.iter().any(Option::is_some))
            .map(|p| {
                let defs = p.def().map_or(&[][..], |d| &d.seats[..]);
                let member = |name: &String| {
                    let k = world.roster.iter().find(|k| &k.name == name);
                    pb::CrewMember {
                        name: name.clone(),
                        r#trait: k.map_or("", |k| k.r#trait.name()).to_string(),
                        veteran: k.is_some_and(|k| k.veteran),
                        gender: k.map_or(0, |k| k.gender),
                    }
                };
                pb::CrewPart {
                    part: p.id,
                    seats: (0..defs.len().max(p.crew.len()))
                        .map(|i| pb::CrewSeat {
                            title: p.seat_titles.get(i).cloned().unwrap_or_default(),
                            console: defs.get(i).and_then(|s| s.console).map_or("", |c| c.key()).to_string(),
                            kerbal: p.crew.get(i).and_then(Option::as_ref).map(member),
                        })
                        .collect(),
                }
            })
            .collect(),
    })
}

/// A vessel's instruments, files and transmission (science.md SCI-9).
fn science_payload(view: &View, v: &Vessel) -> Payload {
    let world = view.world;
    let place = trajectory::body(view.bodies, v.kinematics.body).map(|b| {
        let p = v.kinematics.position;
        (b.name.clone(), (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - b.radius)
    });
    let stored = |subject: &str| -> f64 { v.parts.iter().flat_map(|p| &p.files).filter(|f| f.subject == subject).map(|f| f.fidelity).fold(0.0, f64::max) };
    let archived = |subject: &str| -> f64 { world.archive.get(subject).map_or(0.0, |r| r.file.fidelity) };
    let mut out = pb::VesselScience { vessel: v.id, ..Default::default() };
    for p in &v.parts {
        if let Some(t) = &p.thermometer {
            let (body, alt) = place.clone().unwrap_or_default();
            let mut bottom = crate::science::SURFACE_FLOOR_M;
            let layers = crate::science::layers(&body)
                .iter()
                .map(|&(name, top)| {
                    let subject = crate::science::subject(crate::science::ATM_PROFILE, &body, name);
                    let l = pb::LayerStatus { name: name.to_string(), bottom, top, stored: stored(&subject), archived: archived(&subject) };
                    bottom = top;
                    l
                })
                .collect();
            out.instruments.push(pb::Instrument {
                part: p.id,
                experiment: crate::science::ATM_PROFILE.to_string(),
                enabled: t.atm_enabled,
                layer: crate::science::layer_at(&body, alt).map(|l| l.0.to_string()).unwrap_or_default(),
                body,
                layers,
            });
        }
        if let Some(capacity) = p.def().and_then(|d| d.data_storage_bytes) {
            out.storages.push(pb::ScienceStorage {
                part: p.id,
                capacity,
                used: p.files.iter().map(|f| f.bytes).sum(),
                files: p
                    .files
                    .iter()
                    .map(|f| pb::StoredFile { subject: f.subject.clone(), experiment: f.experiment.clone(), fidelity: f.fidelity, complete: f.complete, min_alt: f.min_alt, max_alt: f.max_alt })
                    .collect(),
            });
        }
    }
    if let Some((job, subject)) = view.science_packets.get(&v.id) {
        if let Some(crate::comms::CommsJob::Packet { total_bytes, delivered_bytes, allocated_rate_bps, .. }) = view.comms.job(*job) {
            let at = view.comms.solved_ut().unwrap_or(world.ut);
            out.sending = Some(pb::Transmission {
                subject: subject.clone(),
                bytes: *total_bytes as f64,
                sent: Some(pb::Ramp { ut: at, value: *delivered_bytes as f64, rate: allocated_rate_bps / 8.0, min: Some(0.0), max: Some(*total_bytes as f64) }),
            });
        }
    }
    Payload::Science(out)
}

/// The joints of `v` at a tenth of their strength or more, in part order,
/// as KSP's bars are told them (`gauges`; topic-protocol §5.15, VES-2).
pub fn stress_joints(v: &Vessel, gauges: &BTreeMap<PartId, (f32, f32)>) -> Vec<(PartId, (f32, f32))> {
    v.parts.iter().filter_map(|p| Some((p.id, *gauges.get(&p.id)?))).collect()
}

fn stress_payload(v: &Vessel, gauges: &BTreeMap<PartId, (f32, f32)>) -> Payload {
    Payload::Stress(pb::VesselStress {
        vessel: v.id,
        joints: stress_joints(v, gauges).into_iter().map(|(part, (force, torque))| pb::JointStress { part, force, torque }).collect(),
    })
}

/// A vessel's landing legs (LEG-17), its figures in steps of 0.02 of their
/// range so that one frame differs from the next only where a readout does.
pub fn vessel_legs(v: &Vessel, ut: f64) -> pb::VesselLegs {
    let step = |x: f64, of: f64| (x / of / 0.02).round() * 0.02 * of;
    let legs = v
        .parts
        .iter()
        .filter_map(|p| {
            let (d, l) = p.def()?.leg.as_ref().zip(p.leg.as_ref())?;
            let position = l.deploy.position.at(ut, 1.0);
            let end = if l.extend { 1.0 } else { 0.0 };
            let state = match (position == end, l.deploy.moving(), l.extend) {
                (true, _, true) => pb::LegState::Out,
                (true, _, false) => pb::LegState::Folded,
                (_, false, _) => pb::LegState::Stalled,
                (_, _, true) => pb::LegState::Extending,
                (_, _, false) => pb::LegState::Retracting,
            };
            Some(pb::Leg {
                part: p.id,
                state: state as i32,
                extended: l.extend,
                position: if position == end { end } else { step(position, 1.0) },
                down: l.down,
                load: step(l.load_n, d.strength_n),
                strength: d.strength_n,
                pressed: step(if l.out { l.up_m - l.short_m } else { 0.0 }, d.travel_m),
                travel: d.travel_m,
            })
        })
        .collect();
    pb::VesselLegs { vessel: v.id, legs }
}

/// The full state of one topic, or its absence.
pub fn snapshot(view: &View, clock: &ClockFrame, sub: u32, kind: TopicKind, id: u32) -> pb::ServerEvent {
    let world = view.world;
    match kind {
        TopicKind::Clock => data(sub, false, clock_payload(clock)),
        TopicKind::Session => data(
            sub,
            false,
            Payload::Session(pb::Session {
                scene: scene_to_proto(world.scene) as i32,
                active_vessel: world.active_vessel,
            }),
        ),
        TopicKind::Vessels => data(
            sub,
            false,
            Payload::Vessels(pb::VesselList {
                vessels: world.vessels.values().map(|v| summary(view, v)).collect(),
                removed: vec![],
            }),
        ),
        TopicKind::Bodies => data(sub, false, bodies_payload(view.bodies)),
        TopicKind::VesselOrbit => match world.vessels.get(&id) {
            Some(v) => data(sub, false, orbit_payload(view, v)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselStructure => match world.vessels.get(&id) {
            Some(v) => data(sub, false, structure_payload(v)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselStaging => match world.vessels.get(&id) {
            Some(v) => data(sub, false, staging_payload(v, view.staging.get(&id))),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselComms => match world.vessels.get(&id) {
            Some(v) => data(sub, false, comms_payload(v, &world.roster, view.comms, world.ut)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselControl => match world.vessels.get(&id) {
            Some(v) => data(sub, false, control_payload(v, &world.roster)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselPropulsion => match world.vessels.get(&id) {
            Some(v) => data(sub, false, propulsion_payload(v, &world.roster, world.ut)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselScience => match world.vessels.get(&id) {
            Some(v) => data(sub, false, science_payload(view, v)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselCrew => match world.vessels.get(&id) {
            Some(v) => data(sub, false, crew_payload(world, v)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselThermal => match world.vessels.get(&id) {
            Some(v) => data(sub, false, thermal_payload(v, world.ut)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselTanks => match world.vessels.get(&id) {
            Some(v) => data(
                sub,
                false,
                Payload::Tanks(pb::VesselTanks {
                    parts: v.parts.iter().filter(|p| !p.tanks.is_empty()).map(part_tanks).collect(),
                    removed: vec![],
                }),
            ),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselPower => match world.vessels.get(&id) {
            Some(v) => data(
                sub,
                false,
                Payload::Power(pb::VesselPower {
                    parts: {
                        let sun = panel_share(v);
                        v.parts.iter().filter(|p| has_power(p)).map(|p| part_power(v, p, world.ut, sun)).collect()
                    },
                    removed: vec![],
                    bus: bus(v),
                }),
            ),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::EditorCraft => match &world.editor {
            Some(doc) => data(sub, false, editor_payload(doc, view.history, view.unsaved, view.saved_file, view.preview)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::Catalog => data(sub, false, catalog_payload(view.catalog)),
        TopicKind::CraftFiles => data(
            sub,
            false,
            Payload::CraftFiles(pb::CraftFiles {
                crafts: view
                    .craft_files
                    .iter()
                    .map(|c| pb::CraftFileSummary {
                        name: c.name.clone(),
                        parts: c.parts,
                        stages: c.stages,
                        dry_mass: c.dry_mass,
                        loaded_mass: c.loaded_mass,
                        description: c.description.clone(),
                        saved_at: c.saved_at,
                        payload_slots: c.payload_slots,
                        adapters: c.adapters,
                        adapter_diameter: c.adapter_diameter,
                    })
                    .collect(),
            }),
        ),
        TopicKind::LaunchSetup => match view.launch_setup {
            Some(setup) => data(sub, false, Payload::LaunchSetup(setup.clone())),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::EditorAero => match view.editor_aero {
            Some(aero) => data(sub, false, Payload::EditorAero(aero.clone())),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselStress => match world.vessels.get(&id) {
            Some(v) => data(sub, false, stress_payload(v, view.gauges)),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::VesselLegs => match world.vessels.get(&id) {
            Some(v) => data(sub, false, Payload::Legs(vessel_legs(v, world.ut))),
            None => absent(sub, AbsentReason::Unknown, 0),
        },
        TopicKind::Unspecified => absent(sub, AbsentReason::Unknown, 0),
    }
}

/// What things are, for a UI (specs/topic-protocol.md §5.5): the resources,
/// and what each insulation tier costs.
pub fn catalog_payload(catalog: &Catalog) -> Payload {
    Payload::Catalog(pb::Catalog {
        resources: catalog
            .resources()
            .map(|r| pb::Resource {
                name: r.name.clone(),
                abbreviation: r.abbreviation.clone(),
                density: r.density,
                cryogenic: r.boiloff_per_second > 0.0,
                boiloff_per_second: r.boiloff_per_second,
                fluid: r.fluid,
                insulation: if r.boiloff_per_second > 0.0 {
                    (crate::catalog::TIER_MLI..=crate::catalog::TIER_ZBO)
                        .map(|tier| {
                            // The stages a tank of this resource can be set to.
                            let coolable = (1..=crate::catalog::cooling_max_stage(tier))
                                .take_while(|stage| crate::catalog::cooler_watts_per_litre(r, tier, *stage).0 > 0.0)
                                .count() as u32;
                            pb::ResourceInsulation {
                                tier,
                                stages: (0..=coolable)
                                    .map(|stage| {
                                        let (power, heat) = crate::catalog::cooler_watts_per_litre(r, tier, stage);
                                        pb::CoolingStage {
                                            boiloff_per_day: r.boiloff_per_second * crate::defs::SECONDS_PER_DAY * crate::catalog::boiloff_fraction(tier, stage),
                                            power_per_litre: power,
                                            heat_per_litre: heat,
                                        }
                                    })
                                    .collect(),
                            }
                        })
                        .collect()
                } else {
                    Vec::new()
                },
            })
            .collect(),
        insulation: (crate::catalog::TIER_MLI..=crate::catalog::TIER_ZBO)
            .map(|tier| {
                let max_stage = crate::catalog::cooling_max_stage(tier);
                let (name, abbreviation) = crate::catalog::insulation_name(tier);
                pb::Insulation {
                    tier,
                    volume_penalty: crate::defs::insulation_volume_penalty(tier),
                    cooling_max_stage: max_stage,
                    name: name.to_string(),
                    abbreviation: abbreviation.to_string(),
                    boiloff_fraction: (0..=max_stage).map(|stage| crate::catalog::boiloff_fraction(tier, stage)).collect(),
                }
            })
            .collect(),
        parts: catalog.parts().map(|p| part_info(p, catalog)).collect(),
        groups: part_groups(&catalog.groups, ""),
    })
}

/// The parts' tree as a UI draws it: each node's key the full path to it,
/// the form `PartInfo.group` names a node in.
fn part_groups(nodes: &[crate::catalog::GroupNode], parent: &str) -> Vec<pb::PartGroup> {
    nodes
        .iter()
        .map(|n| {
            let key = if parent.is_empty() { n.key.clone() } else { format!("{parent}.{}", n.key) };
            pb::PartGroup { children: part_groups(&n.children, &key), title: n.title.clone(), key }
        })
        .collect()
}

/// The open craft document as a UI draws it: the craft's parts and the
/// staging order (specs/topic-protocol.md §5.4). Loose parts are counted,
/// not listed.
pub fn editor_payload(doc: &CraftDoc, history: (usize, usize), unsaved: bool, saved_file: &str, preview: Option<&crate::preview::Preview>) -> Payload {
    // A preview of another revision is not this document's.
    let preview = preview.filter(|p| p.revision == doc.revision);
    let figures: BTreeMap<u32, &crate::preview::StagePreview> = preview.map(|p| p.stages.iter().map(|s| (s.stage, s)).collect()).unwrap_or_default();
    let in_craft: BTreeSet<PartId> = doc.craft_parts().map(|p| p.id).collect();
    let stage_of: BTreeMap<PartId, u32> =
        doc.stages.iter().flat_map(|s| s.parts.iter().map(move |p| (*p, s.id))).collect();
    let problem = doc.problem();
    let drawing = doc.engines_drawing_from();
    let leaves = doc.leaves_with();
    Payload::EditorCraft(pb::EditorCraft {
        revision: doc.revision,
        name: doc.name.clone(),
        root: doc.root().map_or(0, |p| p.id),
        parts: doc
            .craft_parts()
            .map(|p| {
                let def = p.def.as_deref();
                pb::CraftPart {
                    id: p.id,
                    parent: p.parent,
                    name: p.name.clone(),
                    title: p.title.clone(),
                    stage: stage_of.get(&p.id).copied().unwrap_or(0),
                    stageable: p.stageable(),
                    engine: def.is_some_and(|d| d.engine.is_some()),
                    decoupler: def.is_some_and(|d| d.decoupler.is_some()),
                    command: def.is_some_and(|d| d.command),
                    symmetry: p.symmetry.iter().copied().filter(|s| in_craft.contains(s)).collect(),
                    tanks: p
                        .loadout()
                        .iter()
                        .map(|t| pb::LoadoutTank { resource: t.resource.clone(), capacity: t.capacity, tier: t.tier, amount: t.amount })
                        .collect(),
                    dry_mass: p.dry_mass(),
                    tank_volume: def.and_then(crate::craft::tank_volume).unwrap_or(0.0),
                    tank_holds: def.and_then(|d| d.tank_volume.as_ref()).and_then(|v| v.holds.clone()).unwrap_or_default(),
                    tanks_uninitialised: p.uninitialised(),
                    propellants: p.engine().map(engine_propellants).unwrap_or_default(),
                    solid_motor: p.engine().is_some_and(|e| e.solid),
                    tank_engines: drawing.get(&p.id).cloned().unwrap_or_default(),
                    tank_loaded_for: if in_craft.contains(&p.config.loaded_for) { p.config.loaded_for } else { 0 },
                    tank_fixed: def.is_some_and(crate::craft::fixed_contents),
                    leaves_with: leaves.get(&p.id).copied().unwrap_or(crate::world::NEVER_DISCARDED),
                    tank_feeds: p.config.feeds.clone(),
                    max_thrust: p.engine().map_or(0.0, |e| e.max_thrust),
                    isp: p.engine().map_or(0.0, |e| e.isp),
                    rated_power: preview.and_then(|x| x.power.get(&p.id)).map(|x| rated_power(&x.devices)).unwrap_or_default(),
                    battery_capacity: def.and_then(|d| d.battery).unwrap_or(0.0),
                    has_antenna: def.is_some_and(|d| d.antenna.is_some()),
                    antenna_relay: p.config.antenna_relay,
                    has_leg: p.def.as_deref().is_some_and(|d| d.leg.is_some()),
                    legs_extended: p.config.legs_extended,
                    shape: p.config.shape.clone(),
                    seat_titles: p.config.seat_titles.clone(),
                }
            })
            .collect(),
        stages: doc
            .stages
            .iter()
            .map(|s| pb::CraftStage {
                id: s.id,
                parts: s.parts.iter().copied().filter(|p| in_craft.contains(p)).collect(),
                loose_parts: s.parts.iter().filter(|p| !in_craft.contains(p)).count() as u32,
                preview: figures.get(&s.id).map(|x| stage_preview(x)),
            })
            .collect(),
        loose_parts: doc.loose_parts().count() as u32,
        launchable: problem.is_none(),
        problem: problem.unwrap_or_default(),
        undo_steps: history.0 as u32,
        redo_steps: history.1 as u32,
        description: doc.description.clone(),
        unsaved,
        saved_file: saved_file.to_string(),
        power_budget: preview.map(|x| pb::PowerBudget { generation: x.generation, consumption: x.consumption, storage: x.storage }),
        thermal_budget: preview.map(|x| pb::ThermalBudget {
            made: x.thermal.made,
            rejected_vacuum: x.thermal.rejected_vacuum,
            rejected_sunlit: x.thermal.rejected_sunlit,
            coolant_j: x.thermal.coolant_j,
            evaporators: x.thermal.evaporators,
        }),
        preview_problem: preview.and_then(|x| x.problem.clone()).unwrap_or_default(),
    })
}

/// Rated figures as the wire has them.
fn rated_power(devices: &[(crate::preview::RatedKind, f64)]) -> Vec<pb::RatedPower> {
    use crate::preview::RatedKind as R;
    use pb::PowerDeviceKind as K;
    devices
        .iter()
        .map(|(kind, watts)| pb::RatedPower {
            kind: match kind {
                R::Avionics => K::Load,
                R::Solar => K::SolarPanel,
                R::FuelCell => K::FuelCell,
                R::Rtg => K::Rtg,
                R::Generator => K::Generator,
                R::Cryocooler => K::Cryocooler,
                R::Light => K::Light,
                R::Antenna => K::Antenna,
                R::ReactionWheel => K::ReactionWheel,
                R::IonEngine => K::IonEngine,
                R::RadiatorPump => K::RadiatorPump,
                R::LandingLeg => K::LandingLeg,
            } as i32,
            watts: *watts,
        })
        .collect()
}

/// What a part is, for the parts list (ENG-22, EDIT-36).
fn part_info(def: &crate::catalog::PartDef, catalog: &Catalog) -> pb::PartInfo {
    let loadout: &[crate::catalog::TankDef] = if crate::craft::fixed_contents(def) { &def.tanks } else { &[] };
    let power = crate::preview::rated_def(def, loadout, catalog);
    pb::PartInfo {
        name: def.name.clone(),
        title: def.title.clone(),
        dry_mass: def.dry_mass,
        command: def.command,
        decoupler: def.decoupler.is_some(),
        tank_volume: crate::craft::tank_volume(def).unwrap_or(0.0),
        engine: def.engine.as_ref().map(|e| pb::EngineInfo {
            class: def.unused.get("engine.class").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            max_thrust: e.max_thrust,
            isp: e.isp,
            gimbal_range: e.gimbal.as_ref().map(|g| g.range_deg).unwrap_or(0.0),
            propellants: engine_propellants(e),
            solid_motor: e.solid,
        }),
        rated_power: power.as_ref().map(|p| rated_power(&p.devices)).unwrap_or_default(),
        battery_capacity: def.battery.unwrap_or(0.0),
        group: def.group.clone(),
        antenna: def.antenna.as_ref().map(|a| pb::AntennaInfo {
            tx_power_w: a.tx_power_w,
            gain: a.gain,
            max_rate_bps: a.max_rate_bps,
            ref_distance_m: a.ref_distance_m,
            deployable: a.deploy.is_some(),
            retractable: a.deploy.as_ref().is_some_and(|d| d.retractable),
        }),
        shape: def.shape.as_ref().map(|s| pb::ShapeInfo {
            kind: s.kind.name().to_string(),
            dims: s.dims.iter().map(|(key, r)| pb::ShapeDim { key: key.clone(), min: r.min, max: r.max, default_value: r.default }).collect(),
        }),
        seats: def
            .seats
            .iter()
            .map(|s| pb::SeatInfo { console: s.console.map_or("", |c| c.key()).to_string(), remote_command_bytes_per_s: s.remote_command_bytes_per_s })
            .collect(),
        leg: def.leg.as_ref().map(|l| pb::LegInfo { rated_load: l.rated_load_n(), strength: l.strength_n, travel: l.travel_m, deploy_seconds: l.deploy_s }),
    }
}

/// What an engine burns, as shares by volume.
fn engine_propellants(engine: &crate::catalog::EngineDef) -> Vec<pb::EnginePropellant> {
    let total: f64 = engine.propellants.iter().map(|p| p.ratio).sum();
    engine
        .propellants
        .iter()
        .map(|p| pb::EnginePropellant { resource: p.resource.clone(), fraction: if total > 0.0 { p.ratio / total } else { 0.0 } })
        .collect()
}

/// The vessels whose `VESSEL_STAGING` some connection is owed a frame of
/// for `pending`: their figures are to be worked out before [`frames`].
pub fn staging_owed<'a>(conns: impl Iterator<Item = &'a TopicConn>, pending: &Pending) -> BTreeSet<VesselId> {
    conns
        .filter(|c| c.welcomed)
        .flat_map(|c| c.subs.values())
        .filter(|(kind, _)| *kind == TopicKind::VesselStaging)
        .map(|(_, id)| *id)
        .filter(|id| pending.reset || pending.upserted.contains(id) || pending.structure.contains(id) || pending.staging.contains(id) || pending.figures.contains(id))
        .collect()
}

/// The events one connection is owed for `pending`, in the order the
/// protocol requires.
pub fn frames(view: &View, clock: &ClockFrame, conn: &TopicConn, pending: &Pending) -> Vec<pb::ServerEvent> {
    let world = view.world;
    let mut out = Vec::new();
    if !conn.welcomed {
        return out;
    }
    if pending.reset {
        // §6.5: the Clock frame with the new epoch first, then a fresh answer
        // for every other live subscription.
        for (&sub, &(kind, id)) in conn.subs.iter().filter(|(_, (k, _))| *k == TopicKind::Clock) {
            out.push(snapshot(view, clock, sub, kind, id));
        }
        for (&sub, &(kind, id)) in conn.subs.iter().filter(|(_, (k, _))| *k != TopicKind::Clock) {
            out.push(snapshot(view, clock, sub, kind, id));
        }
        return out;
    }
    for (&sub, &(kind, id)) in &conn.subs {
        match kind {
            TopicKind::Clock if pending.clock => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::Session if pending.session => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::EditorCraft if pending.editor => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::Catalog if pending.catalog => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::CraftFiles if pending.craft_files => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::LaunchSetup if pending.launch_setup => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::EditorAero if pending.editor_aero => out.push(snapshot(view, clock, sub, kind, id)),
            TopicKind::Vessels
                if !pending.upserted.is_empty() || !pending.removed.is_empty() || !pending.summary.is_empty() =>
            {
                let changed: BTreeSet<VesselId> = pending.upserted.union(&pending.summary).copied().collect();
                out.push(data(
                    sub,
                    true,
                    Payload::Vessels(pb::VesselList {
                        vessels: changed.iter().filter_map(|v| world.vessels.get(v)).map(|v| summary(view, v)).collect(),
                        removed: pending.removed.keys().copied().collect(),
                    }),
                ));
            }
            TopicKind::VesselStructure
            | TopicKind::VesselTanks
            | TopicKind::VesselPower
            | TopicKind::VesselOrbit
            | TopicKind::VesselStaging
            | TopicKind::VesselComms
            | TopicKind::VesselPropulsion
            | TopicKind::VesselThermal
            | TopicKind::VesselCrew
            | TopicKind::VesselControl
            | TopicKind::VesselStress
            | TopicKind::VesselLegs
            | TopicKind::VesselScience => {
                if let Some(&(reason, successor)) = pending.removed.get(&id) {
                    out.push(absent(sub, reason, successor));
                } else if pending.upserted.contains(&id) {
                    // It came into existence: the subscription was absent.
                    out.push(snapshot(view, clock, sub, kind, id));
                } else if kind == TopicKind::VesselStructure {
                    if pending.structure.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselStaging {
                    if pending.structure.contains(&id) || pending.staging.contains(&id) || pending.figures.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselScience {
                    if pending.structure.contains(&id) || pending.science.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselControl {
                    // Control follows its parts (the control point, whether a
                    // part can still control) and their power (CTL-1).
                    if pending.structure.contains(&id) || pending.control.contains(&id) || pending.power.contains_key(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselStress {
                    // A structure change is a new set of joints.
                    if pending.structure.contains(&id) || pending.stress.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselLegs {
                    if pending.structure.contains(&id) || pending.legs.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselCrew {
                    // Crew move with their parts: a structure change.
                    if pending.structure.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselThermal {
                    // Heat follows power and tanks: a cooler's stage, a
                    // radiator's pump, a part leaving.
                    if pending.structure.contains(&id) || pending.thermal.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselPropulsion {
                    // A stage firing ignites engines; a separation takes some.
                    if pending.structure.contains(&id) || pending.staging.contains(&id) || pending.propulsion.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselComms {
                    if pending.structure.contains(&id) || pending.comms.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselOrbit {
                    if pending.orbit.contains(&id) {
                        out.push(snapshot(view, clock, sub, kind, id));
                    }
                } else if kind == TopicKind::VesselTanks {
                    let (Some((parts, removed)), Some(v)) = (pending.tanks.get(&id), world.vessels.get(&id)) else {
                        continue;
                    };
                    let entries: Vec<pb::PartTanks> = v
                        .parts
                        .iter()
                        .filter(|p| parts.contains(&p.id) && !p.tanks.is_empty())
                        .map(part_tanks)
                        .collect();
                    // A part cannot be both present and removed.
                    let removed: Vec<u32> = removed.iter().copied().filter(|p| v.part(*p).is_none()).collect();
                    if !entries.is_empty() || !removed.is_empty() {
                        out.push(data(sub, true, Payload::Tanks(pb::VesselTanks { parts: entries, removed })));
                    }
                } else {
                    let (Some((parts, removed)), Some(v)) = (pending.power.get(&id), world.vessels.get(&id)) else {
                        continue;
                    };
                    let sun = panel_share(v);
                    let entries: Vec<pb::PartPower> = v
                        .parts
                        .iter()
                        .filter(|p| parts.contains(&p.id) && has_power(p))
                        .map(|p| part_power(v, p, world.ut, sun))
                        .collect();
                    let removed: Vec<u32> = removed.iter().copied().filter(|p| v.part(*p).is_none()).collect();
                    if !entries.is_empty() || !removed.is_empty() {
                        out.push(data(sub, true, Payload::Power(pb::VesselPower { parts: entries, removed, bus: bus(v) })));
                    }
                }
            }
            _ => {}
        }
    }
    out
}
