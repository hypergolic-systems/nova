//! Composition: a launcher and the payload crafts chosen for its Payload
//! parts made into one craft
//! (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §4).
//!
//! A **launcher** has at least one Payload part (a slot); a **payload
//! craft** has exactly one Payload Adapter and no Payload part. Each slot
//! is filled by its payload craft, without its adapter, re-rooted at the
//! part the adapter was on (the mounting part), whose node that held the
//! adapter is put where the Payload part's node was, facing the same way,
//! with the roll the Payload part had. The Payload parts go; the payloads'
//! stages are merged above the launcher's, level by level.
//!
//! The contract checks (§5) say how a payload craft meets its slot: its
//! mass, whether its parts stay inside the Payload's solid, and whether
//! its adapter is the size of the node it goes on ([`check_slots`]).
//!
//! Pure functions over [`CraftDef`]s: placements are in the craft's frame
//! (KSP's part axes, +Y up the stack), and nothing here panics on any
//! craft.

use std::collections::BTreeSet;

use nova_proto::save as pb;

use crate::catalog::{Catalog, CraftDef, CraftPart};
use crate::shape::{self, Shape, ShapeKind};
use crate::world::{quat_conj, quat_mul, quat_rotate, quat_unit};

type Quat = [f64; 4];
type Vec3 = [f64; 3];

const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];
/// Where the Payload part's node faces, in its own axes.
const PAYLOAD_NODE_DIRECTION: Vec3 = [0.0, -1.0, 0.0];

/// The mounting part of a stripped payload craft and the index of its node
/// that held the adapter (into its definition's `attach_nodes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mount {
    pub part: usize,
    pub node: i32,
}

fn kind(catalog: &Catalog, p: &CraftPart) -> Option<ShapeKind> {
    catalog.part(&p.part)?.shape.as_ref().map(|s| s.kind)
}

/// Whether a part with this definition is a Payload Adapter: the one rule
/// for the part a payload craft goes up without ([`solo`], [`compose`]),
/// which the editor's aerodynamic model leaves out as the launch does
/// (`aero::doc_shape`, AERO-15).
pub fn is_adapter(def: &crate::catalog::PartDef) -> bool {
    def.shape.as_ref().is_some_and(|s| s.kind == ShapeKind::Adapter)
}

fn part_title(catalog: &Catalog, name: &str) -> String {
    catalog.part(name).map_or_else(|| name.to_string(), |d| d.title.clone())
}

fn craft_title(craft: &CraftDef) -> &str {
    if craft.title.trim().is_empty() {
        &craft.name
    } else {
        &craft.title
    }
}

/// The Payload parts of a craft, in slot order: their order in the craft
/// (tree order, parents first).
pub fn slots(catalog: &Catalog, craft: &CraftDef) -> Vec<usize> {
    (0..craft.parts.len()).filter(|&i| kind(catalog, &craft.parts[i]) == Some(ShapeKind::Payload)).collect()
}

/// A slot's contract: the Payload part's dimensions, and whether it is on
/// its neighbour's side (surface-attached) rather than on a stack node.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub dims: shape::PayloadDims,
    pub side: bool,
}

/// The contract of each of the craft's slots, in slot order ([`slots`]).
pub fn slot_contracts(catalog: &Catalog, craft: &CraftDef) -> Vec<Slot> {
    slots(catalog, craft)
        .into_iter()
        .filter_map(|i| {
            let p = &craft.parts[i];
            let dims = match catalog.part(&p.part)?.shape.as_ref().map(|s| shape::resolve(s, &p.shape))? {
                Shape::Payload(d) => d,
                _ => return None,
            };
            let side = p.parent.is_some() && p.placement.attachment.as_ref().is_some_and(|a| a.parent_node_index < 0);
            Some(Slot { dims, side })
        })
        .collect()
}

