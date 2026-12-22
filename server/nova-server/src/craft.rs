//! The craft document: the craft open in the editor (specs/architecture.md
//! §9).
//!
//! A document is the server's. It holds
//!
//! - **structure**: the rooted craft, and the *loose* subtrees the player
//!   has detached and holds or has put down. Structure is reported by KSP's
//!   editor, whole, after every change ([`CraftDoc::apply`]); the server
//!   never works it out.
//! - **configuration**, keyed by part id: the staging order, and per part
//!   what its definition's defaults do not say ([`PartConfig`]). Only the
//!   server holds it; it is edited by commands ([`CraftDoc::set_stage`] and
//!   the rest).
//!
//! Identity. A part's id is minted when a report first shows the part and
//! lasts until a report no longer shows it: detaching a subtree and
//! attaching it again, moving it, changing the root, all keep ids and
//! configuration. Only deleting a part destroys them.
//!
//! Staging is Nova's own. The order is a list of stages, first to fire
//! first, each with a stable id. A part that fires when staged (an engine,
//! a decoupler) is given a default place the first time it is part of the
//! craft ([`default_depth`]), so a craft is launchable before any UI has
//! touched it; after that only commands move it.
//!
//! Tanks start empty. A tank the player is to fill (one whose definition
//! does not fix its contents: [`starts_uninitialised`]) joins the document
//! *uninitialised*: nothing in its volume. When the craft comes to connect
//! an engine to it (the engine can draw from it under the rules a flight
//! uses, [`crate::world::tank_feeds_stage`]) the server loads it for that
//! engine: the engine's propellants at its mixture ratio, filling the
//! volume ([`engine_loadout`]). That happens once. A tank that has been
//! loaded, by an engine or by the player, is never loaded again unless the
//! player asks ([`CraftDoc::set_tank_loadout`] with no tanks,
//! [`CraftDoc::load_tanks_for_engine`]).
//!
//! Plain data and pure functions: no IO, no clock, deterministic.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use nova_proto::save as pb;

use crate::catalog::{Catalog, CraftDef, CraftPart, EngineDef, PartDef, Placement, TankDef, TIER_MLI, TIER_ZBO};
use crate::crafts::LAUNCH_CLEARANCE;
use crate::defs;
use crate::shape::{self, Shape, ShapeValues};
use crate::world::{self, PartId, NEVER_DISCARDED};

pub use crate::staging::{StageId, StageTarget, MAX_STAGES};

/// Most parts one report may hold. A craft of the scale target is about a
/// thousand.
pub const MAX_PARTS: usize = 20_000;
/// Most characters a craft's description may have.
pub const MAX_DESCRIPTION: usize = 2000;
/// Litres by which a starting amount may exceed its tank's capacity and
/// be taken as the capacity: rounding on the way here.
pub const AMOUNT_SLACK: f64 = 1e-6;


/// What the player has chosen for one part; everything `None` or empty is
/// the definition's default. Room for what comes next: decoupler options,
/// insulation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartConfig {
    /// How the part's tank volume is divided and how much of each tank is
    /// filled at launch: what an engine loaded it with when the two were
    /// first connected (full), or what the player chose. `None`: nobody
    /// has yet. Then a tank the player fills is uninitialised and holds
    /// nothing ([`DocPart::uninitialised`]), and a part whose contents its
    /// definition fixes holds those. `Some` of no tanks: the player
    /// emptied the tank volume; it holds nothing and is never loaded by the
    /// server.
    pub tanks: Option<Vec<TankDef>>,
    /// The engine the tanks were last loaded for, by the server when the
    /// two were connected or by the player's asking; 0 once the player has
    /// set a loadout by hand, and for a tank never loaded for an engine.
    /// The engine may since have gone.
    pub loaded_for: PartId,
    /// Stages the part's tanks are marked as also feeding
    /// ([`crate::world::Part::feeds`]).
    pub feeds: Vec<i32>,
    /// Antenna relay mode at launch (COMM-4, COMM-18).
    pub antenna_relay: bool,
    /// A landing leg is out at launch (EDIT-38).
    pub legs_extended: bool,
    /// A procedural part's dimensions, by key: those the player set; the
    /// rest are its definition's defaults ([`crate::shape`]).
    pub shape: ShapeValues,
    /// Each seat's title, one per seat of the definition in seat order;
    /// empty is untitled, shown as Passenger (CREW-13). A new
    /// part's are [`default_seat_titles`].
    pub seat_titles: Vec<String>,
}

impl PartConfig {
    /// The configuration a part has when the document first holds it.
    pub fn new_part(def: Option<&PartDef>) -> PartConfig {
        PartConfig { seat_titles: def.map(default_seat_titles).unwrap_or_default(), ..PartConfig::default() }
    }
}

/// The longest seat title, in characters.
pub const MAX_SEAT_TITLE: usize = 64;

/// What a new part's seats are titled: from their consoles (Flight
/// Controls and a Remote Console Pilot, an Engineering Console Engineer),
/// a plain seat untitled (CREW-13).
pub fn default_seat_titles(def: &PartDef) -> Vec<String> {
    def.seats.iter().map(|seat| seat.console.map_or("", |c| c.default_title()).to_string()).collect()
}

/// One seat's title as the document keeps it, or `None` where it is not a
/// title a player could have set ([`CraftDoc::set_seat_title`]): trimmed;
/// "Passenger" (any case) or nothing is untitled (CREW-13).
fn seat_title(title: &str) -> Option<String> {
    let title = title.trim();
    if title.chars().count() > MAX_SEAT_TITLE || title.chars().any(char::is_control) {
        return None;
    }
    Some(if title.eq_ignore_ascii_case("passenger") { String::new() } else { title.to_string() })
}

/// A part's seat titles as stated somewhere (a craft file, a save, a craft
/// built outside a document), one per seat of `def`: the titles that fit
/// kept in seat order, seats past them untitled, a title no player could
/// have set untitled (CREW-13). The one rule for every place titles are
/// read.
pub fn normalise_seat_titles(def: &PartDef, titles: &[String]) -> Vec<String> {
    (0..def.seats.len()).map(|i| titles.get(i).and_then(|t| seat_title(t)).unwrap_or_default()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocPart {
    pub id: PartId,
    /// Zero for the root of the craft or of a loose subtree.
    pub parent: PartId,
    pub name: String,
    /// What a player calls it ([`Catalog::title_of`]). Derived: not saved.
    pub title: String,
    /// `None`: the catalogue has no definition for the part. It is kept;
    /// a craft that has one cannot be launched.
    pub def: Option<Arc<PartDef>>,
    /// In a loose subtree: not part of the craft.
    pub loose: bool,
    /// Pose in the editor's frame (position relative to the root of the
    /// part's own tree) and how it is attached to its parent.
    pub placement: Placement,
    /// The other parts of its symmetry group.
    pub symmetry: Vec<PartId>,
    pub mirror: bool,
    /// Its place in the staging order has been decided: by the default
    /// rule when it first became part of the craft, or by a command.
    pub staging_decided: bool,
    pub config: PartConfig,
    /// What KSP's editor keeps about the part besides its pose, carried
    /// for the client (`nova.v1.EditorPlacement`). The server reads none of
    /// it.
    pub editor: Option<pb::EditorPlacement>,
}

impl DocPart {
    /// It does something when its stage fires.
    pub fn stageable(&self) -> bool {
        self.def.as_deref().is_some_and(stageable)
    }

    /// Its tank has nothing in it yet and no loadout has been chosen: it
    /// waits for an engine to be connected, or for the player.
    pub fn uninitialised(&self) -> bool {
        self.config.tanks.is_none() && self.def.as_deref().is_some_and(starts_uninitialised)
    }

    /// What its tanks hold at launch.
    pub fn loadout(&self) -> &[TankDef] {
        match (&self.config.tanks, self.def.as_deref()) {
            (Some(tanks), _) => tanks,
            (None, Some(def)) if !starts_uninitialised(def) => &def.tanks,
            _ => &[],
        }
    }

    /// Kilograms with nothing in its tanks: a Payload's configured mass,
    /// otherwise its definition's dry mass; 0 for a part with no
    /// definition.
    pub fn dry_mass(&self) -> f64 {
        self.def.as_deref().map_or(0.0, |def| dry_mass_of(def, &self.config.shape))
    }

    /// The engine it is, if its definition has one.
    pub fn engine(&self) -> Option<&EngineDef> {
        self.def.as_deref().and_then(|d| d.engine.as_ref())
    }
}

/// Whether a part of this definition has a tank that starts with nothing in
/// it, to be loaded for the first engine connected to it or by the player:
/// any tank whose definition does not declare its contents fixed
/// (`[tank_volume] fixed_contents`). Such a definition's loadout is one
/// mixture of many the tank could carry, and is only what the tank holds
/// for a fixture craft.
pub fn starts_uninitialised(def: &PartDef) -> bool {
    tank_volume(def).is_some() && !fixed_contents(def)
}

/// Whether a part of this definition has a tank whose contents the
/// definition fixes (`[tank_volume] fixed_contents = true`: a solid
/// motor's grain, a monopropellant or xenon tank): it holds them from the
/// start and is never uninitialised.
pub fn fixed_contents(def: &PartDef) -> bool {
    def.tank_volume.as_ref().is_some_and(|v| v.fixed_contents)
}

/// The loadout that fills `volume` litres for an engine: its propellants in
/// the proportions it burns them, by volume, so that they run out together.
/// Each resource is under the insulation `tier_of` gives it (the tier the
/// player chose for it in this tank, where it is there already; plain
/// insulation otherwise), and the capacities are what fits with that
/// insulation counted: `Σ capacity × (1 + penalty) = volume`. The one
/// function behind a tank's first loading and the player's request for it.
pub fn engine_loadout(volume: f64, engine: &EngineDef, tier_of: impl Fn(&str) -> i32) -> Vec<TankDef> {
    let burned: Vec<(&str, f64, i32)> =
        engine.propellants.iter().filter(|p| p.ratio > 0.0).map(|p| (p.resource.as_str(), p.ratio, tier_of(&p.resource))).collect();
    // Capacities are `x × ratio`: x is what makes the footprint the volume.
    let weight: f64 = burned.iter().map(|(_, ratio, tier)| ratio * (1.0 + defs::insulation_volume_penalty(*tier))).sum();
    if !(weight > 0.0) {
        return Vec::new();
    }
    burned.into_iter().map(|(resource, ratio, tier)| TankDef::full(resource.to_string(), volume * ratio / weight, tier)).collect()
}

/// The volume a part's tanks divide, litres: the definition's tank volume,
/// or for a part that only lists tanks, what those take. `None`: no tank.
pub fn tank_volume(def: &PartDef) -> Option<f64> {
    match &def.tank_volume {
        Some(v) => Some(v.volume),
        None if def.tanks.is_empty() => None,
        None => Some(defs::tank_footprint(&def.tanks)),
    }
}

/// Whether a part of this definition fires with a stage: engines ignite,
/// decouplers separate, parachutes are armed (aero.md AERO-16). Nothing
/// else is staged yet.
pub fn stageable(def: &PartDef) -> bool {
    def.engine.is_some() || def.decoupler.is_some() || def.parachute.is_some()
}

/// A stage of the document. Its parts include loose ones: a held part
/// keeps its place.
pub type DocStage = crate::staging::Stage;

#[derive(Clone, Debug, PartialEq)]
pub struct CraftDoc {
    pub name: String,
    /// What the player wrote about the craft. Like the name: saved with
    /// the craft, not part of its history.
    pub description: String,
    /// Changes with every change.
    pub revision: u64,
    /// The craft first (root first, parents before children), then each
    /// loose subtree, in the same order.
    pub parts: Vec<DocPart>,
    /// Firing order: the first fires first.
    pub stages: Vec<DocStage>,
    pub next_stage_id: StageId,
    /// Height of the root part's origin above the craft's lowest point as
    /// the editor measured it, metres; 0 if it did not.
    pub root_height: f64,
    /// Where the craft's root stands in the editor's own space, as the
    /// editor said. Carried for the client.
    pub root_position: Option<pb::Vec3>,
}

/// One part of a structure report (`nova.control.EditorPart`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReportedPart {
    pub id: PartId,
    pub name: String,
    /// Index into the report; `None` for the root of a tree.
    pub parent: Option<usize>,
    pub loose: bool,
    pub placement: Placement,
    /// Indices into the report.
    pub symmetry: Vec<usize>,
    pub mirror: bool,
    pub editor: Option<pb::EditorPlacement>,
    /// On a new part: the part of the document it was made as a copy of;
    /// 0 if it is not a copy.
    pub copy_of: PartId,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub name: String,
    pub description: String,
    pub root_height: f64,
    pub root_position: Option<pb::Vec3>,
    pub parts: Vec<ReportedPart>,
}

/// How far a reported position may be from the one the document holds,
/// metres on each axis, and still be the same position: a craft the editor
/// has rebuilt from the document comes back through 32-bit floats and a
/// few transforms.
pub const POSITION_TOLERANCE: f32 = 1e-4;
/// The same for a rotation: how far the two quaternions' dot product may
/// be from one (either sign: `q` and `-q` are one rotation).
pub const ROTATION_TOLERANCE: f32 = 1e-6;
/// And for the height of the root, metres.
pub const HEIGHT_TOLERANCE: f64 = 1e-3;

fn close_vec(a: &Option<pb::Vec3>, b: &Option<pb::Vec3>, tolerance: f32) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => (a.x - b.x).abs() <= tolerance && (a.y - b.y).abs() <= tolerance && (a.z - b.z).abs() <= tolerance,
        _ => false,
    }
}

