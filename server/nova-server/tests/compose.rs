//! Composition: a launcher and the payload crafts chosen for its Payload
//! parts made into one craft
//! (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §4).

mod common;

use common::{node_to_proto, payload_catalog};
use nova_proto::control as cp;
use nova_proto::save as pb;
use nova_server::catalog::{AttachNode, Catalog, CraftDef, CraftPart, NodeKind, Placement};
use nova_server::compose;
use nova_server::world::{Kinematics, Situation, World, NEVER_DISCARDED};

const PAYLOAD: &str = "NovaPayload";
const ADAPTER: &str = "NovaPayloadAdapter";

/// Half-heights of the fixture parts used here, m: each gets a `top` and a
/// `bottom` node that far above and below its origin, as KSP would report.
const HALF: [(&str, f64); 5] = [("probeCore", 0.2), ("boosterTank", 1.5), ("boosterEngine", 0.6), ("decoupler", 0.1), ("vacEngine", 0.4)];

/// The payload catalogue with KSP's report of attach nodes for the
/// fixture parts used here (the fixture's configs carry none).
fn catalog() -> Catalog {
    let mut c = payload_catalog();
    let node = |id: &str, y: f64, dir: f64| AttachNode {
        id: id.to_string(),
        kind: NodeKind::Stack,
        position: [0.0, y, 0.0],
        orientation: [0.0, dir, 0.0],
        size: 1,
    };
    let mut loaded: Vec<cp::LoadedPart> = HALF
        .iter()
        .map(|(name, h)| cp::LoadedPart {
            name: name.to_string(),
            attach_nodes: vec![node_to_proto(&node("top", *h, 1.0)), node_to_proto(&node("bottom", -*h, -1.0))],
            surface_node: Some(node_to_proto(&node("srfAttach", 0.0, -1.0))),
            variants: vec![],
        })
        .collect();
    for name in [PAYLOAD, ADAPTER] {
        // Their nodes are their shapes': what KSP says does not count.
        loaded.push(cp::LoadedPart { name: name.to_string(), attach_nodes: vec![], surface_node: None, variants: vec![] });
    }
    c.accept_report(&loaded, &[], &Default::default()).expect("the report is accepted");
    c
}

type Quat = [f64; 4];
const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

fn quat_about(axis: [f64; 3], degrees: f64) -> Quat {
    let h = degrees.to_radians() / 2.0;
    [axis[0] * h.sin(), axis[1] * h.sin(), axis[2] * h.sin(), h.cos()]
}

fn mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn rotate(q: Quat, v: [f64; 3]) -> [f64; 3] {
    let r = mul(mul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [r[0], r[1], r[2]]
}

fn pos(p: &CraftPart) -> [f64; 3] {
    p.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64])
}

fn rot(p: &CraftPart) -> Quat {
    p.placement.org_rot.as_ref().map_or(IDENTITY, |q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64])
}

/// A craft built by hand, part by part: each `(part, parent, parent node,
/// own node, rotation)`, placed so that its node meets its parent's.
struct Builder<'a> {
    catalog: &'a Catalog,
    craft: CraftDef,
}

impl<'a> Builder<'a> {
    fn new(catalog: &'a Catalog, title: &str, root: &str, rotation: Quat) -> Self {
        let mut b = Builder { catalog, craft: CraftDef { name: title.to_string(), title: title.to_string(), parts: vec![], root_height: 0.0 } };
        b.craft.parts.push(part(root, None, [0.0; 3], rotation, None));
        b
    }

    fn add(&mut self, name: &str, parent: usize, parent_node: &str, own_node: &str, rotation: Quat) -> usize {
        let pdef = self.catalog.part(&self.craft.parts[parent].part).unwrap();
        let cdef = self.catalog.part(name).unwrap();
        let (pi, pn) = pdef.node(parent_node).unwrap();
        let (ci, cn) = cdef.node(own_node).unwrap();
        let pp = &self.craft.parts[parent];
        let at = add(pos(pp), rotate(rot(pp), pn.position));
        let position = sub(at, rotate(rotation, cn.position));
        let attachment = pb::Attachment { parent_node_index: pi as i32, child_node_index: ci as i32, ..Default::default() };
        self.craft.parts.push(part(name, Some(parent), position, rotation, Some(attachment)));
        self.craft.parts.len() - 1
    }