/// How many Payload Adapters the craft has, and the diameter of the one
/// when it has exactly one.
pub fn adapters(catalog: &Catalog, craft: &CraftDef) -> (usize, Option<f64>) {
    let found: Vec<f64> = craft
        .parts
        .iter()
        .filter_map(|p| match catalog.part(&p.part)?.shape.as_ref().map(|s| shape::resolve(s, &p.shape))? {
            Shape::Adapter { diameter } => Some(diameter),
            _ => None,
        })
        .collect();
    (found.len(), if found.len() == 1 { found.first().copied() } else { None })
}

/// Whether the craft is one tree, parents first, as a launch requires
/// ([`crate::world::World::launch_craft`]): what every index below relies on.
fn check_tree(craft: &CraftDef) -> Result<(), String> {
    let tree = !craft.parts.is_empty()
        && craft.parts[0].parent.is_none()
        && craft.parts.iter().enumerate().skip(1).all(|(i, p)| p.parent.is_some_and(|q| q < i));
    if tree {
        Ok(())
    } else {
        Err(format!("{} is not one tree", craft_title(craft)))
    }
}

fn children(craft: &CraftDef, of: usize) -> Vec<usize> {
    (0..craft.parts.len()).filter(|&i| craft.parts[i].parent == Some(of)).collect()
}

/// The craft rooted at `new_root`: the parent links on the path to the old
/// root reversed, each reversed joint's node indices swapped, the parts
/// ordered parents first with `new_root` first. Placements are unchanged
/// (they are in the craft's frame, which does not move); stages, feed
/// marks and configuration go with their parts. A reversed surface joint
/// keeps its old `srf_attach_pos`/`srf_attach_normal`. `Err` if the craft
/// is not one tree or has no such part.
pub fn reroot(craft: &CraftDef, new_root: usize) -> Result<CraftDef, String> {
    reroot_mapped(craft, new_root).map(|(c, _)| c)
}

/// [`reroot`], and where each old index went.
fn reroot_mapped(craft: &CraftDef, new_root: usize) -> Result<(CraftDef, Vec<usize>), String> {
    let n = craft.parts.len();
    let not_a_tree = || format!("{} is not one tree", craft_title(craft));
    if new_root >= n {
        return Err(not_a_tree());
    }
    let mut parent: Vec<Option<usize>> = craft.parts.iter().map(|p| p.parent.filter(|&q| q < n)).collect();
    let mut attachment: Vec<Option<pb::Attachment>> = craft.parts.iter().map(|p| p.placement.attachment.clone()).collect();
    // The path up to the old root; a loop (no craft has one) ends it.
    let mut path = vec![new_root];
    while let Some(up) = parent[*path.last().unwrap_or(&new_root)] {
        if path.len() > n || path.contains(&up) {
            break;
        }
        path.push(up);
    }
    let old_attachment = attachment.clone();
    parent[new_root] = None;
    attachment[new_root] = None;
    for pair in path.windows(2) {
        let (child, up) = (pair[0], pair[1]);
        parent[up] = Some(child);
        attachment[up] = old_attachment[child].as_ref().map(|a| pb::Attachment {
            parent_node_index: a.child_node_index,
            child_node_index: a.parent_node_index,
            ..a.clone()
        });
    }
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, p) in parent.iter().enumerate() {
        if let Some(p) = p {
            kids[*p].push(i);
        }
    }
    // Parents first, otherwise in the old order.
    let mut order = Vec::with_capacity(n);
    let mut ready = BTreeSet::from([new_root]);
    let mut seen = vec![false; n];
    while let Some(i) = ready.pop_first() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        order.push(i);
        ready.extend(kids[i].iter().copied().filter(|&c| !seen[c]));
    }
    // A part the new root does not reach is not one tree with it.
    if order.len() != n {
        return Err(not_a_tree());
    }
    let mut map = vec![0; n];
    for (new, &old) in order.iter().enumerate() {
        map[old] = new;
    }
    let parts = order
        .iter()
        .map(|&old| {
            let mut p = craft.parts[old].clone();
            p.parent = parent[old].map(|q| map[q]);
            p.placement.attachment = attachment[old].clone();
            p
        })
        .collect();
    Ok((CraftDef { parts, ..craft.clone() }, map))
}