fn close_quat(a: &Option<pb::Quat>, b: &Option<pb::Quat>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
            let (na, nb) = (a.x * a.x + a.y * a.y + a.z * a.z + a.w * a.w, b.x * b.x + b.y * b.y + b.z * b.z + b.w * b.w);
            // Unit quaternions; anything else is compared as written.
            if (na - 1.0).abs() > 1e-3 || (nb - 1.0).abs() > 1e-3 {
                return a == b;
            }
            (dot.abs() - 1.0).abs() <= ROTATION_TOLERANCE
        }
        _ => false,
    }
}

/// Whether two placements say the same thing of a part, within what a trip
/// through the editor does to the numbers.
pub fn placement_close(a: &Placement, b: &Placement) -> bool {
    let attachment = match (&a.attachment, &b.attachment) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.parent_node_index == b.parent_node_index
                && a.child_node_index == b.child_node_index
                && close_vec(&a.srf_attach_pos, &b.srf_attach_pos, POSITION_TOLERANCE)
                && close_vec(&a.srf_attach_normal, &b.srf_attach_normal, POSITION_TOLERANCE)
        }
        _ => false,
    };
    attachment && close_vec(&a.org_pos, &b.org_pos, POSITION_TOLERANCE) && close_quat(&a.org_rot, &b.org_rot)
}

fn editor_close(a: &Option<pb::EditorPlacement>, b: &Option<pb::EditorPlacement>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            close_vec(&a.att_pos, &b.att_pos, POSITION_TOLERANCE)
                && close_vec(&a.att_pos0, &b.att_pos0, POSITION_TOLERANCE)
                && close_quat(&a.att_rot, &b.att_rot)
                && close_quat(&a.att_rot0, &b.att_rot0)
                && close_vec(&a.mirror, &b.mirror, POSITION_TOLERANCE)
                && a.srf_mesh == b.srf_mesh
        }
        _ => false,
    }
}

/// Kilograms of a part of this definition with these dimensions, nothing
/// in its tanks: a Payload's mass is its `mass_kg`; any other part's is its
/// definition's dry mass.
pub fn dry_mass_of(def: &PartDef, shape: &ShapeValues) -> f64 {
    match def.shape.as_ref().map(|s| shape::resolve(s, shape)) {
        Some(Shape::Payload(p)) => p.mass,
        _ => def.dry_mass,
    }
}

/// Kilograms of a craft as [`world::World::launch_craft`] launches it: each
/// part's [`dry_mass_of`] and what its tanks start with; a part with no
/// definition (which cannot be launched) counts nothing.
pub fn launch_mass(catalog: &Catalog, craft: &CraftDef) -> f64 {
    craft
        .parts
        .iter()
        .filter_map(|p| catalog.part(&p.part).map(|def| (p, def)))
        .map(|(p, def)| {
            let contents: f64 = p.launch_tanks(def).iter().map(|t| t.launch_amount() * catalog.resource(&t.resource).map_or(0.0, |r| r.density)).sum();
            dry_mass_of(def, &p.shape) + contents
        })
        .sum()
}

/// Why a command on the document was not carried out. Nothing changed.
#[derive(Clone, Debug, PartialEq)]
pub enum DocError {
    UnknownPart(PartId),
    UnknownStage(StageId),
    Invalid(String),
    Refused(String),
}

impl std::fmt::Display for DocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Shown to a player as they are: no ids, which a player never sees.
            DocError::UnknownPart(_) => f.write_str("that part is no longer in the editor"),
            DocError::UnknownStage(_) => f.write_str("that stage is no longer in the staging order"),
            DocError::Invalid(m) | DocError::Refused(m) => f.write_str(m),
        }
    }
}

impl Default for CraftDoc {
    fn default() -> Self {
        CraftDoc::new()
    }
}

impl CraftDoc {
    pub fn new() -> Self {
        CraftDoc { name: String::new(), description: String::new(), revision: 1, parts: Vec::new(), stages: Vec::new(), next_stage_id: 1, root_height: 0.0, root_position: None }
    }

    pub fn part(&self, id: PartId) -> Option<&DocPart> {
        self.parts.iter().find(|p| p.id == id)
    }

    fn part_mut(&mut self, id: PartId) -> Option<&mut DocPart> {
        self.parts.iter_mut().find(|p| p.id == id)
    }

    /// The craft's root part, if the craft has parts.
    pub fn root(&self) -> Option<&DocPart> {
        self.parts.first().filter(|p| !p.loose)
    }

    /// The parts of the craft: root first, parents before children.
    pub fn craft_parts(&self) -> impl Iterator<Item = &DocPart> {
        self.parts.iter().filter(|p| !p.loose)
    }

    pub fn loose_parts(&self) -> impl Iterator<Item = &DocPart> {
        self.parts.iter().filter(|p| p.loose)
    }

    /// The stage a part is in.
    pub fn stage_of(&self, part: PartId) -> Option<StageId> {
        self.stages.iter().find(|s| s.parts.contains(&part)).map(|s| s.id)
    }

    fn mint_stage(&mut self) -> StageId {
        crate::staging::mint(&mut self.next_stage_id)
    }

    /// Bring the document in line with what the editor holds. Returns the
    /// id of every part of the report, in its order. On an error nothing
    /// has changed and no id was minted.
    ///
    /// The rules are in proto/nova_control.proto, "The editor".
    pub fn apply(&mut self, catalog: &Catalog, report: &Report, mut mint: impl FnMut() -> PartId) -> Result<Vec<PartId>, DocError> {
        let n = report.parts.len();
        if n > MAX_PARTS {
            return Err(DocError::Invalid(format!("a craft of {n} parts is more than the {MAX_PARTS} a document may hold")));
        }
        if !report.root_height.is_finite() || report.root_height < 0.0 {
            return Err(DocError::Invalid(format!("root height is {}", report.root_height)));
        }
        // Structure: parents before children; which tree each part is in.
        let mut loose = vec![false; n];
        let mut craft_roots = 0;
        for (i, p) in report.parts.iter().enumerate() {
            match p.parent {
                None => {
                    loose[i] = p.loose;
                    if !p.loose {
                        craft_roots += 1;
                    }
                }
                Some(parent) if parent < i => loose[i] = loose[parent],
                Some(parent) => {
                    return Err(DocError::Invalid(format!("part {i} names part {parent} as its parent, which does not come before it")));
                }
            }
            if p.name.is_empty() {
                return Err(DocError::Invalid(format!("part {i} has no part name")));
            }
            if let Some(bad) = p.symmetry.iter().find(|s| **s >= n || **s == i) {
                return Err(DocError::Invalid(format!("part {i} names part {bad} as a symmetry counterpart")));
            }
            if !placement_is_finite(&p.placement) {
                return Err(DocError::Invalid(format!("part {i} has a pose that is not a number")));
            }
        }
        if craft_roots > 1 {
            return Err(DocError::Invalid(format!("{craft_roots} trees are reported as the craft; there is one craft")));
        }

        // Identity: an id the document holds, claimed once, is kept. A
        // new part may be a copy: it says of which part, or claims an id
        // that an earlier part of the report already has.
        let before = self.clone();
        let mut known: BTreeMap<PartId, DocPart> = std::mem::take(&mut self.parts).into_iter().map(|p| (p.id, p)).collect();
        let mut ids: Vec<PartId> = Vec::with_capacity(n);
        let mut carried: Vec<Option<DocPart>> = Vec::with_capacity(n);
        let mut copied: Vec<PartId> = Vec::with_capacity(n);
        let mut claimed: BTreeSet<PartId> = BTreeSet::new();
        for p in &report.parts {
            match known.remove(&p.id) {
                Some(old) if p.id != 0 => {
                    claimed.insert(p.id);
                    ids.push(p.id);
                    carried.push(Some(old));
                    copied.push(0);
                }
                other => {
                    if let Some(old) = other {
                        known.insert(old.id, old);
                    }
                    ids.push(0);
                    carried.push(None);
                    copied.push(if p.copy_of != 0 {
                        p.copy_of
                    } else if claimed.contains(&p.id) {
                        p.id
                    } else {
                        0
                    });
                }
            }
        }
        for id in ids.iter_mut().filter(|id| **id == 0) {
            *id = mint();
        }

        // The craft first, then the loose subtrees; report order within each.
        let order = (0..n).filter(|i| !loose[*i]).chain((0..n).filter(|i| loose[*i]));
        let mut parts = Vec::with_capacity(n);
        // A copy and the part it was copied from.
        let mut copies: Vec<(PartId, PartId)> = Vec::new();
        for i in order {
            let p = &report.parts[i];
            let old = carried[i].take();
            let symmetry: Vec<PartId> = p.symmetry.iter().map(|s| ids[*s]).collect();
            // A part is the part it was created as: a report cannot turn
            // one into another and keep its configuration.
            let part = match old {
                Some(old) if old.name == p.name => {
                    // What the report restates, the document keeps as it
                    // has it: the numbers do not drift, and a restatement
                    // is no change.
                    let same_group = symmetry.len() == old.symmetry.len()
                        && symmetry.iter().collect::<BTreeSet<_>>() == old.symmetry.iter().collect::<BTreeSet<_>>();
                    DocPart {
                        id: ids[i],
                        parent: p.parent.map_or(0, |parent| ids[parent]),
                        loose: loose[i],
                        placement: if placement_close(&old.placement, &p.placement) { old.placement } else { p.placement.clone() },
                        symmetry: if same_group { old.symmetry } else { symmetry },
                        mirror: p.mirror,
                        editor: if editor_close(&old.editor, &p.editor) { old.editor } else { p.editor.clone() },
                        title: catalog.title_of(&p.name),
                        def: catalog.part(&p.name).cloned(),
                        name: old.name,
                        staging_decided: old.staging_decided,
                        config: old.config,
                    }
                }
                _ => {
                    // A copy starts as its source is configured.
                    let source = before.part(copied[i]).filter(|source| source.name == p.name);
                    if let Some(source) = source {
                        copies.push((ids[i], source.id));
                    }
                    DocPart {
                        id: ids[i],
                        parent: p.parent.map_or(0, |parent| ids[parent]),
                        name: p.name.clone(),
                        title: catalog.title_of(&p.name),
                        def: catalog.part(&p.name).cloned(),
                        loose: loose[i],
                        placement: p.placement.clone(),
                        symmetry,
                        mirror: p.mirror,
                        staging_decided: false,
                        config: source.map_or_else(|| PartConfig::new_part(catalog.part(&p.name).map(|d| &**d)), |source| source.config.clone()),
                        editor: p.editor.clone(),
                    }
                }
            };
            parts.push(part);
        }
        // The same parts saying the same things in another order (stock
        // lists a part attached again last among its siblings; a rebuilt
        // craft may list them otherwise): the document keeps its order.
        let by_id = |parts: &[DocPart]| -> BTreeMap<PartId, DocPart> { parts.iter().map(|p| (p.id, p.clone())).collect() };
        self.parts = if parts.len() == before.parts.len() && by_id(&parts) == by_id(&before.parts) { before.parts.clone() } else { parts };
        self.name = report.name.clone();
        self.description = report.description.clone();
        if (report.root_height - self.root_height).abs() > HEIGHT_TOLERANCE {
            self.root_height = report.root_height;
        }
        if !close_vec(&self.root_position, &report.root_position, POSITION_TOLERANCE) {
            self.root_position = report.root_position.clone();
        }

        // Parts that are gone leave the staging order, and a stage that
        // loses its last part that way goes with it.
        let present: BTreeSet<PartId> = self.parts.iter().map(|p| p.id).collect();
        self.stages.retain_mut(|s| {
            let before = s.parts.len();
            s.parts.retain(|id| present.contains(id));
            before == 0 || !s.parts.is_empty()
        });
        // A copy takes the place its source has in the order, beside it.
        for (copy, source) in copies {
            let decided = before.part(source).is_some_and(|p| p.staging_decided);
            if !decided {
                continue;
            }
            if let Some(stage) = self.stages.iter_mut().find(|s| s.parts.contains(&source)) {
                stage.parts.push(copy);
            }
            if let Some(p) = self.part_mut(copy) {
                p.staging_decided = true;
            }
        }
        // A part of another kind under a kept id is a new part: not staged.
        let undecided: BTreeSet<PartId> = self.parts.iter().filter(|p| !p.staging_decided).map(|p| p.id).collect();
        self.stages.retain_mut(|s| {
            let before = s.parts.len();
            s.parts.retain(|id| !undecided.contains(id));
            before == 0 || !s.parts.is_empty()
        });

        self.stage_new_parts();
        self.load_new_tanks();
        // A report that restates the document is not a change.
        if !self.same_as(&before) {
            self.revision += 1;
        }
        Ok(ids)
    }