    fn done(mut self) -> CraftDef {
        self.craft.root_height = nova_server::crafts::root_height_from_nodes(self.catalog, &self.craft.parts);
        self.craft
    }
}

fn part(name: &str, parent: Option<usize>, p: [f64; 3], q: Quat, attachment: Option<pb::Attachment>) -> CraftPart {
    CraftPart {
        part: name.to_string(),
        parent,
        stage: None,
        feeds: vec![],
        placement: Placement {
            org_pos: Some(pb::Vec3 { x: p[0] as f32, y: p[1] as f32, z: p[2] as f32 }),
            org_rot: Some(pb::Quat { x: q[0] as f32, y: q[1] as f32, z: q[2] as f32, w: q[3] as f32 }),
            attachment,
        },
        tanks: None,
        antenna_relay: false,
        shape: Default::default(),
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Where a part's node is, in the craft's frame.
fn node_at(catalog: &Catalog, p: &CraftPart, node: &str) -> [f64; 3] {
    let (_, n) = catalog.part(&p.part).unwrap().node(node).unwrap();
    add(pos(p), rotate(rot(p), n.position))
}

fn index_of(craft: &CraftDef, name: &str) -> usize {
    craft.parts.iter().position(|p| p.part == name).unwrap_or_else(|| panic!("no {name} in {:?}", craft.parts.iter().map(|p| &p.part).collect::<Vec<_>>()))
}

/// A launcher: a tank, a decoupler on its top, the Payload on the
/// decoupler's top. `roll` turns the Payload about its axis.
fn launcher(c: &Catalog, roll: f64) -> CraftDef {
    let mut b = Builder::new(c, "Lifter", "boosterTank", IDENTITY);
    let dec = b.add("decoupler", 0, "top", "bottom", IDENTITY);
    b.add(PAYLOAD, dec, "top", "bottom", quat_about([0.0, 1.0, 0.0], roll));
    b.done()
}

/// A payload: probe, tank, engine, adapter under the engine; stacked top first.
fn payload(c: &Catalog) -> CraftDef {
    nova_server::crafts::stack(c, "Probe", "Probe", &[("probeCore", None), ("boosterTank", None), ("boosterEngine", None), (ADAPTER, None)]).unwrap()
}

/// What every composed single-payload craft must show.
fn check_mated(c: &Catalog, craft: &CraftDef) {
    assert!(craft.parts.iter().all(|p| p.part != PAYLOAD && p.part != ADAPTER), "no stand-in or adapter is left");
    assert!(craft.parts[0].parent.is_none());
    for (i, p) in craft.parts.iter().enumerate().skip(1) {
        assert!(p.parent.is_some_and(|parent| parent < i), "parents first");
    }
    let engine = index_of(craft, "boosterEngine");
    let decoupler = index_of(craft, "decoupler");
    let probe = index_of(craft, "probeCore");
    assert_eq!(craft.parts[engine].parent, Some(decoupler), "the engine hangs on the decoupler");
    let gap = dist(node_at(c, &craft.parts[engine], "bottom"), node_at(c, &craft.parts[decoupler], "top"));
    assert!(gap < 1e-4, "the engine's bottom node meets the decoupler's top node (off by {gap} m)");
    assert!(pos(&craft.parts[probe])[1] > pos(&craft.parts[engine])[1], "the probe is above the engine");
    let a = craft.parts[engine].placement.attachment.as_ref().unwrap();
    let dec_def = c.part("decoupler").unwrap();
    assert_eq!(a.parent_node_index, dec_def.node("top").unwrap().0 as i32);
    assert_eq!(a.child_node_index, c.part("boosterEngine").unwrap().node("bottom").unwrap().0 as i32);
}

#[test]
fn the_payload_sits_where_its_stand_in_sat() {
    let c = catalog();
    let craft = compose::compose(&c, &launcher(&c, 0.0), &[payload(&c)], "Mission").unwrap();
    check_mated(&c, &craft);
    assert_eq!(craft.title, "Mission");
    assert_eq!(craft.parts.len(), 2 + 3);
}

#[test]
fn roll_is_kept_relative_to_the_stand_in() {
    let c = catalog();
    let straight = compose::compose(&c, &launcher(&c, 0.0), &[payload(&c)], "Mission").unwrap();
    let rolled = compose::compose(&c, &launcher(&c, 90.0), &[payload(&c)], "Mission").unwrap();
    check_mated(&c, &rolled);
    let turn = quat_about([0.0, 1.0, 0.0], 90.0);
    for name in ["probeCore", "boosterEngine"] {
        let (a, b) = (&straight.parts[index_of(&straight, name)], &rolled.parts[index_of(&rolled, name)]);
        let want = mul(turn, rot(a));
        let got = rot(b);
        let dot = (0..4).map(|i| want[i] * got[i]).sum::<f64>().abs();
        assert!((dot - 1.0).abs() < 1e-5, "{name} is turned 90° about Y: {got:?} against {want:?}");
    }
}

#[test]
fn a_launcher_built_from_its_payload_composes() {
    let c = catalog();
    // Built top first from the Payload: Payload, decoupler on its bottom, tank.
    let mut b = Builder::new(&c, "Lifter", PAYLOAD, IDENTITY);
    let dec = b.add("decoupler", 0, "bottom", "top", IDENTITY);
    b.add("boosterTank", dec, "bottom", "top", IDENTITY);
    let launcher = b.done();
    let craft = compose::compose(&c, &launcher, &[payload(&c)], "Mission").unwrap();
    check_mated(&c, &craft);
    assert_eq!(craft.parts[0].part, "decoupler", "re-rooted at the Payload's neighbour");
}

#[test]
fn a_payload_rooted_at_its_adapter_mounts_by_its_child() {
    let c = catalog();
    let mut b = Builder::new(&c, "Probe", ADAPTER, IDENTITY);
    let engine = b.add("boosterEngine", 0, "top", "bottom", IDENTITY);
    let tank = b.add("boosterTank", engine, "top", "bottom", IDENTITY);
    b.add("probeCore", tank, "top", "bottom", IDENTITY);
    let payload = b.done();
    let (stripped, mount) = compose::strip_adapter(&c, &payload).unwrap();
    assert_eq!(stripped.parts[mount.part].part, "boosterEngine");
    assert_eq!(mount.part, 0, "the mounting part is the root");
    let craft = compose::compose(&c, &launcher(&c, 0.0), &[payload], "Mission").unwrap();
    check_mated(&c, &craft);
}

/// A payload of `stages` stages: under the probe, a tank and an engine
/// per stage, a decoupler between them; stage 0 the lowest engine.
fn staged_payload(c: &Catalog, title: &str, stages: usize) -> CraftDef {
    let mut chain: Vec<(&str, Option<usize>)> = vec![("probeCore", None)];
    for level in (0..stages).rev() {
        chain.push(("boosterTank", None));
        chain.push(("boosterEngine", Some(level)));
        if level > 0 {
            chain.push(("decoupler", Some(level)));
        }
    }
    chain.push((ADAPTER, None));
    nova_server::crafts::stack(c, title, title, &chain).unwrap()
}

#[test]
fn payload_stages_fire_after_the_launchers() {
    let c = catalog();
    // Launcher: engine (stage 0), tank, decoupler (stage 1), Payload.
    let mut b = Builder::new(&c, "Lifter", "boosterTank", IDENTITY);
    let eng = b.add("boosterEngine", 0, "bottom", "top", IDENTITY);
    let dec = b.add("decoupler", 0, "top", "bottom", IDENTITY);
    b.add(PAYLOAD, dec, "top", "bottom", IDENTITY);
    let mut launcher = b.done();
    launcher.parts[eng].stage = Some(0);
    launcher.parts[dec].stage = Some(1);
    let payload = staged_payload(&c, "Probe", 2);
    let craft = compose::compose(&c, &launcher, &[payload.clone()], "Mission").unwrap();
    assert_eq!(craft.parts[eng].stage, Some(0));
    assert_eq!(craft.parts[dec].stage, Some(1));
    // The payload's parts follow the launcher's, each stage moved past
    // the launcher's two.
    assert_eq!(craft.parts.len(), 3 + payload.parts.len() - 1);
    assert_eq!(stages_by_part(&craft.parts[3..]), stages_by_part_shifted(&payload, 2));
    // Its lower engine, on the launcher's decoupler, fires first of its own.
    let lower = craft.parts.iter().find(|p| p.part == "boosterEngine" && p.parent == Some(dec)).unwrap();
    assert_eq!(lower.stage, Some(2));
    assert_eq!(craft.parts.iter().filter_map(|p| p.stage).max(), Some(3));
}

/// Each part's name and stage, sorted.
fn stages_by_part(parts: &[CraftPart]) -> Vec<(String, Option<usize>)> {
    let mut v: Vec<(String, Option<usize>)> = parts.iter().map(|p| (p.part.clone(), p.stage)).collect();
    v.sort();
    v
}

/// The same for a payload file, without its adapter, stages moved by `by`.
fn stages_by_part_shifted(craft: &CraftDef, by: usize) -> Vec<(String, Option<usize>)> {
    let mut v: Vec<(String, Option<usize>)> = craft.parts.iter().filter(|p| p.part != ADAPTER).map(|p| (p.part.clone(), p.stage.map(|s| s + by))).collect();
    v.sort();
    v
}

#[test]
fn payloads_of_different_depths_merge_level_by_level() {
    let c = catalog();
    // A tank with a decoupler and a Payload on each end; the lower pair
    // turned over. Both decouplers fire in the launcher's one stage, and
    // the tank is marked as feeding it.
    let flip = quat_about([1.0, 0.0, 0.0], 180.0);
    let mut b = Builder::new(&c, "Lifter", "boosterTank", IDENTITY);
    let up = b.add("decoupler", 0, "top", "bottom", IDENTITY);
    b.add(PAYLOAD, up, "top", "bottom", IDENTITY);
    let down = b.add("decoupler", 0, "bottom", "bottom", flip);
    b.add(PAYLOAD, down, "top", "bottom", flip);
    let mut launcher = b.done();
    launcher.parts[up].stage = Some(0);
    launcher.parts[down].stage = Some(0);
    launcher.parts[0].feeds = vec![0, NEVER_DISCARDED];
    assert_eq!(compose::slots(&c, &launcher), vec![2, 4]);

    let a = staged_payload(&c, "Deep", 2);
    let mut bb = staged_payload(&c, "Shallow", 1);
    let b_tank = index_of(&bb, "boosterTank");
    bb.parts[b_tank].feeds = vec![0];
    let craft = compose::compose(&c, &launcher, &[a.clone(), bb.clone()], "Mission").unwrap();

    // Launcher parts first (tank, two decouplers), then A's, then B's.
    let a_len = a.parts.len() - 1;
    let a_parts = &craft.parts[3..3 + a_len];
    let b_parts = &craft.parts[3 + a_len..];
    assert_eq!(stages_by_part(a_parts), stages_by_part_shifted(&a, 1), "A's stages are 1 and 2");
    let b_engine = b_parts.iter().find(|p| p.part == "boosterEngine").unwrap();
    assert_eq!(b_engine.stage, Some(1), "B's one stage fires with A's first");
    let b_tank = b_parts.iter().find(|p| p.part == "boosterTank").unwrap();
    assert_eq!(b_tank.feeds, vec![1], "B's tank still feeds B's engine's stage");
    assert_eq!(craft.parts[0].feeds, vec![2, NEVER_DISCARDED], "the launcher's mark moves past the payloads'");
    // Both payloads hang on their decouplers.
    let engines: Vec<&CraftPart> = craft.parts.iter().filter(|p| p.part == "boosterEngine").collect();
    assert!(engines.iter().any(|p| p.parent == Some(up)));
    // The lower decoupler is the launcher's third part once its Payload is gone.
    assert_eq!(craft.parts[2].part, "decoupler");
    assert!(engines.iter().any(|p| p.parent == Some(2)));
    for (i, p) in craft.parts.iter().enumerate().skip(1) {
        assert!(p.parent.is_some_and(|parent| parent < i));
    }
    // The root stands high enough for the lower payload, which reaches
    // below the launcher's own nodes: every node above the ground.
    assert!(craft.root_height > launcher.root_height, "{} against the launcher's {}", craft.root_height, launcher.root_height);
    assert_eq!((pos(&craft.parts[0]), rot(&craft.parts[0])), ([0.0; 3], IDENTITY), "the root is the frame here");
    for p in &craft.parts {
        for n in &c.part(&p.part).unwrap().attach_nodes {
            let y = node_at(&c, p, &n.id)[1];
            assert!(y > -craft.root_height, "{}'s {} node at {y} m is under the ground ({} m below the root)", p.part, n.id, craft.root_height);
        }
    }
}

#[test]
fn a_craft_that_is_not_one_tree_is_refused() {
    let c = catalog();
    // A part left dangling: its parent is not in the craft.
    let mut dangling = payload(&c);
    dangling.parts[1].parent = Some(99);
    let err = compose::strip_adapter(&c, &dangling).unwrap_err();
    assert!(err.contains("Probe") && err.contains("not one tree"), "{err}");
    assert!(compose::compose(&c, &launcher(&c, 0.0), &[dangling], "Mission").is_err());
    // A second root: not reached from any root.
    let mut lifter = launcher(&c, 0.0);
    let mut stray = lifter.parts[1].clone();
    stray.parent = None;
    lifter.parts.push(stray);
    let err = compose::compose(&c, &lifter, &[payload(&c)], "Mission").unwrap_err();
    assert!(err.contains("Lifter") && err.contains("not one tree"), "{err}");
    let err = compose::reroot(&lifter, 1).unwrap_err();
    assert!(err.contains("not one tree"), "{err}");
    assert!(compose::reroot(&lifter, 99).is_err());
}

#[test]
fn a_craft_with_two_adapters_is_not_a_payload() {
    let c = catalog();
    let craft = nova_server::crafts::stack(&c, "Twin", "Twin Probe", &[("boosterEngine", None), (ADAPTER, None)]).unwrap();
    let mut craft = craft;
    let mut second = craft.parts[1].clone();
    second.parent = Some(0);
    craft.parts.push(second);
    let err = compose::strip_adapter(&c, &craft).unwrap_err();
    assert!(err.contains("Twin Probe"), "{err}");
    assert!(err.contains("two payload adapters"), "{err}");
    // And a launcher is not a payload either.
    let err = compose::strip_adapter(&c, &launcher(&c, 0.0)).unwrap_err();
    assert!(err.contains("Lifter"), "{err}");
}

#[test]
fn a_payload_craft_alone_flies_without_its_adapter() {
    let c = catalog();
    for payload in [payload(&c), {
        let mut b = Builder::new(&c, "Probe", ADAPTER, IDENTITY);
        let engine = b.add("boosterEngine", 0, "top", "bottom", IDENTITY);
        b.add("boosterTank", engine, "top", "bottom", IDENTITY);
        b.done()
    }] {
        let solo = compose::solo(&c, &payload).unwrap();
        assert!(solo.parts.iter().all(|p| p.part != ADAPTER));
        assert_eq!(solo.parts.len(), payload.parts.len() - 1);
        assert!(solo.root_height > 0.0);
        let mut world = World::new("solo");
        let kin = Kinematics {
            body: 1,
            position: [700_000.0, 0.0, 0.0],
            velocity: [0.0; 3],
            rotation: IDENTITY,
            angular_velocity: [0.0; 3],
            situation: Situation::Orbiting,
        };
        let v = world.launch_craft(&c, &solo, kin).expect("the craft launches");
        assert_eq!(world.vessels[&v].parts.len(), solo.parts.len());
    }
}

#[test]
fn a_launcher_with_too_few_payloads_is_refused() {
    let c = catalog();
    assert!(compose::compose(&c, &launcher(&c, 0.0), &[], "Mission").is_err());
}