/// The craft without part `leaf`, which has no children.
fn remove_leaf(craft: &CraftDef, leaf: usize) -> CraftDef {
    let parts = craft
        .parts
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != leaf)
        .map(|(_, p)| {
            let mut p = p.clone();
            p.parent = p.parent.map(|q| if q > leaf { q - 1 } else { q });
            p
        })
        .collect();
    CraftDef { parts, ..craft.clone() }
}

/// A payload craft without its adapter, and the part it was mounted by.
/// Re-rooted at the mounting part when the adapter was the root.
pub fn strip_adapter(catalog: &Catalog, craft: &CraftDef) -> Result<(CraftDef, Mount), String> {
    strip(catalog, craft).map(|(c, m, _)| (c, m))
}

/// [`strip_adapter`], and whether it re-rooted the craft.
fn strip(catalog: &Catalog, craft: &CraftDef) -> Result<(CraftDef, Mount, bool), String> {
    check_tree(craft)?;
    let title = craft_title(craft);
    if !slots(catalog, craft).is_empty() {
        return Err(format!("{title} has payload slots of its own"));
    }
    let adapters: Vec<usize> = (0..craft.parts.len()).filter(|&i| catalog.part(&craft.parts[i].part).is_some_and(|d| is_adapter(d))).collect();
    let adapter = match adapters.as_slice() {
        [] => return Err(format!("{title} has no payload adapter")),
        [a] => *a,
        [_, _] => return Err(format!("{title} has two payload adapters")),
        many => return Err(format!("{title} has {} payload adapters", many.len())),
    };
    let a = &craft.parts[adapter];
    let below = children(craft, adapter);
    let (mount, node, reroot) = match (a.parent, below.as_slice()) {
        (None, []) => return Err(format!("{title}'s payload adapter is attached to nothing")),
        (Some(p), []) => (p, a.placement.attachment.as_ref().map_or(-1, |at| at.parent_node_index), false),
        (None, [c]) => (*c, craft.parts[*c].placement.attachment.as_ref().map_or(-1, |at| at.child_node_index), true),
        _ => return Err(format!("{title}'s payload adapter is attached to more than one part")),
    };
    let mount_title = part_title(catalog, &craft.parts[mount].part);
    let nodes = catalog.part(&craft.parts[mount].part).map_or(0, |d| d.attach_nodes.len());
    if node < 0 || node as usize >= nodes {
        return Err(format!("{title}'s payload adapter is not on an attach node of its {mount_title}"));
    }
    let (rooted, map) = if reroot { reroot_mapped(craft, mount)? } else { (craft.clone(), (0..craft.parts.len()).collect()) };
    let (new_adapter, new_mount) = (map[adapter], map[mount]);
    let stripped = remove_leaf(&rooted, new_adapter);
    let part = if new_mount > new_adapter { new_mount - 1 } else { new_mount };
    Ok((stripped, Mount { part, node }, reroot))
}

/// The title of the first part of the craft that is a stand-in (a Payload
/// part or a Payload Adapter): none may go up.
pub fn stand_in(catalog: &Catalog, craft: &CraftDef) -> Option<String> {
    craft.parts.iter().find(|p| kind(catalog, p).is_some()).map(|p| part_title(catalog, &p.part))
}

/// A payload craft launched on its own: without its adapter.
pub fn solo(catalog: &Catalog, craft: &CraftDef) -> Result<CraftDef, String> {
    let (mut c, _, rerooted) = strip(catalog, craft)?;
    if rerooted {
        c.root_height = root_height(catalog, &c);
    }
    Ok(c)
}