    /// The same document, whatever its revision.
    pub fn same_as(&self, other: &CraftDoc) -> bool {
        CraftDoc { revision: other.revision, ..self.clone() } == *other
    }

    /// The craft and nothing else: what the document's history is a
    /// history of, and what a craft file holds. No loose part, no place
    /// kept in the staging order for one, no name, no revision.
    pub fn craft_only(&self) -> CraftDoc {
        let in_craft: BTreeSet<PartId> = self.craft_parts().map(|p| p.id).collect();
        CraftDoc {
            name: String::new(),
            description: String::new(),
            revision: 0,
            parts: self
                .craft_parts()
                .cloned()
                .map(|mut p| {
                    p.symmetry.retain(|s| in_craft.contains(s));
                    p
                })
                .collect(),
            // A stage that only keeps a place for loose parts is theirs,
            // not the craft's; one the player added and left empty is the
            // craft's.
            stages: self
                .stages
                .iter()
                .filter(|s| s.parts.is_empty() || s.parts.iter().any(|p| in_craft.contains(p)))
                .map(|s| DocStage { id: s.id, parts: s.parts.iter().copied().filter(|p| in_craft.contains(p)).collect() })
                .collect(),
            // A counter, not a property of the craft: it only ever grows.
            next_stage_id: 0,
            root_height: self.root_height,
            root_position: self.root_position.clone(),
        }
    }

    /// The document with its craft put back as `then` had it (an undo or a
    /// redo): the craft's parts under their ids, their configuration, the
    /// staging order, exactly. The name is not part of history. Parts
    /// lying loose now stay as they are, with their configuration, unless
    /// the craft that comes back has the part, or the part it hangs from:
    /// then the loose one is gone, the part being in the craft again.
    pub fn restored(&self, then: &CraftDoc) -> CraftDoc {
        let craft: BTreeSet<PartId> = then.craft_parts().map(|p| p.id).collect();
        let mut parts: Vec<DocPart> = then.craft_parts().cloned().collect();
        // Loose trees are listed parents first: a part goes when its
        // parent has gone.
        let mut gone: BTreeSet<PartId> = craft.clone();
        for p in self.loose_parts() {
            if gone.contains(&p.id) || (p.parent != 0 && gone.contains(&p.parent)) {
                gone.insert(p.id);
            } else {
                parts.push(p.clone());
            }
        }
        let present: BTreeSet<PartId> = parts.iter().map(|p| p.id).collect();
        for p in &mut parts {
            p.symmetry.retain(|s| present.contains(s));
        }
        // A stage whose parts are all gone (they were loose then, and are
        // not here now) goes with them, as when a part is deleted.
        let stages: Vec<DocStage> = then
            .stages
            .iter()
            .filter(|s| s.parts.is_empty() || s.parts.iter().any(|p| present.contains(p)))
            .map(|s| DocStage { id: s.id, parts: s.parts.iter().copied().filter(|p| present.contains(p)).collect() })
            .collect();
        // A loose part that had no place in the order then has none now,
        // and is staged by default when it joins the craft.
        let staged: BTreeSet<PartId> = stages.iter().flat_map(|s| s.parts.iter().copied()).collect();
        for p in parts.iter_mut().filter(|p| p.loose && !staged.contains(&p.id)) {
            p.staging_decided = false;
        }
        CraftDoc {
            name: self.name.clone(),
            description: self.description.clone(),
            revision: self.revision + 1,
            parts,
            stages,
            // A stage id is never reused in a document, whichever way its
            // history is walked.
            next_stage_id: self.next_stage_id.max(then.next_stage_id),
            root_height: then.root_height,
            root_position: then.root_position.clone(),
        }
    }

    /// The craft as a craft file holds it: no loose part, the parts
    /// numbered 1..n in order. A file holds no identity.
    pub fn to_file(&self, catalog: &Catalog) -> pb::CraftFile {
        let craft = self.craft_only();
        let number: BTreeMap<PartId, PartId> = craft.parts.iter().enumerate().map(|(i, p)| (p.id, i as PartId + 1)).collect();
        let numbered = craft.renumbered(&number);
        let stages = numbered.stages.iter().filter(|s| !s.parts.is_empty()).count();
        let (payload_slots, adapters) = self.payload_parts();
        pb::CraftFile {
            metadata: Some(pb::CraftMetadata {
                name: self.name.clone(),
                part_count: numbered.parts.len() as i32,
                stage_count: stages as i32,
                description: self.description.clone(),
                dry_mass: self.dry_mass() as f32,
                total_mass: self.loaded_mass(catalog) as f32,
                payload_slots: payload_slots as u32,
                adapters: adapters.len() as u32,
                adapter_diameter: match adapters[..] {
                    [diameter] => diameter,
                    _ => 0.0,
                },
                ..Default::default()
            }),
            document: Some(
                CraftDoc { name: self.name.clone(), description: self.description.clone(), revision: 1, next_stage_id: self.next_stage_id, ..numbered }
                    .to_proto(),
            ),
            ..Default::default()
        }
    }

    /// What makes the craft a launcher or a payload: how many Payload
    /// parts it has (its slots), and the diameter of each Payload Adapter,
    /// in the craft's order. A part is either by its definition's shape.
    pub fn payload_parts(&self) -> (usize, Vec<f64>) {
        let mut slots = 0;
        let mut adapters = Vec::new();
        for p in self.craft_parts() {
            match p.def.as_ref().and_then(|d| d.shape.as_ref()).map(|s| shape::resolve(s, &p.config.shape)) {
                Some(Shape::Payload(_)) => slots += 1,
                Some(Shape::Adapter { diameter }) => adapters.push(diameter),
                None => {}
            }
        }
        (slots, adapters)
    }

    /// The document a craft file opens as: its craft, every part under a
    /// new id. Checked: a damaged file is an error and mints nothing.
    pub fn from_file(catalog: &Catalog, file: &pb::CraftFile, mut mint: impl FnMut() -> PartId) -> Result<CraftDoc, String> {
        let document = file.document.as_ref().ok_or("the file holds no craft document (it is not one of this server's)")?;
        let read = CraftDoc::from_proto(catalog, document)?;
        if read.parts.iter().any(|p| p.loose) {
            return Err("the file's craft has loose parts".to_string());
        }
        let number: BTreeMap<PartId, PartId> = read.parts.iter().map(|p| (p.id, mint())).collect();
        Ok(CraftDoc { revision: 1, ..read.renumbered(&number) })
    }

    /// Kilograms of the craft with nothing in its tanks; of the parts that
    /// have definitions.
    pub fn dry_mass(&self) -> f64 {
        self.craft_parts().map(DocPart::dry_mass).sum()
    }

    /// Kilograms of the craft as it would be launched: its dry mass and
    /// what each tank starts with. What a vessel launched from it weighs.
    pub fn loaded_mass(&self, catalog: &Catalog) -> f64 {
        let contents: f64 = self
            .craft_parts()
            .flat_map(|p| p.loadout())
            .map(|t| t.amount * catalog.resource(&t.resource).map_or(0.0, |r| r.density))
            .sum();
        self.dry_mass() + contents
    }

    /// Give the craft a name, from Nova's UI. It must be a name a craft
    /// file can have, so that the craft can be saved under it.
    pub fn rename(&mut self, name: &str) -> Result<(), DocError> {
        file_stem(name).map_err(DocError::Invalid)?;
        if self.name != name {
            self.name = name.to_string();
            self.revision += 1;
        }
        Ok(())
    }

    /// Set the craft's description.
    pub fn describe(&mut self, description: &str) -> Result<(), DocError> {
        if description.chars().count() > MAX_DESCRIPTION {
            return Err(DocError::Invalid(format!("a description can be {MAX_DESCRIPTION} characters long")));
        }
        if description.chars().any(|c| c.is_control() && c != '\n') {
            return Err(DocError::Invalid("a description cannot hold control characters".to_string()));
        }
        if self.description != description {
            self.description = description.to_string();
            self.revision += 1;
        }
        Ok(())
    }

    /// The same document with its parts under other ids.
    fn renumbered(&self, number: &BTreeMap<PartId, PartId>) -> CraftDoc {
        let to = |id: PartId| if id == 0 { 0 } else { number.get(&id).copied().unwrap_or(id) };
        let mut doc = self.clone();
        for p in &mut doc.parts {
            p.id = to(p.id);
            p.parent = to(p.parent);
            p.config.loaded_for = to(p.config.loaded_for);
            for s in &mut p.symmetry {
                *s = to(*s);
            }
        }
        for stage in &mut doc.stages {
            for id in &mut stage.parts {
                *id = to(*id);
            }
        }
        doc
    }

    /// What each decoupler of the craft cuts loose ([`world::decoupler_cuts`]).
    fn cuts(&self) -> BTreeMap<PartId, PartId> {
        world::decoupler_cuts(&self.craft_parts().map(|p| world::Joint { id: p.id, parent: p.parent, placement: &p.placement, def: p.def.as_deref() }).collect::<Vec<_>>())
    }

    /// For every part of the craft, the stage it leaves with, as a flight
    /// will number them ([`world::discard_stages_of`]): stages that hold no
    /// part of the craft are skipped, as launching skips them.
    pub fn leaves_with(&self) -> BTreeMap<PartId, i32> {
        let in_craft: BTreeSet<PartId> = self.craft_parts().map(|p| p.id).collect();
        let fired: Vec<&DocStage> = self.stages.iter().filter(|s| s.parts.iter().any(|id| in_craft.contains(id))).collect();
        let mut own: BTreeMap<PartId, i32> = BTreeMap::new();
        for (i, stage) in fired.iter().enumerate() {
            for id in stage.parts.iter().filter(|id| in_craft.contains(id)) {
                own.insert(*id, (fired.len() - 1 - i) as i32);
            }
        }
        world::discard_stages_of(self.craft_parts().map(|p| (p.id, p.parent)), &self.cuts(), &own)
    }

    /// The engines of the craft that draw from each tank part of the
    /// craft, by the rule a flight uses: the first to fire first, then in
    /// craft order. Solid motors are not listed: one burns its own grain
    /// and no tank is loaded for it.
    pub fn engines_drawing_from(&self) -> BTreeMap<PartId, Vec<PartId>> {
        let stage_of = self.leaves_with();
        let stage = |id: PartId| stage_of.get(&id).copied().unwrap_or(NEVER_DISCARDED);
        let fires: BTreeMap<PartId, usize> =
            self.stages.iter().enumerate().flat_map(|(i, s)| s.parts.iter().map(move |p| (*p, i))).collect();
        let mut engines: Vec<(usize, usize, PartId)> = self
            .craft_parts()
            .enumerate()
            .filter(|(_, p)| p.engine().is_some_and(|e| !e.solid))
            .map(|(i, p)| (fires.get(&p.id).copied().unwrap_or(usize::MAX), i, p.id))
            .collect();
        engines.sort_unstable();
        self.craft_parts()
            .filter(|p| p.def.as_deref().and_then(tank_volume).is_some())
            .map(|tank| {
                let drawing = engines
                    .iter()
                    .filter(|(_, _, engine)| world::tank_feeds_stage(stage(tank.id), &tank.config.feeds, stage(*engine)))
                    .map(|(_, _, engine)| *engine)
                    .collect();
                (tank.id, drawing)
            })
            .collect()
    }

    /// Load every uninitialised tank of the craft that an engine has come
    /// to draw from, for that engine; where engines that burn different
    /// things reach it in the same step, for the one that fires first.
    /// A tank that has a loadout is never touched.
    fn load_new_tanks(&mut self) {
        if !self.craft_parts().any(DocPart::uninitialised) {
            return;
        }
        let drawing = self.engines_drawing_from();
        let loads: Vec<(PartId, PartId, Vec<TankDef>)> = self
            .craft_parts()
            .filter(|p| p.uninitialised())
            .filter_map(|tank| {
                let by = *drawing.get(&tank.id)?.first()?;
                let engine = self.part(by)?.engine()?;
                let volume = tank.def.as_deref().and_then(tank_volume)?;
                Some((tank.id, by, engine_loadout(volume, engine, |_| TIER_MLI)))
            })
            .collect();
        for (id, engine, tanks) in loads {
            if let Some(p) = self.part_mut(id) {
                p.config.tanks = Some(tanks);
                p.config.loaded_for = engine;
            }
        }
    }

