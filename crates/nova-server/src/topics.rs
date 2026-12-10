//! The topic channel's server side, without the transport: what each topic's
//! payload is, which subscriptions a connection holds, and how a set of
//! world changes becomes the events of one `ServerMessage`
//! (docs/topic-protocol.md).

use std::collections::{BTreeMap, BTreeSet};

use nova_proto::topics as pb;
use pb::server_event::Kind as Ev;
use pb::topic_data::Payload;
use pb::{AbsentReason, TopicKind};

use crate::world::{PartId, Scene, Vessel, VesselId, World};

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
    /// Per vessel: parts whose tank state changed, and parts that left.
    pub tanks: BTreeMap<VesselId, (BTreeSet<PartId>, BTreeSet<PartId>)>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        !self.reset
            && !self.clock
            && !self.session
            && self.upserted.is_empty()
            && self.removed.is_empty()
            && self.structure.is_empty()
            && self.tanks.is_empty()
    }

    pub fn tanks_changed(&mut self, vessel: VesselId, parts: impl IntoIterator<Item = PartId>) {
        self.tanks.entry(vessel).or_default().0.extend(parts);
    }

    pub fn tanks_removed(&mut self, vessel: VesselId, parts: impl IntoIterator<Item = PartId>) {
        self.tanks.entry(vessel).or_default().1.extend(parts);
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

fn summary(v: &Vessel) -> pb::VesselSummary {
    pb::VesselSummary { id: v.id, name: v.name.clone() }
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
        slices: p
            .tanks
            .iter()
            .enumerate()
            .map(|(i, t)| pb::TankSlice {
                tank: 0,
                slice: i as u32,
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
            })
            .collect(),
    }
}

/// The full state of one topic, or its absence.
pub fn snapshot(world: &World, clock: &ClockFrame, sub: u32, kind: TopicKind, id: u32) -> pb::ServerEvent {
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
            Payload::Vessels(pb::VesselList { vessels: world.vessels.values().map(summary).collect(), removed: vec![] }),
        ),
        TopicKind::VesselStructure => match world.vessels.get(&id) {
            Some(v) => data(sub, false, structure_payload(v)),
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
        TopicKind::Unspecified => absent(sub, AbsentReason::Unknown, 0),
    }
}

/// The events one connection is owed for `pending`, in the order the
/// protocol requires.
pub fn frames(world: &World, clock: &ClockFrame, conn: &TopicConn, pending: &Pending) -> Vec<pb::ServerEvent> {
    let mut out = Vec::new();
    if !conn.welcomed {
        return out;
    }
    if pending.reset {
        // §6.5: the Clock frame with the new epoch first, then a fresh answer
        // for every other live subscription.
        for (&sub, &(kind, id)) in conn.subs.iter().filter(|(_, (k, _))| *k == TopicKind::Clock) {
            out.push(snapshot(world, clock, sub, kind, id));
        }
        for (&sub, &(kind, id)) in conn.subs.iter().filter(|(_, (k, _))| *k != TopicKind::Clock) {
            out.push(snapshot(world, clock, sub, kind, id));
        }
        return out;
    }
    for (&sub, &(kind, id)) in &conn.subs {
        match kind {
            TopicKind::Clock if pending.clock => out.push(snapshot(world, clock, sub, kind, id)),
            TopicKind::Session if pending.session => out.push(snapshot(world, clock, sub, kind, id)),
            TopicKind::Vessels if !pending.upserted.is_empty() || !pending.removed.is_empty() => {
                out.push(data(
                    sub,
                    true,
                    Payload::Vessels(pb::VesselList {
                        vessels: pending.upserted.iter().filter_map(|v| world.vessels.get(v)).map(summary).collect(),
                        removed: pending.removed.keys().copied().collect(),
                    }),
                ));
            }
            TopicKind::VesselStructure | TopicKind::VesselTanks => {
                if let Some(&(reason, successor)) = pending.removed.get(&id) {
                    out.push(absent(sub, reason, successor));
                } else if pending.upserted.contains(&id) {
                    // It came into existence: the subscription was absent.
                    out.push(snapshot(world, clock, sub, kind, id));
                } else if kind == TopicKind::VesselStructure {
                    if pending.structure.contains(&id) {
                        out.push(snapshot(world, clock, sub, kind, id));
                    }
                } else if let (Some((parts, removed)), Some(v)) = (pending.tanks.get(&id), world.vessels.get(&id)) {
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
                }
            }
            _ => {}
        }
    }
    out
}