/// The root's height above the craft's lowest node
/// ([`crate::crafts::root_height_from_nodes`]), measured in the root's
/// axes: a re-rooted craft's root is not at the frame's origin.
fn root_height(catalog: &Catalog, craft: &CraftDef) -> f64 {
    let Some(root) = craft.parts.first() else { return 0.0 };
    let (root_pos, root_rot) = (position(root), rotation(root));
    let inverse = quat_conj(root_rot);
    let parts: Vec<CraftPart> = craft
        .parts
        .iter()
        .map(|p| {
            let mut p = p.clone();
            let (pos, rot) = (quat_rotate(inverse, sub(position(&p), root_pos)), quat_unit(quat_mul(inverse, rotation(&p))));
            p.placement.org_pos = Some(vec3(pos));
            p.placement.org_rot = Some(quat(rot));
            p
        })
        .collect();
    crate::crafts::root_height_from_nodes(catalog, &parts)
}

/// The launcher with `payloads[i]` in its slot `i`, as one craft named
/// `title`. Each payload is a payload craft as saved.
pub fn compose(catalog: &Catalog, launcher: &CraftDef, payloads: &[CraftDef], title: &str) -> Result<CraftDef, String> {
    check_tree(launcher)?;
    let launcher_title = craft_title(launcher);
    let slot_list = slots(catalog, launcher);
    if payloads.len() != slot_list.len() {
        return Err(format!("{launcher_title} has {} payload slots, and {} payloads were given", slot_list.len(), payloads.len()));
    }
    let mut stripped = Vec::with_capacity(payloads.len());
    for p in payloads {
        stripped.push(mountable(catalog, p)?);
    }

    // A launcher built from a Payload part is re-rooted at its neighbour.
    let root_is_slot = slot_list.first() == Some(&0);
    let (base, map) = if root_is_slot {
        let Some(&next) = children(launcher, 0).first() else {
            return Err(format!("{launcher_title}'s {} is attached to nothing", part_title(catalog, &launcher.parts[0].part)));
        };
        reroot_mapped(launcher, next)?
    } else {
        (launcher.clone(), (0..launcher.parts.len()).collect())
    };
    let mut slot_parts = Vec::with_capacity(slot_list.len());
    for (i, &s) in slot_list.iter().enumerate() {
        let name = part_title(catalog, &launcher.parts[s].part);
        let at = map[s];
        if base.parts[at].parent.is_none() || !children(&base, at).is_empty() {
            return Err(format!("{launcher_title}'s {name} {} must be attached to exactly one part", i + 1));
        }
        slot_parts.push(at);
    }

    // The launcher's parts, without its Payload parts.
    let mut out_index = vec![None; base.parts.len()];
    let mut parts: Vec<CraftPart> = Vec::new();
    for (i, p) in base.parts.iter().enumerate() {
        if slot_parts.contains(&i) {
            continue;
        }
        out_index[i] = Some(parts.len());
        parts.push(p.clone());
    }
    for p in &mut parts {
        p.parent = p.parent.and_then(|q| out_index[q]);
    }

    // Stages: the payloads' above the launcher's, level by level; feed
    // marks (counted from the last stage, never-discarded left alone)
    // keep their stages.
    let depth = |c: &CraftDef| c.parts.iter().filter_map(|p| p.stage).max().map_or(0, |s| s + 1);
    let launcher_depth = depth(&base);
    let deepest = stripped.iter().map(|(c, _)| depth(c)).max().unwrap_or(0);
    let shift = |feeds: &mut Vec<i32>, by: usize| {
        for k in feeds.iter_mut() {
            if *k >= 0 {
                *k = k.saturating_add(by as i32);
            }
        }
    };
    for p in &mut parts {
        shift(&mut p.feeds, deepest);
    }

    for (index, (slot, (payload, node))) in slot_parts.iter().zip(&stripped).enumerate() {
        let stand_in = &base.parts[*slot];
        let Some(neighbour) = stand_in.parent.and_then(|q| out_index[q]) else {
            return Err(format!("{launcher_title} is not one tree"));
        };
        // 1. The payload's frame in the Payload part's ([`mating`]), and
        //    so in the launcher's: through the Payload part's pose.
        let (q, o) = mating(catalog, payload, *node)?;
        let rot_s = rotation(stand_in);
        let r = quat_unit(quat_mul(rot_s, q));
        let t = add(position(stand_in), quat_rotate(rot_s, o));
        let offset = parts.len();
        let own_depth = depth(payload);
        for (j, p) in payload.parts.iter().enumerate() {
            let mut p = p.clone();
            // 2. Every part moved into the launcher's frame.
            p.placement.org_pos = Some(vec3(add(quat_rotate(r, position(&p)), t)));
            p.placement.org_rot = Some(quat(quat_unit(quat_mul(r, rotation(&p)))));
            if j == 0 {
                p.parent = Some(neighbour);
                p.placement.attachment = stand_in.placement.attachment.as_ref().map(|a| {
                    if a.parent_node_index >= 0 {
                        pb::Attachment { parent_node_index: a.parent_node_index, child_node_index: *node, ..Default::default() }
                    } else {
                        // On the neighbour's surface, where the Payload part was.
                        a.clone()
                    }
                });
            } else {
                p.parent = p.parent.map(|q| q + offset);
            }
            p.stage = p.stage.map(|s| s + launcher_depth);
            // Its part of the payload craft in slot `index`.
            p.source = (index as u32 + 1, p.source.1);
            shift(&mut p.feeds, deepest - own_depth);
            // 3. After the launcher's parts.
            parts.push(p);
        }
    }

    // The root's height: the launcher's (what KSP measured, engine bells
    // and all), moved to the composed root if that changed, or what the
    // nodes give where a payload reaches lower.
    let launcher_height = match (launcher.parts.first(), base.parts.first()) {
        (Some(old), Some(new)) if root_is_slot => {
            let up = quat_rotate(rotation(old), [0.0, 1.0, 0.0]);
            launcher.root_height + dot(up, sub(position(new), position(old)))
        }
        _ => launcher.root_height,
    };
    let mut composed = CraftDef { name: title.to_string(), title: title.to_string(), parts, root_height: 0.0 };
    composed.root_height = launcher_height.max(root_height(catalog, &composed));
    Ok(composed)
}