    /// Give every stageable part that is in the craft for the first time
    /// its default place in the order.
    fn stage_new_parts(&mut self) {
        let depths = default_depths(self);
        let new: Vec<(PartId, usize)> = self
            .craft_parts()
            .filter(|p| !p.staging_decided && p.stageable())
            .filter_map(|p| depths.get(&p.id).map(|d| (p.id, *d)))
            .collect();
        for (id, depth) in new {
            // Depth counts from the end of the firing order: depth 0 is the
            // last stage to fire. Stages are added at the front as needed.
            while self.stages.len() <= depth && self.stages.len() < MAX_STAGES {
                let stage = self.mint_stage();
                self.stages.insert(0, DocStage { id: stage, parts: Vec::new() });
            }
            let index = self.stages.len().saturating_sub(1).saturating_sub(depth);
            if let Some(stage) = self.stages.get_mut(index) {
                stage.parts.push(id);
            }
        }
        for p in self.parts.iter_mut().filter(|p| !p.loose) {
            p.staging_decided = true;
        }
    }

    /// Put `parts` in a stage, taking each out of the one it is in.
    pub fn set_stage(&mut self, parts: &[PartId], target: StageTarget) -> Result<(), DocError> {
        let lookup: BTreeMap<PartId, (String, bool)> = parts.iter().filter_map(|id| self.part(*id).map(|p| (*id, (p.title.clone(), p.stageable())))).collect();
        crate::staging::set_stage(&mut self.stages, &mut self.next_stage_id, parts, target, |id| {
            lookup.get(&id).map(|(title, stageable)| crate::staging::Named { title, stageable: *stageable })
        })?;
        for id in parts {
            if let Some(p) = self.part_mut(*id) {
                p.staging_decided = true;
            }
        }
        // Moving a decoupler changes which stage parts leave with, and so
        // which engine draws from which tank.
        self.load_new_tanks();
        self.revision += 1;
        Ok(())
    }

    /// Move a stage to position `to` of the order.
    pub fn move_stage(&mut self, stage: StageId, to: usize) -> Result<(), DocError> {
        if crate::staging::move_stage(&mut self.stages, stage, to)? {
            self.load_new_tanks();
            self.revision += 1;
        }
        Ok(())
    }

    /// Insert an empty stage at position `at`.
    pub fn add_stage(&mut self, at: usize) -> Result<StageId, DocError> {
        let id = crate::staging::add_stage(&mut self.stages, &mut self.next_stage_id, at)?;
        self.revision += 1;
        Ok(id)
    }

    /// Remove an empty stage.
    pub fn remove_stage(&mut self, stage: StageId) -> Result<(), DocError> {
        let loose_of = |ids: &[PartId]| ids.iter().filter(|id| self.part(**id).is_some_and(|p| p.loose)).count();
        let loose = self.stages.iter().find(|s| s.id == stage).map_or(0, |s| loose_of(&s.parts));
        crate::staging::remove_stage(&mut self.stages, stage, |held| {
            let held = held.len();
            let which = if loose == held {
                format!("{} detached part{}", held, if held == 1 { "" } else { "s" })
            } else if loose == 0 {
                crate::staging::count(held)
            } else {
                format!("{held} parts, {loose} of them detached")
            };
            format!("the stage still holds {which}; move {} to another stage first", crate::staging::them(held))
        })?;
        self.revision += 1;
        Ok(())
    }

    /// Divide the tank volume of each of `parts` as given, each tank
    /// filled at launch to its `amount`. All of them or none: a symmetry
    /// group is changed in one step. What is given is the player's: the
    /// server never loads such a tank again. No tanks: the tank volume
    /// is emptied, and that too is the player's.
    ///
    /// `automatic` (with no tanks) is the way back to automatic loading:
    /// a part whose definition fixes its contents holds those again; any
    /// other tank is uninitialised again, and so is loaded at once for an
    /// engine that draws from it, if one does, and is empty otherwise.
    ///
    /// Whether tanks fit is the definition loader's rule
    /// ([`defs::tank_footprint`]): capacity and insulation together.
    pub fn set_tank_loadout(&mut self, catalog: &Catalog, parts: &[PartId], tanks: &[TankDef], automatic: bool) -> Result<(), DocError> {
        if automatic && !tanks.is_empty() {
            return Err(DocError::Invalid("automatic loading takes no tanks".to_string()));
        }
        // An amount is what the tank can hold or less; one over by
        // rounding is the capacity.
        let mut tanks = tanks.to_vec();
        for t in &mut tanks {
            if t.capacity.is_finite() && t.amount > t.capacity && t.amount <= t.capacity + AMOUNT_SLACK {
                t.amount = t.capacity;
            }
        }
        let tanks = tanks.as_slice();
        let mut named = BTreeSet::new();
        for t in tanks {
            let Some(resource) = catalog.resource(&t.resource) else {
                return Err(DocError::Invalid(format!("there is no resource {:?}", t.resource)));
            };
            if !(resource.density > 0.0) {
                return Err(DocError::Refused(format!("{} is not something a tank holds", t.resource)));
            }
            if !named.insert(t.resource.as_str()) {
                return Err(DocError::Invalid(format!("{} is named twice", t.resource)));
            }
            if !t.capacity.is_finite() || t.capacity <= 0.0 {
                return Err(DocError::Invalid(format!("a capacity of {} L for {}", t.capacity, t.resource)));
            }
            if !(TIER_MLI..=TIER_ZBO).contains(&t.tier) {
                return Err(DocError::Invalid(format!("insulation tier {}", t.tier)));
            }
            if !t.amount.is_finite() || t.amount < 0.0 || t.amount > t.capacity {
                return Err(DocError::Invalid(format!("a starting amount of {} L of {} in a tank of {} L", t.amount, t.resource, t.capacity)));
            }
        }
        let defs = self.tank_parts(parts)?;
        let mut configs: Vec<(PartId, Option<Vec<TankDef>>, PartId)> = Vec::new();
        for (part, def) in parts.iter().zip(&defs) {
            self.check_fits(catalog, *part, def, tanks)?;
            // A part with fixed contents that is given exactly those, full,
            // has been given nothing.
            let default = automatic || (fixed_contents(def) && !tanks.is_empty() && tanks == def.tanks.as_slice());
            configs.push((*part, if default { None } else { Some(tanks.to_vec()) }, 0));
        }
        self.put_loadouts(configs);
        Ok(())
    }

    /// Load the tank of each of `parts` for an engine that draws from it:
    /// the engine named, or with `None` the one a new tank would have been
    /// loaded for (the first to fire). What the tank held is replaced, but
    /// a resource that stays keeps its insulation and stays as full as it
    /// was (the old editor's Balance kept each tank's fill fraction); a
    /// resource the engine brings in is full. All of the parts or none.
    pub fn load_tanks_for_engine(&mut self, catalog: &Catalog, parts: &[PartId], engine: Option<PartId>) -> Result<(), DocError> {
        let defs = self.tank_parts(parts)?;
        if let Some(engine) = engine {
            let p = self.part(engine).ok_or(DocError::UnknownPart(engine))?;
            match p.engine() {
                None => return Err(DocError::Refused(format!("{} is not an engine", p.title))),
                Some(e) if e.solid => return Err(DocError::Refused(format!("{} is a solid motor: it burns only what is cast into it", p.title))),
                Some(_) => {}
            }
        }
        let drawing = self.engines_drawing_from();
        let mut configs: Vec<(PartId, Option<Vec<TankDef>>, PartId)> = Vec::new();
        for (part, def) in parts.iter().zip(&defs) {
            let title = self.part(*part).map(|p| p.title.clone()).unwrap_or_default();
            let reaching = drawing.get(part).map(Vec::as_slice).unwrap_or_default();
            let chosen = match engine {
                Some(engine) if reaching.contains(&engine) => engine,
                Some(engine) => {
                    let engine = self.part(engine).map(|p| p.title.clone()).unwrap_or_default();
                    return Err(DocError::Refused(format!("{engine} does not draw from {title}")));
                }
                None => *reaching.first().ok_or_else(|| DocError::Refused(format!("no engine draws from {title}")))?,
            };
            let Some(engine_def) = self.part(chosen).and_then(DocPart::engine) else { continue };
            // The insulation the player chose stays, resource by resource.
            let held = self.part(*part).map(|p| p.loadout().to_vec()).unwrap_or_default();
            let tier_of = |resource: &str| held.iter().find(|t| t.resource == resource).map_or(TIER_MLI, |t| t.tier);
            let mut tanks = engine_loadout(tank_volume(def).unwrap_or(0.0), engine_def, tier_of);
            for t in &mut tanks {
                if let Some(was) = held.iter().find(|h| h.resource == t.resource && h.capacity > 0.0) {
                    t.amount = t.capacity * (was.amount / was.capacity).clamp(0.0, 1.0);
                }
            }
            self.check_fits(catalog, *part, def, &tanks)?;
            configs.push((*part, Some(tanks), chosen));
        }
        self.put_loadouts(configs);
        Ok(())
    }

    /// Mark the tank of each of `parts` as feeding the stages numbered
    /// `stages` (specs/design/staging.md STAGE-20, STAGE-21), in place of
    /// the marks it had. Numbers are a flight's: what
    /// [`Self::leaves_with`] gives the parts of the craft. All of the
    /// parts or none.
    pub fn set_tank_feeds(&mut self, parts: &[PartId], stages: &[i32]) -> Result<(), DocError> {
        self.tank_parts(parts)?;
        let mut named = BTreeSet::new();
        for stage in stages {
            if *stage < NEVER_DISCARDED {
                return Err(DocError::Invalid("a stage number below that of the parts nothing drops".to_string()));
            }
            if !named.insert(*stage) {
                return Err(DocError::Invalid("a stage is named twice".to_string()));
            }
        }
        let leaves = self.leaves_with();
        let there: BTreeSet<i32> = self.craft_parts().filter_map(|p| leaves.get(&p.id).copied()).collect();
        if let Some(missing) = stages.iter().find(|s| !there.contains(s)) {
            return Err(DocError::Refused(if *missing == NEVER_DISCARDED {
                "every part of the craft is dropped by some stage: there is nothing left to feed".to_string()
            } else {
                "no part of the craft leaves with that stage".to_string()
            }));
        }
        let mut changed = false;
        for part in parts {
            let own = leaves.get(part).copied();
            let feeds: Vec<i32> = named.iter().copied().filter(|s| Some(*s) != own).collect();
            if let Some(p) = self.part_mut(*part) {
                changed |= p.config.feeds != feeds;
                p.config.feeds = feeds;
            }
        }
        if changed {
            // A mark can connect an engine to a tank nobody has loaded.
            self.load_new_tanks();
            self.revision += 1;
        }
        Ok(())
    }

    /// Set antenna relay mode on each of `parts` (COMM-4, COMM-18).
    /// All of the parts or none.
    pub fn set_antenna_relay(&mut self, parts: &[PartId], relay: bool) -> Result<(), DocError> {
        if parts.is_empty() {
            return Err(DocError::Invalid("no parts named".to_string()));
        }
        let mut seen = BTreeSet::new();
        for part in parts {
            let p = self.part(*part).ok_or(DocError::UnknownPart(*part))?;
            if !seen.insert(*part) {
                return Err(DocError::Invalid(format!("{} is named twice", p.title)));
            }
            let def = p.def.as_deref().ok_or_else(|| DocError::Refused(format!("{} has no Nova definition", p.title)))?;
            if def.antenna.is_none() {
                return Err(DocError::Refused(format!("{} has no antenna", p.title)));
            }
        }
        let mut changed = false;
        for part in parts {
            if let Some(p) = self.part_mut(*part) {
                changed |= p.config.antenna_relay != relay;
                p.config.antenna_relay = relay;
            }
        }
        if changed {
            self.revision += 1;
        }
        Ok(())
    }

    /// Whether each of `parts`, landing legs, is out at launch (EDIT-38).
    /// All of the parts or none.
    pub fn set_legs_at_launch(&mut self, parts: &[PartId], extended: bool) -> Result<(), DocError> {
        if parts.is_empty() {
            return Err(DocError::Invalid("no landing leg named".to_string()));
        }
        for part in parts {
            let p = self.part(*part).ok_or(DocError::UnknownPart(*part))?;
            if p.def.as_deref().is_none_or(|d| d.leg.is_none()) {
                return Err(DocError::Refused(format!("{} is not a landing leg", p.title)));
            }
        }
        let mut changed = false;
        for part in parts {
            if let Some(p) = self.part_mut(*part) {
                changed |= p.config.legs_extended != extended;
                p.config.legs_extended = extended;
            }
        }
        if changed {
            self.revision += 1;
        }
        Ok(())
    }