/// A payload craft as it is mated: without its adapter, re-rooted at its
/// mounting part, and the index of the mounting part's node that held the
/// adapter.
fn mountable(catalog: &Catalog, payload: &CraftDef) -> Result<(CraftDef, i32), String> {
    let (craft, mount) = strip_adapter(catalog, payload)?;
    let (craft, _) = reroot_mapped(&craft, mount.part)?;
    Ok((craft, mount.node))
}

/// Where a [`mountable`] payload goes in its Payload part's axes: the turn
/// `q` and offset `o` taking a point `x` of the payload's frame to
/// `q·x + o`. The mounting node is put on the Payload part's node, at its
/// origin, facing the way that node faces; the roll is the Payload part's.
/// The one rule for where a payload is, for [`compose`] and
/// [`check_slots`].
fn mating(catalog: &Catalog, payload: &CraftDef, node: i32) -> Result<(Quat, Vec3), String> {
    let Some(mount) = payload.parts.first() else { return Ok((IDENTITY, [0.0; 3])) };
    let Some(m) = catalog.part(&mount.part).and_then(|d| usize::try_from(node).ok().and_then(|i| d.attach_nodes.get(i))) else {
        return Err(format!("{} is not mounted by an attach node", craft_title(payload)));
    };
    // The mount node's direction in the payload's frame, and the turn that
    // points it the way the Payload part's node points.
    let (pos_m, rot_m) = (position(mount), rotation(mount));
    let q = shortest_arc(normalised(quat_rotate(rot_m, m.orientation)), PAYLOAD_NODE_DIRECTION);
    let o = quat_rotate(q, add(pos_m, quat_rotate(rot_m, m.position)));
    Ok((q, [-o[0], -o[1], -o[2]]))
}