    /// Set dimensions of a procedural part: `values` is merged into what
    /// it has. All of them or none: every key one of its dimensions, every
    /// value within its range.
    pub fn set_part_shape(&mut self, part: PartId, values: &ShapeValues) -> Result<(), DocError> {
        let p = self.part(part).ok_or(DocError::UnknownPart(part))?;
        let def = p.def.as_deref().ok_or_else(|| DocError::Refused(format!("{} has no Nova definition", p.title)))?;
        let shape = def.shape.as_ref().ok_or_else(|| DocError::Refused(format!("{} has no dimensions to set", p.title)))?;
        if values.is_empty() {
            return Err(DocError::Invalid("no dimensions named".to_string()));
        }
        shape::check(shape, values).map_err(|why| DocError::Invalid(format!("{}: {why}", p.title)))?;
        let mut merged = p.config.shape.clone();
        merged.extend(values.iter().map(|(k, v)| (k.clone(), *v)));
        if let Some(p) = self.part_mut(part) {
            if p.config.shape != merged {
                p.config.shape = merged;
                self.revision += 1;
            }
        }
        Ok(())
    }

    /// Title seat `seat` of `part`. Trimmed; "Passenger" (any case) or
    /// nothing leaves it untitled (CREW-13).
    pub fn set_seat_title(&mut self, part: PartId, seat: u32, title: &str) -> Result<(), DocError> {
        let p = self.part(part).ok_or(DocError::UnknownPart(part))?;
        let def = p.def.as_deref().ok_or_else(|| DocError::Refused(format!("{} has no Nova definition", p.title)))?;
        if def.seats.is_empty() {
            return Err(DocError::Refused(format!("{} has no seats", p.title)));
        }
        let seats = def.seats.len();
        let index = usize::try_from(seat).ok().filter(|s| *s < seats).ok_or_else(|| DocError::Invalid(format!("{} has no such seat", p.title)))?;
        let Some(title) = seat_title(title) else {
            let title = title.trim();
            return Err(DocError::Invalid(if title.chars().any(char::is_control) {
                "a seat's title cannot hold control characters".to_string()
            } else {
                format!("a seat's title can be {MAX_SEAT_TITLE} characters long")
            }));
        };
        let mut titles = normalise_seat_titles(def, &p.config.seat_titles);
        titles[index] = title;
        if let Some(p) = self.part_mut(part) {
            if p.config.seat_titles != titles {
                p.config.seat_titles = titles;
                self.revision += 1;
            }
        }
        Ok(())
    }

    /// The definitions of `parts`, which must each be a part of the
    /// document with a tank, named once.
    fn tank_parts(&self, parts: &[PartId]) -> Result<Vec<Arc<PartDef>>, DocError> {
        if parts.is_empty() {
            return Err(DocError::Invalid("no parts named".to_string()));
        }
        let mut seen = BTreeSet::new();
        let mut defs = Vec::with_capacity(parts.len());
        for part in parts {
            let p = self.part(*part).ok_or(DocError::UnknownPart(*part))?;
            if !seen.insert(*part) {
                return Err(DocError::Invalid(format!("{} is named twice", p.title)));
            }
            let def = p.def.clone().ok_or_else(|| DocError::Refused(format!("{} has no Nova definition", p.title)))?;
            if tank_volume(&def).is_none() {
                return Err(DocError::Refused(format!("{} has no tank", p.title)));
            }
            defs.push(def);
        }
        Ok(defs)
    }

    /// Whether `tanks` may go in the tank of `part`: what it can hold, and
    /// room for them with their insulation.
    fn check_fits(&self, catalog: &Catalog, part: PartId, def: &PartDef, tanks: &[TankDef]) -> Result<(), DocError> {
        let title = self.part(part).map(|p| p.title.as_str()).unwrap_or_default();
        // A tank holds what it was built for (`holds`); one built for
        // nothing in particular holds any fluid, and nothing else.
        let holds = def.tank_volume.as_ref().and_then(|v| v.holds.as_ref());
        let allowed = |resource: &str| match holds {
            Some(holds) => holds.iter().any(|h| h == resource),
            None => catalog.resource(resource).is_some_and(|r| r.fluid),
        };
        if let Some(t) = tanks.iter().find(|t| !allowed(&t.resource)) {
            return Err(DocError::Refused(format!("{title} cannot hold {}", t.resource)));
        }
        let volume = tank_volume(def).unwrap_or(0.0);
        let footprint = defs::tank_footprint(tanks);
        if footprint > volume + defs::FOOTPRINT_SLACK {
            return Err(DocError::Refused(format!("{footprint:.1} L with its insulation is more than the {volume:.1} L {title} has room for")));
        }
        Ok(())
    }

    fn put_loadouts(&mut self, configs: Vec<(PartId, Option<Vec<TankDef>>, PartId)>) {
        let state = |doc: &CraftDoc| -> Vec<Option<PartConfig>> { configs.iter().map(|(id, _, _)| doc.part(*id).map(|p| p.config.clone())).collect() };
        let before = state(self);
        for (part, config, engine) in &configs {
            if let Some(p) = self.part_mut(*part) {
                p.config.tanks = config.clone();
                p.config.loaded_for = *engine;
            }
        }
        self.load_new_tanks();
        if before != state(self) {
            self.revision += 1;
        }
    }

    /// Why the craft cannot be launched, if it cannot.
    pub fn problem(&self) -> Option<String> {
        if self.root().is_none() {
            return Some("the craft has no parts".to_string());
        }
        let undefined: BTreeSet<&str> = self.craft_parts().filter(|p| p.def.is_none()).map(|p| p.title.as_str()).collect();
        if !undefined.is_empty() {
            return Some(format!(
                "the craft uses {}, which {} no Nova definition",
                undefined.iter().copied().collect::<Vec<_>>().join(", "),
                if undefined.len() == 1 { "has" } else { "have" }
            ));
        }
        None
    }

    /// The craft as a vessel is built from: the rooted parts, the stages
    /// that hold any of them, each part's configuration. Loose subtrees
    /// stay in the document.
    pub fn to_craft(&self, catalog: &Catalog) -> Result<CraftDef, String> {
        if let Some(problem) = self.problem() {
            return Err(problem);
        }
        let index: BTreeMap<PartId, usize> = self.craft_parts().enumerate().map(|(i, p)| (p.id, i)).collect();
        let mut stage_of: BTreeMap<PartId, usize> = BTreeMap::new();
        let mut fired = 0;
        for stage in &self.stages {
            let members: Vec<PartId> = stage.parts.iter().copied().filter(|id| index.contains_key(id)).collect();
            if members.is_empty() {
                continue;
            }
            for id in members {
                stage_of.insert(id, fired);
            }
            fired += 1;
        }
        // World stages list parts in craft order.
        let parts: Vec<CraftPart> = self
            .craft_parts()
            .map(|p| CraftPart {
                part: p.name.clone(),
                parent: index.get(&p.parent).copied(),
                stage: stage_of.get(&p.id).copied(),
                feeds: p.config.feeds.clone(),
                placement: p.placement.clone(),
                // An uninitialised tank goes up as it is: empty.
                tanks: if p.uninitialised() { Some(Vec::new()) } else { p.config.tanks.clone() },
                antenna_relay: p.config.antenna_relay,
                legs_extended: p.config.legs_extended,
                shape: p.config.shape.clone(),
                seat_titles: p.config.seat_titles.clone(),
                source: (0, p.id),
            })
            .collect();
        let title = if self.name.trim().is_empty() { "Untitled Craft".to_string() } else { self.name.clone() };
        // Where the root stands above the ground: what the editor measured,
        // or else the lowest attach node; plus a clearance.
        let root_height = if self.root_height > 0.0 {
            self.root_height + LAUNCH_CLEARANCE
        } else {
            crate::crafts::root_height_from_nodes(catalog, &parts)
        };
        Ok(CraftDef { name: String::new(), title, parts, root_height })
    }

    /// Check what every operation must leave true. For tests and debug
    /// builds; a violation is a bug in this module.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let mut seen_loose = false;
        let mut placed: BTreeMap<PartId, bool> = BTreeMap::new();
        for (i, p) in self.parts.iter().enumerate() {
            if p.id == 0 || !ids.insert(p.id) {
                return Err(format!("part id {} is zero or used twice", p.id));
            }
            if p.loose {
                seen_loose = true;
            } else if seen_loose {
                return Err(format!("craft part {} comes after a loose part", p.id));
            }
            if p.parent == 0 {
                if !p.loose && i != 0 {
                    return Err(format!("craft root {} is not first", p.id));
                }
            } else {
                match placed.get(&p.parent) {
                    Some(parent_loose) if *parent_loose == p.loose => {}
                    Some(_) => return Err(format!("part {} is not in its parent's tree", p.id)),
                    None => return Err(format!("part {} comes before its parent {}", p.id, p.parent)),
                }
            }
            placed.insert(p.id, p.loose);
        }
        let mut staged = BTreeSet::new();
        let mut stage_ids = BTreeSet::new();
        for s in &self.stages {
            if s.id == 0 || s.id >= self.next_stage_id || !stage_ids.insert(s.id) {
                return Err(format!("stage id {} is zero, not minted or used twice", s.id));
            }
            for id in &s.parts {
                let Some(p) = self.part(*id) else { return Err(format!("stage {} holds part {id}, which the document does not", s.id)) };
                if !p.stageable() {
                    return Err(format!("stage {} holds part {id}, which does nothing when staged", s.id));
                }
                if !staged.insert(*id) {
                    return Err(format!("part {id} is in two stages"));
                }
            }
        }
        for p in &self.parts {
            if let Some(bad) = p.symmetry.iter().find(|s| !ids.contains(s)) {
                return Err(format!("part {} has symmetry counterpart {bad}, which the document does not hold", p.id));
            }
        }
        Ok(())
    }

    // ---- Persistence ---------------------------------------------------------

    pub fn to_proto(&self) -> pb::CraftDocument {
        pb::CraftDocument {
            name: self.name.clone(),
            description: self.description.clone(),
            revision: self.revision,
            parts: self
                .parts
                .iter()
                .map(|p| pb::DocumentPart {
                    id: p.id,
                    part_name: p.name.clone(),
                    parent: p.parent,
                    loose: p.loose,
                    position: p.placement.org_pos.clone(),
                    rotation: p.placement.org_rot.clone(),
                    attachment: p.placement.attachment.clone(),
                    symmetry: p.symmetry.clone(),
                    mirror: p.mirror,
                    staging_decided: p.staging_decided,
                    editor: p.editor.clone(),
                    configuration: Some(pb::PartConfiguration {
                        has_tanks: p.config.tanks.is_some(),
                        tanks: p
                            .config
                            .tanks
                            .iter()
                            .flatten()
                            .map(|t| pb::LoadoutTank { resource: t.resource.clone(), capacity: t.capacity, insulation: t.tier, amount: t.amount })
                            .collect(),
                        feeds_stages: p.config.feeds.clone(),
                        loaded_for: p.config.loaded_for,
                        antenna_relay: p.config.antenna_relay,
                        legs_extended: p.config.legs_extended,
                        shape: p.config.shape.clone(),
                        seat_titles: p.config.seat_titles.clone(),
                    }),
                })
                .collect(),
            stages: self.stages.iter().map(|s| pb::DocumentStage { id: s.id, parts: s.parts.clone() }).collect(),
            next_stage_id: self.next_stage_id,
            root_height: self.root_height,
            root_position: self.root_position.clone(),
        }
    }

    /// The document a save holds. Checked: a damaged one is an error.
    pub fn from_proto(catalog: &Catalog, d: &pb::CraftDocument) -> Result<CraftDoc, String> {
        if d.parts.len() > MAX_PARTS || d.stages.len() > MAX_STAGES {
            return Err("the craft document is too large".to_string());
        }
        if !d.root_height.is_finite() || d.root_height < 0.0 {
            return Err(format!("the craft document's root height is {}", d.root_height));
        }
        let doc = CraftDoc {
            name: d.name.clone(),
            description: d.description.clone(),
            revision: d.revision.max(1),
            parts: d
                .parts
                .iter()
                .map(|p| {
                    let c = p.configuration.clone().unwrap_or_default();
                    DocPart {
                        id: p.id,
                        parent: p.parent,
                        name: p.part_name.clone(),
                        title: catalog.title_of(&p.part_name),
                        def: catalog.part(&p.part_name).cloned(),
                        loose: p.loose,
                        placement: Placement { org_pos: p.position.clone(), org_rot: p.rotation.clone(), attachment: p.attachment.clone() },
                        symmetry: p.symmetry.clone(),
                        mirror: p.mirror,
                        staging_decided: p.staging_decided,
                        editor: p.editor.clone(),
                        config: PartConfig {
                            tanks: c.has_tanks.then(|| {
                                c.tanks.iter().map(|t| TankDef { resource: t.resource.clone(), capacity: t.capacity, tier: t.insulation, amount: t.amount }).collect()
                            }),
                            feeds: c.feeds_stages.clone(),
                            loaded_for: c.loaded_for,
                            antenna_relay: c.antenna_relay,
                            legs_extended: c.legs_extended,
                            shape: c.shape.clone(),
                            // Normalised against the definition; a part the
                            // catalogue does not know keeps what it has.
                            seat_titles: match catalog.part(&p.part_name) {
                                Some(def) => normalise_seat_titles(def, &c.seat_titles),
                                None => c.seat_titles.clone(),
                            },
                        },
                    }
                })
                .collect(),
            stages: d.stages.iter().map(|s| DocStage { id: s.id, parts: s.parts.clone() }).collect(),
            next_stage_id: d.next_stage_id.max(d.stages.iter().map(|s| s.id.saturating_add(1)).max().unwrap_or(1)).max(1),
            root_height: d.root_height,
            root_position: d.root_position.clone(),
        };
        if doc.parts.iter().any(|p| !placement_is_finite(&p.placement)) {
            return Err("the craft document has a pose that is not a number".to_string());
        }
        for p in &doc.parts {
            if !p.config.shape.is_empty() {
                // Dimensions on a part with no shape, or outside its
                // ranges, are a damaged document; a part the catalogue
                // does not know keeps what it has.
                let checked = match p.def.as_deref() {
                    None => Ok(()),
                    Some(def) => match &def.shape {
                        Some(shape) => shape::check(shape, &p.config.shape),
                        None => Err("it has no dimensions".to_string()),
                    },
                };
                if let Err(why) = checked {
                    return Err(format!("the craft document gives {} dimensions it cannot have: {why}", p.title));
                }
            }
            for t in p.config.tanks.iter().flatten() {
                if !t.capacity.is_finite() || t.capacity < 0.0 {
                    return Err(format!("the craft document gives part {} a tank of {} L", p.id, t.capacity));
                }
                if !t.amount.is_finite() || t.amount < 0.0 || t.amount > t.capacity {
                    return Err(format!("the craft document fills part {}'s tank of {} L with {} L", p.id, t.capacity, t.amount));
                }
            }
        }
        // A part the catalogue no longer knows as stageable cannot be in a
        // stage; drop it there, as loading a vessel keeps an unknown part inert.
        let mut doc = doc;
        let stageable: BTreeSet<PartId> = doc.parts.iter().filter(|p| p.stageable()).map(|p| p.id).collect();
        for s in &mut doc.stages {
            s.parts.retain(|id| stageable.contains(id));
        }
        doc.check().map_err(|e| format!("the craft document is damaged: {e}"))?;
        Ok(doc)
    }
}