/// How a payload craft meets the contract of the slot it is chosen for
/// (design §5). Never a refusal: what the Launch dialog shows beside the
/// slot.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotCheck {
    /// The payload's launch mass, kg, without its adapter.
    pub mass_kg: f64,
    /// The Payload part's `mass_kg`. Over mass is `mass_kg > rating_kg`.
    pub rating_kg: f64,
    /// Each payload part whose bounding box sticks out of the Payload's
    /// solid, by title, and by how far its farthest corner lies outside,
    /// m; the mounting part first, then the rest of the payload, parents
    /// first.
    pub outside: Vec<(String, f64)>,
    /// The adapter's diameter and the size of the node the Payload part
    /// was attached by, where they are not the same size.
    pub interface: Option<(f64, i32)>,
    /// The stock diameter of the size of the node the Payload part is on,
    /// m; `None` where it is on no node (surface-attached).
    pub node_diameter: Option<f64>,
}

/// A box corner closer to the solid than this is not outside it, m: the
/// placements are single precision.
const OUTSIDE_TOLERANCE: f64 = 1e-4;

/// The contract checks of each of the launcher's slots, `payloads[i]` in
/// slot `i`. `Err` where [`compose`] would refuse the payloads: their
/// number, or a craft that is not a payload craft.
pub fn check_slots(catalog: &Catalog, launcher: &CraftDef, payloads: &[CraftDef]) -> Result<Vec<SlotCheck>, String> {
    check_tree(launcher)?;
    let slot_list = slots(catalog, launcher);
    if payloads.len() != slot_list.len() {
        return Err(format!("{} has {} payload slots, and {} payloads were given", craft_title(launcher), slot_list.len(), payloads.len()));
    }
    slot_list.iter().enumerate().zip(payloads).map(|((i, &s), p)| check_slot(catalog, launcher, i, s, p)).collect()
}

/// [`check_slots`] for the one slot `index` alone, `payload` in it: what
/// the Launch dialog shows while other slots are still empty.
pub fn check_slot_at(catalog: &Catalog, launcher: &CraftDef, index: usize, payload: &CraftDef) -> Result<SlotCheck, String> {
    check_tree(launcher)?;
    let Some(&slot) = slots(catalog, launcher).get(index) else {
        return Err(format!("{} has no payload slot {}", craft_title(launcher), index + 1));
    };
    check_slot(catalog, launcher, index, slot, payload)
}

fn check_slot(catalog: &Catalog, launcher: &CraftDef, index: usize, slot: usize, payload: &CraftDef) -> Result<SlotCheck, String> {
    let stand_in = &launcher.parts[slot];
    let def = catalog.part(&stand_in.part);
    let name = part_title(catalog, &stand_in.part);
    let Some(Shape::Payload(dims)) = def.as_deref().and_then(|d| d.shape.as_ref()).map(|s| shape::resolve(s, &stand_in.shape)) else {
        return Err(format!("{}'s {name} {} has no dimensions", craft_title(launcher), index + 1));
    };
    // The part it is attached by: its parent, or its one child where it
    // is the root.
    let neighbour = match (stand_in.parent, children(launcher, slot).as_slice()) {
        (Some(p), []) => stand_in.placement.attachment.as_ref().map(|a| (p, a.parent_node_index)),
        (None, [c]) => launcher.parts[*c].placement.attachment.as_ref().map(|a| (*c, a.child_node_index)),
        _ => return Err(format!("{}'s {name} {} must be attached to exactly one part", craft_title(launcher), index + 1)),
    };
    // A surface attachment is by no node of the neighbour's.
    let node_size = neighbour.and_then(|(n, node)| {
        let d = catalog.part(&launcher.parts[n].part)?;
        usize::try_from(node).ok().and_then(|i| d.attach_nodes.get(i)).map(|a| a.size)
    });
    let adapter = payload.parts.iter().find_map(|p| match catalog.part(&p.part)?.shape.as_ref().map(|s| shape::resolve(s, &p.shape)) {
        Some(Shape::Adapter { diameter }) => Some(diameter),
        _ => None,
    });
    let interface = match (adapter, node_size) {
        (Some(d), Some(size)) if shape::node_size(d) != size => Some((d, size)),
        _ => None,
    };

    let (craft, node) = mountable(catalog, payload)?;
    let (q, o) = mating(catalog, &craft, node)?;
    let mut outside = Vec::new();
    for p in &craft.parts {
        let Some((min, max)) = catalog.part(&p.part).and_then(|d| d.bounds) else { continue };
        let (pos, rot) = (position(p), rotation(p));
        let mut worst = 0.0f64;
        for corner in 0..8 {
            let c = [
                if corner & 1 == 0 { min[0] } else { max[0] },
                if corner & 2 == 0 { min[1] } else { max[1] },
                if corner & 4 == 0 { min[2] } else { max[2] },
            ];
            let at = add(quat_rotate(q, add(pos, quat_rotate(rot, c))), o);
            worst = worst.max(shape::excess(&dims, at));
        }
        if worst > OUTSIDE_TOLERANCE {
            outside.push((part_title(catalog, &p.part), worst));
        }
    }
    Ok(SlotCheck {
        mass_kg: crate::craft::launch_mass(catalog, &craft),
        rating_kg: dims.mass,
        outside,
        interface,
        node_diameter: node_size.map(shape::node_diameter),
    })
}

/// The shortest turn taking unit `a` to unit `b`; half a turn about an
/// axis across `a` when they are opposite.
fn shortest_arc(a: Vec3, b: Vec3) -> Quat {
    let d = dot(a, b);
    if d < -1.0 + 1e-9 {
        let across = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
        let axis = normalised(cross(a, across));
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let c = cross(a, b);
    quat_unit([c[0], c[1], c[2], 1.0 + d])
}

fn position(p: &CraftPart) -> Vec3 {
    p.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64])
}

fn rotation(p: &CraftPart) -> Quat {
    p.placement.org_rot.as_ref().map_or(IDENTITY, |q| quat_unit([q.x as f64, q.y as f64, q.z as f64, q.w as f64]))
}

fn vec3(v: Vec3) -> pb::Vec3 {
    pb::Vec3 { x: v[0] as f32, y: v[1] as f32, z: v[2] as f32 }
}

fn quat(q: Quat) -> pb::Quat {
    pb::Quat { x: q[0] as f32, y: q[1] as f32, z: q[2] as f32, w: q[3] as f32 }
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `v` made unit; a vector of no length (or not a number) is taken as the
/// Payload's node direction, so that it turns nothing.
fn normalised(v: Vec3) -> Vec3 {
    let n = dot(v, v).sqrt();
    if n > 1e-12 && n.is_finite() {
        [v[0] / n, v[1] / n, v[2] / n]
    } else {
        PAYLOAD_NODE_DIRECTION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(q: Quat, v: Vec3) -> Vec3 {
        quat_rotate(q, v)
    }

    #[test]
    fn the_shortest_arc_takes_a_to_b() {
        for a in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], normalised([1.0, 2.0, -3.0]), [-1.0, 0.0, 0.0]] {
            let b = PAYLOAD_NODE_DIRECTION;
            let got = turn(shortest_arc(a, b), a);
            assert!(dot(got, b) > 1.0 - 1e-9, "{a:?} -> {got:?}");
        }
    }
}