/// Most steps of history a document keeps. When one more is recorded the
/// oldest is forgotten: an undo then goes back this many changes and no
/// further.
pub const MAX_HISTORY: usize = 64;

/// The open document's history (specs/architecture.md §9): the craft as it
/// was before each change, and, after an undo, as it was before that.
///
/// It is a history of the craft: its parts, their configuration, the
/// staging order ([`CraftDoc::craft_only`]). A change that leaves those
/// alone (a part picked from the list and held, a loose part put down or
/// deleted, a new name) is not a step. It is not part of a save: it
/// belongs to the editing session, and a new document, an opened file or a
/// new timeline starts it afresh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// The document before each step, oldest first.
    undo: Vec<CraftDoc>,
    /// The document before each undo, the first undone last.
    redo: Vec<CraftDoc>,
}

impl History {
    /// Its steps: the documents before each step, oldest first, and before
    /// each undo, the first undone last.
    pub fn steps(&self) -> (&[CraftDoc], &[CraftDoc]) {
        (&self.undo, &self.redo)
    }

    /// A history of these steps ([`History::steps`]).
    pub fn from_steps(undo: Vec<CraftDoc>, redo: Vec<CraftDoc>) -> History {
        History { undo, redo }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_steps(&self) -> usize {
        self.redo.len()
    }

    /// The document went from `before` to `after` by something other than
    /// an undo or a redo. If the craft changed, that is a step: it can be
    /// undone, and what had been undone can no longer be redone.
    pub fn record(&mut self, before: &CraftDoc, after: &CraftDoc) {
        if before.craft_only() == after.craft_only() {
            return;
        }
        self.redo.clear();
        self.undo.push(before.clone());
        if self.undo.len() > MAX_HISTORY {
            let excess = self.undo.len() - MAX_HISTORY;
            self.undo.drain(..excess);
        }
    }

    /// One step back: the document as it is to be, or `None` if there is
    /// no step to take.
    pub fn undo(&mut self, current: &CraftDoc) -> Option<CraftDoc> {
        let then = self.undo.pop()?;
        self.redo.push(current.clone());
        Some(current.restored(&then))
    }

    /// One step forward again.
    pub fn redo(&mut self, current: &CraftDoc) -> Option<CraftDoc> {
        let then = self.redo.pop()?;
        self.undo.push(current.clone());
        Some(current.restored(&then))
    }
}

/// The name of the file a craft of this name is kept in, without its
/// extension; or why there cannot be a craft of this name. Any character a
/// player might put in a name is allowed; what a file system might not
/// take is written `%XX`, so two names never share a file.
pub fn file_stem(name: &str) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("a craft needs a name to be saved under".to_string());
    }
    if name.trim() != name {
        return Err("a craft's name cannot begin or end with a space".to_string());
    }
    if name.chars().count() > 120 {
        return Err("a craft's name can be 120 characters long".to_string());
    }
    if name.chars().any(char::is_control) {
        return Err("a craft's name cannot hold control characters".to_string());
    }
    let mut stem = String::new();
    for (i, c) in name.chars().enumerate() {
        let plain = c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_') || (c == '.' && i > 0);
        if plain {
            stem.push(c);
        } else {
            let mut buffer = [0u8; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                stem.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Ok(stem)
}

fn placement_is_finite(p: &Placement) -> bool {
    let v = |v: &Option<pb::Vec3>| v.as_ref().is_none_or(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
    v(&p.org_pos)
        && p.org_rot.as_ref().is_none_or(|q| q.x.is_finite() && q.y.is_finite() && q.z.is_finite() && q.w.is_finite())
        && p.attachment.as_ref().is_none_or(|a| v(&a.srf_attach_pos) && v(&a.srf_attach_normal))
}

/// For every stageable part of the craft, its default *depth* in the
/// staging order: 0 is the last stage to fire, 1 the one before it, and so
/// on.
///
/// The rule is stock KSP's, which the old mod left in charge
/// (`StageManager.FindStageIndices` with the stock decouplers' offsets):
/// walking down from the root, an engine fires with the stage it hangs in;
/// a decoupler fires one stage earlier than what is above it, and
/// everything below a decoupler one stage earlier again, so that an engine
/// burns out before the decoupler above it drops it. An engine with `k`
/// decouplers between it and the root has depth `2k`; a decoupler with `k`
/// above it has depth `2k + 1`.
pub fn default_depths(doc: &CraftDoc) -> BTreeMap<PartId, usize> {
    // Decouplers on the way to the root, the part itself not counted.
    let mut above: BTreeMap<PartId, usize> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for p in doc.craft_parts() {
        let inherited = above.get(&p.parent).copied().unwrap_or(0);
        let is_decoupler = p.def.as_deref().is_some_and(|d| d.decoupler.is_some());
        above.insert(p.id, inherited + usize::from(is_decoupler));
        if p.stageable() {
            out.insert(p.id, 2 * inherited + usize::from(is_decoupler));
        }
    }
    out
}

/// See [`default_depths`].
pub fn default_depth(doc: &CraftDoc, part: PartId) -> Option<usize> {
    default_depths(doc).get(&part).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> &'static Catalog {
        Catalog::builtin()
    }

    fn part(name: &str, parent: Option<usize>) -> ReportedPart {
        ReportedPart { name: name.to_string(), parent, ..Default::default() }
    }

    fn minter(next: &mut u32) -> impl FnMut() -> PartId + '_ {
        move || {
            *next += 1;
            *next
        }
    }

    /// probe, tank, upper engine, decoupler, tank, booster engine.
    fn two_stage() -> Report {
        Report {
            name: "Test".to_string(),
            description: String::new(),
            root_height: 0.0,
            root_position: None,
            parts: vec![
                part("probeCore", None),
                part("cryoTank", Some(0)),
                part("vacEngine", Some(1)),
                part("decoupler", Some(2)),
                part("boosterTank", Some(3)),
                part("boosterEngine", Some(4)),
            ],
        }
    }

    fn with_ids(mut report: Report, ids: &[PartId]) -> Report {
        for (p, id) in report.parts.iter_mut().zip(ids) {
            p.id = *id;
        }
        report
    }

    fn firing_order(doc: &CraftDoc) -> Vec<Vec<PartId>> {
        doc.stages.iter().map(|s| s.parts.clone()).collect()
    }

    #[test]
    fn new_parts_get_ids_and_a_default_firing_order_that_burns_before_it_drops() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);
        doc.check().unwrap();
        // Booster engine, then the decoupler, then the upper engine.
        assert_eq!(firing_order(&doc), vec![vec![6], vec![4], vec![3]]);
        // Every engine below a decoupler fires before that decoupler does.
        let craft = doc.to_craft(catalog()).unwrap();
        assert_eq!(craft.parts.iter().map(|p| p.stage).collect::<Vec<_>>(), vec![None, None, Some(2), Some(1), None, Some(0)]);
    }

    #[test]
    fn building_part_by_part_gives_the_same_order_as_reporting_the_whole() {
        let whole = two_stage();
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let mut ids: Vec<PartId> = Vec::new();
        for n in 1..=whole.parts.len() {
            let mut report = Report { parts: whole.parts[..n].to_vec(), ..whole.clone() };
            for (p, id) in report.parts.iter_mut().zip(&ids) {
                p.id = *id;
            }
            ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
            doc.check().unwrap();
        }
        let mut at_once = CraftDoc::new();
        let mut next = 0;
        at_once.apply(catalog(), &whole, minter(&mut next)).unwrap();
        assert_eq!(firing_order(&doc), firing_order(&at_once));
        assert_eq!(doc.parts, at_once.parts);
    }

    #[test]
    fn a_detached_subtree_keeps_ids_configuration_and_its_place_in_the_order() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        // The player reorders: the decoupler into a new first stage; and
        // fills the booster tank differently.
        doc.set_stage(&[ids[3]], StageTarget::NewAt(0)).unwrap();
        let loadout = vec![TankDef::full("RP-1".to_string(), 10.0, 0)];
        doc.set_tank_loadout(catalog(), &[ids[4]], &loadout, false).unwrap();
        let order = firing_order(&doc);
        let stage_ids: Vec<StageId> = doc.stages.iter().map(|s| s.id).collect();

        // Detach the decoupler and everything below it: held.
        let mut held = with_ids(two_stage(), &ids);
        held.parts[3].parent = None;
        held.parts[3].loose = true;
        assert_eq!(doc.apply(catalog(), &held, minter(&mut next)).unwrap(), ids);
        doc.check().unwrap();
        assert_eq!(doc.craft_parts().map(|p| p.id).collect::<Vec<_>>(), ids[..3]);
        assert_eq!(doc.loose_parts().map(|p| p.id).collect::<Vec<_>>(), ids[3..]);
        // Not in the craft that would be launched...
        let craft = doc.to_craft(catalog()).unwrap();
        assert_eq!(craft.parts.len(), 3);
        assert_eq!(craft.parts.iter().filter_map(|p| p.stage).collect::<Vec<_>>(), vec![0]);
        // ...but still holding its place and its configuration.
        assert_eq!(firing_order(&doc), order);
        assert_eq!(doc.part(ids[4]).unwrap().config.tanks, Some(loadout.clone()));

        // Re-attached, somewhere else: everything is as it was.
        let mut back = with_ids(two_stage(), &ids);
        back.parts[3].parent = Some(1);
        assert_eq!(doc.apply(catalog(), &back, minter(&mut next)).unwrap(), ids);
        doc.check().unwrap();
        assert_eq!(firing_order(&doc), order);
        assert_eq!(doc.stages.iter().map(|s| s.id).collect::<Vec<_>>(), stage_ids);
        assert_eq!(doc.part(ids[4]).unwrap().config.tanks, Some(loadout));
        assert_eq!(next, 6, "no id was minted for a part that already had one");
    }

    #[test]
    fn deleting_a_part_destroys_its_id_and_configuration_and_only_its() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        // Delete the booster engine.
        let mut report = with_ids(two_stage(), &ids);
        report.parts.pop();
        doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        doc.check().unwrap();
        assert!(doc.part(ids[5]).is_none());
        // Its stage went with it; the others are untouched.
        assert_eq!(firing_order(&doc), vec![vec![ids[3]], vec![ids[2]]]);
        // The same kind of part put back is a new part with a new id.
        let again = doc.apply(catalog(), &with_ids(two_stage(), &ids[..5]), minter(&mut next)).unwrap();
        assert_eq!(&again[..5], &ids[..5]);
        assert_eq!(again[5], 7);
        // An id the document no longer holds is not honoured.
        let mut stale = with_ids(two_stage(), &ids[..5]);
        stale.parts[5].id = ids[5];
        let mut other = doc.clone();
        assert_eq!(other.apply(catalog(), &stale, minter(&mut next)).unwrap()[5], 7 + 1);
    }

    #[test]
    fn an_id_claimed_twice_goes_to_the_first_and_the_second_is_a_new_part() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        let mut report = with_ids(two_stage(), &ids);
        report.parts.push(ReportedPart { id: ids[5], ..part("boosterEngine", Some(4)) });
        let got = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        doc.check().unwrap();
        assert_eq!(&got[..6], &ids[..]);
        assert_eq!(got[6], 7);
    }

    #[test]
    fn changing_the_root_keeps_every_id_and_the_order() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        let order = firing_order(&doc);
        // The same parts, rooted at the booster tank.
        let names = ["boosterTank", "boosterEngine", "decoupler", "vacEngine", "cryoTank", "probeCore"];
        let parents = [None, Some(0), Some(0), Some(2), Some(3), Some(4)];
        let old = [4usize, 5, 3, 2, 1, 0];
        let report = Report {
            name: "Test".to_string(),
            description: String::new(),
            root_height: 0.0,
            root_position: None,
            parts: (0..6).map(|i| ReportedPart { id: ids[old[i]], ..part(names[i], parents[i]) }).collect(),
        };
        let got = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        doc.check().unwrap();
        assert_eq!(got, old.iter().map(|i| ids[*i]).collect::<Vec<_>>());
        assert_eq!(firing_order(&doc), order);
        assert_eq!(doc.root().unwrap().id, ids[4]);
    }

    #[test]
    fn a_report_that_is_not_a_forest_is_refused_and_changes_nothing() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        let before = doc.clone();
        let mut forward = two_stage();
        forward.parts[1].parent = Some(4);
        let mut two_roots = two_stage();
        two_roots.parts[3].parent = None;
        let mut self_symmetric = two_stage();
        self_symmetric.parts[2].symmetry = vec![2];
        let mut nan = two_stage();
        nan.parts[2].placement.org_pos = Some(pb::Vec3 { x: f32::NAN, y: 0.0, z: 0.0 });
        for bad in [forward, two_roots, self_symmetric, nan] {
            assert!(matches!(doc.apply(catalog(), &bad, minter(&mut next)), Err(DocError::Invalid(_))));
            assert_eq!(doc, before);
        }
        assert_eq!(next, 6, "a refused report mints nothing");
    }

    #[test]
    fn staging_commands_move_parts_and_stages_and_refuse_what_cannot_be_staged() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        let (upper, decoupler, booster) = (ids[2], ids[3], ids[5]);
        let stage = |doc: &CraftDoc, part| doc.stage_of(part).unwrap();
        // Everything into the booster's stage: the emptied stages go.
        let first = stage(&doc, booster);
        doc.set_stage(&[upper, decoupler], StageTarget::Stage(first)).unwrap();
        doc.check().unwrap();
        assert_eq!(firing_order(&doc), vec![vec![booster, upper, decoupler]]);
        // A new last stage for the upper engine.
        doc.set_stage(&[upper], StageTarget::NewAt(1)).unwrap();
        assert_eq!(firing_order(&doc), vec![vec![booster, decoupler], vec![upper]]);
        // Unstaged: it never fires, and the stage it left is gone.
        doc.set_stage(&[upper], StageTarget::Unstaged).unwrap();
        assert_eq!(firing_order(&doc), vec![vec![booster, decoupler]]);
        assert_eq!(doc.to_craft(catalog()).unwrap().parts[2].stage, None);
        // An added stage stays empty until it is removed, and moves.
        let added = doc.add_stage(0).unwrap();
        doc.move_stage(added, 1).unwrap();
        assert_eq!(firing_order(&doc), vec![vec![booster, decoupler], vec![]]);
        // Launching skips it.
        assert_eq!(doc.to_craft(catalog()).unwrap().parts[5].stage, Some(0));
        doc.remove_stage(added).unwrap();
        doc.check().unwrap();

        let before = doc.clone();
        assert_eq!(doc.set_stage(&[ids[0]], StageTarget::Stage(first)), Err(DocError::Refused(format!("{} does nothing when staged", doc.part(ids[0]).unwrap().title))));
        assert_eq!(doc.set_stage(&[99], StageTarget::Stage(first)), Err(DocError::UnknownPart(99)));
        assert_eq!(doc.set_stage(&[booster], StageTarget::Stage(99)), Err(DocError::UnknownStage(99)));
        assert!(matches!(doc.set_stage(&[booster], StageTarget::NewAt(2)), Err(DocError::Invalid(_))));
        assert!(matches!(doc.set_stage(&[booster, booster], StageTarget::Unstaged), Err(DocError::Invalid(_))));
        assert!(matches!(doc.move_stage(first, 1), Err(DocError::Invalid(_))));
        assert!(matches!(doc.remove_stage(first), Err(DocError::Refused(_))));
        assert!(matches!(doc.add_stage(2), Err(DocError::Invalid(_))));
        assert_eq!(doc, before, "a refused command changes nothing");
    }

    #[test]
    fn a_symmetric_pair_shares_a_stage_by_default() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let mut report = Report {
            name: String::new(),
            description: String::new(),
            root_height: 0.0,
            root_position: None,
            parts: vec![
                part("probeCore", None),
                part("boosterTank", Some(0)),
                part("boosterEngine", Some(1)),
                part("decoupler", Some(1)),
                part("decoupler", Some(1)),
                part("boosterTank", Some(3)),
                part("boosterTank", Some(4)),
                part("boosterEngine", Some(5)),
                part("boosterEngine", Some(6)),
            ],
        };
        for (a, b) in [(3, 4), (5, 6), (7, 8)] {
            report.parts[a].symmetry = vec![b];
            report.parts[b].symmetry = vec![a];
        }
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        doc.check().unwrap();
        assert_eq!(firing_order(&doc), vec![vec![ids[7], ids[8]], vec![ids[3], ids[4]], vec![ids[2]]]);
        assert_eq!(doc.part(ids[3]).unwrap().symmetry, vec![ids[4]]);
    }

    #[test]
    fn a_document_round_trips_through_the_save_schema() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        doc.set_tank_loadout(catalog(), &[ids[4]], &[TankDef::full("RP-1".to_string(), 10.0, 1)], false).unwrap();
        doc.add_stage(0).unwrap();
        let mut held = with_ids(two_stage(), &ids);
        held.parts[5].parent = None;
        held.parts[5].loose = true;
        doc.apply(catalog(), &held, minter(&mut next)).unwrap();
        assert_eq!(CraftDoc::from_proto(catalog(), &doc.to_proto()).unwrap(), doc);
        // A starting amount, a tank emptied by hand and a description too;
        // an emptied tank is not one that waits to be loaded.
        doc.set_tank_loadout(catalog(), &[ids[4]], &[TankDef { resource: "RP-1".to_string(), capacity: 10.0, tier: 1, amount: 2.5 }], false).unwrap();
        doc.set_tank_loadout(catalog(), &[ids[1]], &[], false).unwrap();
        doc.describe("Two stages.").unwrap();
        let read = CraftDoc::from_proto(catalog(), &doc.to_proto()).unwrap();
        assert_eq!(read, doc);
        assert_eq!(read.part(ids[4]).unwrap().loadout()[0].amount, 2.5);
        assert!(read.part(ids[1]).unwrap().loadout().is_empty() && !read.part(ids[1]).unwrap().uninitialised());
        assert_eq!(read.to_craft(catalog()).unwrap().parts[1].tanks, Some(Vec::new()), "it is launched with nothing");
        // More in a tank than it holds is a damaged document.
        let mut damaged = doc.to_proto();
        damaged.parts[4].configuration.as_mut().unwrap().tanks[0].amount = 10.5;
        assert!(CraftDoc::from_proto(catalog(), &damaged).is_err());
    }

    #[test]
    fn a_tank_loadout_must_fit_the_tank_and_name_real_resources() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let ids = doc.apply(catalog(), &two_stage(), minter(&mut next)).unwrap();
        let tank = ids[4];
        let default: f64 = doc.part(tank).unwrap().def.as_ref().unwrap().tanks.iter().map(|t| t.capacity).sum();
        let full = |resource: &str, capacity: f64| TankDef::full(resource.to_string(), capacity, 0);
        let before = doc.clone();
        assert!(matches!(doc.set_tank_loadout(catalog(), &[tank], &[full("Unobtainium", 1.0)], false), Err(DocError::Invalid(_))));
        assert!(matches!(doc.set_tank_loadout(catalog(), &[tank], &[full("RP-1", default * 2.0)], false), Err(DocError::Refused(_))));
        assert!(matches!(doc.set_tank_loadout(catalog(), &[tank], &[full("RP-1", f64::NAN)], false), Err(DocError::Invalid(_))));
        assert!(matches!(doc.set_tank_loadout(catalog(), &[ids[0]], &[full("RP-1", 1.0)], false), Err(DocError::Refused(_))));
        assert_eq!(doc, before);
        // Charge is not a fluid: no tank holds it.
        assert_eq!(
            doc.set_tank_loadout(catalog(), &[tank], &[full("Electric Charge", 1.0)], false),
            Err(DocError::Refused("Electric Charge is not something a tank holds".to_string()))
        );
        assert_eq!(doc, before);
        doc.set_tank_loadout(catalog(), &[tank], &[full("RP-1", default)], false).unwrap();
        assert_eq!(doc.to_craft(catalog()).unwrap().parts[4].tanks, Some(vec![full("RP-1", default)]));
        // No tanks: back to automatic loading, which loads it at once for
        // the booster engine that draws from it.
        doc.set_tank_loadout(catalog(), &[tank], &[], true).unwrap();
        assert_eq!(doc.part(tank).unwrap().config.tanks.as_deref(), Some(for_engine(&doc, tank, ids[5]).as_slice()));
    }

    /// What [`engine_loadout`] gives the tank of `tank` for `engine`.
    fn for_engine(doc: &CraftDoc, tank: PartId, engine: PartId) -> Vec<TankDef> {
        let volume = tank_volume(doc.part(tank).unwrap().def.as_ref().unwrap()).unwrap();
        engine_loadout(volume, doc.part(engine).unwrap().engine().unwrap(), |_| TIER_MLI)
    }

    fn uninitialised(doc: &CraftDoc) -> Vec<PartId> {
        doc.parts.iter().filter(|p| p.uninitialised()).map(|p| p.id).collect()
    }

    /// Invariants of every loadout an engine gives: it fills the volume
    /// exactly as the fit rule counts it, and is in the engine's proportions.
    fn assert_loaded_for(doc: &CraftDoc, tank: PartId, engine: PartId) {
        let part = doc.part(tank).unwrap();
        let volume = tank_volume(part.def.as_ref().unwrap()).unwrap();
        let tanks = part.config.tanks.as_ref().unwrap_or_else(|| panic!("{} has no loadout", part.title));
        assert!((defs::tank_footprint(tanks) - volume).abs() < 1e-9 * volume, "{tanks:?} in {volume}");
        let e = doc.part(engine).unwrap().engine().unwrap();
        assert_eq!(tanks.iter().map(|t| t.resource.as_str()).collect::<Vec<_>>(), e.propellants.iter().map(|p| p.resource.as_str()).collect::<Vec<_>>());
        for (t, p) in tanks.iter().zip(&e.propellants) {
            let want = p.ratio / e.propellants.iter().map(|p| p.ratio).sum::<f64>();
            assert!((t.capacity / volume - want).abs() < 1e-12, "{} is {} of the tank, the engine burns {want}", t.resource, t.capacity / volume);
        }
    }

    #[test]
    fn a_tank_starts_with_nothing_in_it_and_is_loaded_for_the_first_engine_connected_to_it() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        // A probe and two tanks: nothing draws from them.
        let mut report = Report { parts: vec![part("probeCore", None), part("cryoTank", Some(0)), part("serviceTank", Some(1))], ..Default::default() };
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        assert_eq!(uninitialised(&doc), vec![ids[1], ids[2]]);
        assert!(doc.part(ids[1]).unwrap().loadout().is_empty());
        assert_eq!(doc.problem(), None, "an empty tank does not stop a launch");
        // It launches as it is: empty, at its dry mass.
        let craft = doc.to_craft(catalog()).unwrap();
        assert_eq!(craft.parts[1].tanks, Some(Vec::new()));

        // An engine under them: both tanks are in its stage, and are loaded
        // with what it burns, in its proportions, filling each volume (the
        // service tank's declared 400 L, not its default loadout's 300).
        report = with_ids(report, &ids);
        report.parts.push(part("vacEngine", Some(2)));
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        assert_eq!(uninitialised(&doc), Vec::<PartId>::new());
        assert_loaded_for(&doc, ids[1], ids[3]);
        assert_loaded_for(&doc, ids[2], ids[3]);
        assert_eq!(doc.part(ids[2]).unwrap().config.tanks.as_ref().unwrap().iter().map(|t| t.capacity).sum::<f64>(), 400.0);
        doc.check().unwrap();
    }

    #[test]
    fn a_loaded_tank_is_never_loaded_again_whatever_engines_come_and_go() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let mut report = Report { parts: vec![part("probeCore", None), part("cryoTank", Some(0)), part("vacEngine", Some(1))], ..Default::default() };
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        let hydrolox = doc.part(ids[1]).unwrap().config.tanks.clone().unwrap();
        assert_eq!(hydrolox, for_engine(&doc, ids[1], ids[2]));
        // The engine is deleted: the tank keeps what it was given.
        report = with_ids(report, &ids);
        report.parts.pop();
        doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        assert_eq!(doc.part(ids[1]).unwrap().config.tanks, Some(hydrolox.clone()));
        // A kerosene engine in its place: still hydrogen and oxygen.
        report.parts.push(part("boosterEngine", Some(1)));
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        assert_eq!(doc.part(ids[1]).unwrap().config.tanks, Some(hydrolox));
        // The player's own choice is not overwritten either, and an empty
        // choice is not possible: no tanks means "automatic" again, which
        // loads it for the engine there now.
        let own = vec![TankDef::full("Hydrazine".to_string(), 100.0, 1)];
        doc.set_tank_loadout(catalog(), &[ids[1]], &own, false).unwrap();
        let mut again = with_ids(report.clone(), &ids);
        again.parts.push(part("vacEngine", Some(1)));
        doc.apply(catalog(), &again, minter(&mut next)).unwrap();
        assert_eq!(doc.part(ids[1]).unwrap().config.tanks, Some(own));
        doc.apply(catalog(), &with_ids(report, &ids), minter(&mut next)).unwrap();
        doc.set_tank_loadout(catalog(), &[ids[1]], &[], true).unwrap();
        assert_loaded_for(&doc, ids[1], ids[2]);
        assert_eq!(doc.part(ids[2]).unwrap().name, "boosterEngine");
    }

    #[test]
    fn an_engine_loads_only_the_tanks_it_can_draw_from_and_staging_decides_that() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        // probe, upper tank, [vac engine later], decoupler, lower tank, booster engine.
        let mut report = Report {
            parts: vec![part("probeCore", None), part("cryoTank", Some(0)), part("decoupler", Some(1)), part("boosterTank", Some(2)), part("boosterEngine", Some(3))],
            ..Default::default()
        };
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        // The booster engine is below the decoupler: it draws from the
        // lower tank and not from the upper one.
        assert_eq!(uninitialised(&doc), vec![ids[1]]);
        assert_loaded_for(&doc, ids[3], ids[4]);
        assert_eq!(doc.engines_drawing_from(), BTreeMap::from([(ids[1], vec![]), (ids[3], vec![ids[4]])]));
        // Taking the decoupler out of the staging order makes it one stage:
        // the engine now draws from the upper tank too, and loads it.
        let mut merged = doc.clone();
        merged.set_stage(&[ids[2]], StageTarget::Unstaged).unwrap();
        assert_loaded_for(&merged, ids[1], ids[4]);
        // Left alone, the upper tank waits for its own engine.
        report = with_ids(report, &ids);
        report.parts.insert(2, part("vacEngine", Some(1)));
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        assert_loaded_for(&doc, ids[1], ids[2]);
        assert_loaded_for(&doc, ids[4], ids[5]);
        // A loose engine is not part of the craft and loads nothing; nor
        // is a loose tank loaded.
        let mut other = CraftDoc::new();
        let loose = Report {
            parts: vec![
                part("probeCore", None),
                part("cryoTank", Some(0)),
                ReportedPart { loose: true, ..part("vacEngine", None) },
                ReportedPart { loose: true, ..part("boosterTank", None) },
                part("boosterEngine", Some(3)),
            ],
            ..Default::default()
        };
        let ids = other.apply(catalog(), &loose, minter(&mut next)).unwrap();
        assert_eq!(uninitialised(&other), vec![ids[1], ids[3]]);
    }

    #[test]
    fn engines_of_different_chemistry_reaching_one_tank_together_load_it_for_the_first_to_fire() {
        // Both engines hang in the one stage that is never discarded; the
        // kerosene engine is moved to fire first, and then both arrive at
        // an empty tank in one report.
        let build = |vac_first: bool| {
            let mut doc = CraftDoc::new();
            let mut next = 0;
            let engines = Report {
                parts: vec![part("probeCore", None), part("vacEngine", Some(0)), part("boosterEngine", Some(0))],
                ..Default::default()
            };
            let ids = doc.apply(catalog(), &engines, minter(&mut next)).unwrap();
            let first = if vac_first { ids[1] } else { ids[2] };
            doc.set_stage(&[first], StageTarget::NewAt(0)).unwrap();
            let mut with_tank = with_ids(engines, &ids);
            with_tank.parts.push(part("cryoTank", Some(0)));
            let ids = doc.apply(catalog(), &with_tank, minter(&mut next)).unwrap();
            assert_eq!(doc.engines_drawing_from()[&ids[3]].first(), Some(&first));
            assert_loaded_for(&doc, ids[3], first);
            doc
        };
        build(true);
        build(false);
    }

    #[test]
    fn fixed_contents_are_never_uninitialised_and_a_solid_motor_loads_no_tank() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let report = Report {
            parts: vec![part("probeCore", None), part("monoTank", Some(0)), part("cryoTank", Some(0)), part("solidBooster", Some(2))],
            ..Default::default()
        };
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        // A monopropellant tank and a solid motor's grain hold what their
        // definitions say, with nobody having chosen anything.
        for fixed in [ids[1], ids[3]] {
            let p = doc.part(fixed).unwrap();
            assert!(!p.uninitialised() && p.config.tanks.is_none());
            assert_eq!(p.loadout(), p.def.as_ref().unwrap().tanks.as_slice());
        }
        // The solid motor is in the cryogenic tank's stage and is the only
        // engine: the tank is not filled with solid propellant.
        assert_eq!(uninitialised(&doc), vec![ids[2]]);
        assert_eq!(doc.engines_drawing_from()[&ids[2]], Vec::<PartId>::new());
        let before = doc.clone();
        assert_eq!(
            doc.load_tanks_for_engine(catalog(), &[ids[2]], Some(ids[3])),
            Err(DocError::Refused("RT-10 Solid Booster is a solid motor: it burns only what is cast into it".to_string()))
        );
        assert_eq!(doc.load_tanks_for_engine(catalog(), &[ids[2]], None), Err(DocError::Refused("no engine draws from CT-2 Cryogenic Tank".to_string())));
        // The grain cannot be given anything else, and reset is its own contents.
        assert!(matches!(doc.set_tank_loadout(catalog(), &[ids[3]], &[TankDef::full("RP-1".to_string(), 1.0, 0)], false), Err(DocError::Refused(_))));
        assert_eq!(doc, before);
        doc.set_tank_loadout(catalog(), &[ids[3]], &[], true).unwrap();
        assert_eq!(doc, before, "nothing changed, so the revision did not");
    }

    #[test]
    fn loading_for_an_engine_on_request_is_the_same_loading_and_refuses_what_it_cannot_do() {
        let mut doc = CraftDoc::new();
        let mut next = 0;
        let report = Report {
            parts: vec![part("probeCore", None), part("cryoTank", Some(0)), part("vacEngine", Some(1)), part("boosterEngine", Some(1)), part("monoTank", Some(0))],
            ..Default::default()
        };
        let ids = doc.apply(catalog(), &report, minter(&mut next)).unwrap();
        let (tank, vac, booster, mono) = (ids[1], ids[2], ids[3], ids[4]);
        // The player empties it of oxygen; then asks for the kerosene engine.
        doc.set_tank_loadout(catalog(), &[tank], &[TankDef::full("Liquid Hydrogen".to_string(), 5.0, 3)], false).unwrap();
        let revision = doc.revision;
        doc.load_tanks_for_engine(catalog(), &[tank], Some(booster)).unwrap();
        assert_loaded_for(&doc, tank, booster);
        assert!(doc.revision > revision);
        // The insulation the player chose is kept. The tank is given
        // hydrogen under zero boil-off and oxygen under heavy insulation;
        // balanced for the hydrogen engine both keep their tiers, the
        // split is the engine's, and it fills the volume with the
        // insulation counted.
        let own = [TankDef::full("Liquid Hydrogen".to_string(), 50.0, TIER_ZBO), TankDef::full("Liquid Oxygen".to_string(), 5.0, 1)];
        doc.set_tank_loadout(catalog(), &[tank], &own, false).unwrap();
        doc.load_tanks_for_engine(catalog(), &[tank], Some(vac)).unwrap();
        let balanced = doc.part(tank).unwrap().config.tanks.clone().unwrap();
        assert_eq!(balanced.iter().map(|t| (t.resource.as_str(), t.tier)).collect::<Vec<_>>(), vec![("Liquid Hydrogen", TIER_ZBO), ("Liquid Oxygen", 1)]);
        let volume = tank_volume(doc.part(tank).unwrap().def.as_ref().unwrap()).unwrap();
        assert!((defs::tank_footprint(&balanced) - volume).abs() < 1e-9 * volume, "it fills the tank, insulation and all");
        assert!((balanced[0].capacity / balanced[1].capacity - 60.0 / 21.0).abs() < 1e-12, "in the proportions the engine burns");
        // For the kerosene engine: oxygen stays under its heavy insulation,
        // kerosene is new and gets plain insulation, hydrogen goes.
        doc.load_tanks_for_engine(catalog(), &[tank], Some(booster)).unwrap();
        let balanced = doc.part(tank).unwrap().config.tanks.clone().unwrap();
        assert_eq!(balanced.iter().map(|t| (t.resource.as_str(), t.tier)).collect::<Vec<_>>(), vec![("RP-1", TIER_MLI), ("Liquid Oxygen", 1)]);
        assert!((defs::tank_footprint(&balanced) - volume).abs() < 1e-9 * volume);
        assert!((balanced[0].capacity / balanced[1].capacity - 45.0 / 55.0).abs() < 1e-12);
        doc.set_tank_loadout(catalog(), &[tank], &[], true).unwrap();

        // No engine named: the one a new tank would have had.
        doc.load_tanks_for_engine(catalog(), &[tank], None).unwrap();
        let first = doc.engines_drawing_from()[&tank][0];
        assert_loaded_for(&doc, tank, first);
        // A tank with fixed contents can be loaded for an engine too, if it
        // may hold what the engine burns (nothing restricts this one).
        doc.load_tanks_for_engine(catalog(), &[mono], Some(vac)).unwrap();
        assert_loaded_for(&doc, mono, vac);
        doc.set_tank_loadout(catalog(), &[mono], &[], true).unwrap();
        assert_eq!(doc.part(mono).unwrap().config.tanks, None);

        let before = doc.clone();
        assert_eq!(doc.load_tanks_for_engine(catalog(), &[tank], Some(ids[0])), Err(DocError::Refused("OKTO Probe Core is not an engine".to_string())));
        assert_eq!(doc.load_tanks_for_engine(catalog(), &[tank], Some(99)), Err(DocError::UnknownPart(99)));
        assert_eq!(doc.load_tanks_for_engine(catalog(), &[99], None), Err(DocError::UnknownPart(99)));
        assert_eq!(doc.load_tanks_for_engine(catalog(), &[vac], None), Err(DocError::Refused("LV-H Vacuum Engine has no tank".to_string())));
        assert!(matches!(doc.load_tanks_for_engine(catalog(), &[], None), Err(DocError::Invalid(_))));
        assert!(matches!(doc.load_tanks_for_engine(catalog(), &[tank, tank], None), Err(DocError::Invalid(_))));
        assert_eq!(doc, before, "a refused command changes nothing");
    }
}
