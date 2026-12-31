//! The crafts the server knows.
//!
//! Fixture crafts, for tests and development: `Launch` and `DevPlace` take
//! one by name. The craft a player builds is a document
//! ([`crate::craft`]); these are what the server can launch with no editor,
//! each offered when the catalogue simulates all of its parts. Both go
//! through [`crate::world::World::launch_craft`].
//!
//! On the fixture parts (`fixtures/GameData`):
//!
//! `two-stage`: a probe core with an RTG on a hydrolox upper stage, over a
//! kerolox booster. Firing order: booster engine; decoupler; upper engine.
//! The cryo tank's own radiator takes its cooler's heat.
//!
//! `two-stage-finned`: `two-stage` with the dart's four fins round its
//! booster's engine, so that it climbs through the air nose first instead
//! of tumbling: what the end-to-end flights launch.
//!
//! `probe`: a probe core alone, running its battery down.
//!
//! `power-sat`: a probe core with a solar panel, a fuel cell, a cryogenic
//! tank for it and a radiator for its heat: the battery cycles with day and
//! night, and the fuel cell carries it through the night.
//!
//! `hot-sat`: a probe core with two RTGs hotter than they can shed by
//! themselves, no radiator, a tank of ammonia and an evaporator for their
//! heat (specs/design/thermal.md THERM-8). Nothing in any stage.
//!
//! `drop-tanks`: a kerolox core with two radial drop tanks marked as
//! feeding the core. Firing order: engine; both decouplers.
//!
//! Each fixture's parts are at rest poses that stack them by their fixture
//! models' sizes (`fixtures/make_models.py`), radial parts on the ±X sides
//! of the stack, so that the server's physics has a shape to fly and the
//! pieces of a staging separate cleanly ([`placed`]).
//!
//! `chute-probe`: a probe core with a parachute on top, the chute in the
//! only stage (aero.md AERO-16). Its parts are at the rest poses their
//! fixture models give them ([`placed`]).
//!
//! `chute-stack`: `chute-probe` with a nose cone on the parachute, so that
//! a chute that breaks off takes a part with it (AERO-17).
//!
//! `dart`: a stable rocket for flying in air (aero.md AERO-14): a nose cone
//! on a monopropellant tank (ballast forward, never drawn on) on a probe
//! core, on a kerolox tank and engine, with four fins at right angles round
//! the engine. Firing order: the engine. The layout of the editor's dart
//! (`tests/common/session.rs`, `build_dart`) without its solar panel, at
//! the rest poses its fixture models give it ([`placed`],
//! [`placed_turned`]).
//!
//! `attitude`: everything attitude control acts with
//! (specs/design/control.md). A wheel probe core over a hydrazine tank
//! with four RCS blocks around it at right angles, a cryogenic tank below,
//! and a gimballed engine mounted a tenth of a metre off the stack's axis,
//! so that its thrust misses the centre of mass. Firing order: the engine.
//! Its parts are at explicit rest poses ([`placed`]).
//!
//! On stock parts (Nova's definitions for them, `data/Parts/Stock`):
//!
//! `slice`: the vertical slice's craft, a single stack. OKTO probe core,
//! Z-200 battery, FL-T100 tank, LV-909, TD-12 decoupler, FL-T400 tank,
//! LV-T45. Firing order: LV-T45; decoupler; LV-909. The LV-T45 burns the
//! FL-T400's default kerosene and oxygen; the LV-909 burns methane, so the
//! craft fills its FL-T100 with methane and oxygen instead
//! ([`slice_upper_tanks`]). Its parts are placed by
//! their attach nodes, as the editor would stack them: the nodes KSP
//! reported, or, with no KSP, the ones extracted from it earlier. Without
//! either the craft is not offered.
//!
//! `attitude-stock`: everything attitude control acts with, on stock parts,
//! for flying it in KSP. OKTO probe core (its wheel), FL-T400 tank, LV-T45
//! (its gimbal), four RV-105 blocks around the tank's upper end at right
//! angles, and a Stratus-V hydrazine tank on the tank's side, between two
//! of them, so that the centre of mass is off the engine's thrust line.
//! Firing order: the engine. The stack is placed by attach nodes as
//! `slice` is; the radial parts as stock's editor puts a part on a
//! surface ([`on_surface`]).
//!
//! `pod-hopper`: the smallest crewed craft that hops: Mk1 command pod,
//! FL-T400, LV-T45, for landing on its engine bell. It has a high
//! thrust-to-weight ratio and no RCS. Firing order: the engine. Stacked by
//! attach nodes as `slice` is.
//!
//! `pod-lander`: `pod-hopper` with four LT-2 landing struts round its
//! tank, their feet below the engine's bell: for landing on its legs
//! (landing-legs.md). Firing order: the engine; the legs are folded.
//!
//! `drop`: a Mk16 parachute on an OKTO probe core, for bringing a probe
//! down through the air in KSP (aero.md AERO-16, AERO-17). Firing order:
//! the chute. Stacked by attach nodes as `slice` is, and rooted at the
//! core. Nova has no design
//! for the Mk16; the KSP harness gives it a stand-in definition
//! (`tools/ksp-harness/fixtures/aero`), and with none the craft is not
//! offered.
//!
//! `mun-rocket`: a Mk1 pod to the Mun's ground and back
//! (docs/superpowers/plans/2026-12-30-mun-mission.md). Booster: Jumbo-64
//! and its adapter, a Skipper. Transfer stage: FL-T800, LV-909. Lander:
//! FL-T400, LV-909, four LT-2 landing struts and eight OX-STAT panels
//! round its tank. The pod: a Mk16 parachute on it. A TD-12 decoupler
//! under each of the last three. The LV-909s' tanks hold methane and
//! oxygen. Firing order: the Skipper; the lowest decoupler with the
//! transfer engine; the next with the lander's; the pod's; the parachute.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use nova_proto::save as pb;

use crate::catalog::{Catalog, CraftDef, CraftPart, Placement, TankDef, TIER_MLI};
use crate::craft::{engine_loadout, tank_volume};
use crate::world::NEVER_DISCARDED;

pub const SLICE: &str = "slice";
pub const ATTITUDE_STOCK: &str = "attitude-stock";
pub const POD_HOPPER: &str = "pod-hopper";
pub const POD_LANDER: &str = "pod-lander";
pub const DROP: &str = "drop";
pub const MUN_ROCKET: &str = "mun-rocket";

/// How the slice craft fills its FL-T100 (500 L): methane and oxygen at
/// the LV-909's 4:5 by volume, in round numbers.
pub fn slice_upper_tanks() -> Vec<TankDef> {
    vec![
        TankDef::full("Methane".to_string(), 220.0, TIER_MLI),
        TankDef::full("Liquid Oxygen".to_string(), 275.0, TIER_MLI),
    ]
}

/// Gap left under a craft put on a launch site, metres.
pub const LAUNCH_CLEARANCE: f64 = 0.15;

/// Height of a craft's root part above the ground when it stands on a
/// launch site, from what the server knows of its shape: the lowest attach
/// node of any part, at the part's rest pose, plus a clearance. One rule
/// for the fixtures and for an editor's document that came with no
/// measurement.
pub fn root_height_from_nodes(catalog: &Catalog, parts: &[CraftPart]) -> f64 {
    let mut lowest = 0.0f64;
    for p in parts {
        let Some(def) = catalog.part(&p.part) else { continue };
        let position = p.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]);
        let rotation = p.placement.org_rot.as_ref().map(|q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64]);
        for node in &def.attach_nodes {
            let offset = match rotation {
                Some(q) if q[0] != 0.0 || q[1] != 0.0 || q[2] != 0.0 => rotate(q, node.position),
                _ => node.position,
            };
            lowest = lowest.min(position[1] + offset[1]);
        }
    }
    -lowest + LAUNCH_CLEARANCE
}

/// `v` turned by the quaternion `q` (x, y, z, w), which need not be unit.
fn rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let (x, y, z, w) = (q[0] / n, q[1] / n, q[2] / n, q[3] / n);
    // v + 2 w (u × v) + 2 u × (u × v), with u the vector part.
    let c = [y * v[2] - z * v[1], z * v[0] - x * v[2], x * v[1] - y * v[0]];
    let cc = [y * c[2] - z * c[1], z * c[0] - x * c[2], x * c[1] - y * c[0]];
    [v[0] + 2.0 * (w * c[0] + cc[0]), v[1] + 2.0 * (w * c[1] + cc[1]), v[2] + 2.0 * (w * c[2] + cc[2])]
}

fn part(name: &str, parent: Option<usize>, stage: Option<usize>) -> CraftPart {
    CraftPart { part: name.to_string(), parent, stage, feeds: Vec::new(), placement: Placement::default(), tanks: None, antenna_relay: false, legs_extended: false, shape: Default::default(), seat_titles: Vec::new(), source: (0, 0) }
}

/// A part at rest pose `at`: stock's `orgPos` (KSP part axes, Y up the
/// stack) relative to the root, unturned.
fn placed(name: &str, parent: Option<usize>, stage: Option<usize>, at: [f32; 3]) -> CraftPart {
    CraftPart {
        placement: Placement {
            org_pos: Some(pb::Vec3 { x: at[0], y: at[1], z: at[2] }),
            org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            attachment: None,
        },
        ..part(name, parent, stage)
    }
}

/// A part at rest pose `at`, turned by `turn` (stock's `orgRot`, `[x, y,
/// z, w]`, KSP part axes).
fn placed_turned(name: &str, parent: Option<usize>, stage: Option<usize>, at: [f32; 3], turn: [f32; 4]) -> CraftPart {
    let mut p = placed(name, parent, stage, at);
    p.placement.org_rot = Some(pb::Quat { x: turn[0], y: turn[1], z: turn[2], w: turn[3] });
    p
}

/// A craft that is one stack, top first: each part's `top` node on the
/// `bottom` node of the one before it. `None` if a part is not simulated or
/// its node is not known.
pub fn stack(catalog: &Catalog, name: &str, title: &str, parts: &[(&str, Option<usize>)]) -> Option<CraftDef> {
    let mut craft = CraftDef { name: name.to_string(), title: title.to_string(), parts: Vec::new(), root_height: 0.0 };
    // Of the current part's origin, in the root's axes (KSP's: +Y up the stack).
    let mut position = [0.0f64; 3];
    let mut previous: Option<&crate::catalog::PartDef> = None;
    for (i, (part_name, stage)) in parts.iter().enumerate() {
        let def = catalog.part(part_name)?;
        let mut attachment = None;
        if let Some(above) = previous {
            let (parent_node, bottom) = above.node("bottom")?;
            let (child_node, top) = def.node("top")?;
            for axis in 0..3 {
                position[axis] += bottom.position[axis] - top.position[axis];
            }
            attachment = Some(pb::Attachment {
                parent_node_index: parent_node as i32,
                child_node_index: child_node as i32,
                ..Default::default()
            });
        }
        craft.parts.push(CraftPart {
            part: def.name.clone(),
            parent: i.checked_sub(1),
            stage: *stage,
            feeds: Vec::new(),
            placement: Placement {
                org_pos: Some(pb::Vec3 { x: position[0] as f32, y: position[1] as f32, z: position[2] as f32 }),
                org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
                attachment,
            },
            tanks: None,
            antenna_relay: false, legs_extended: false,
            shape: Default::default(),
            seat_titles: crate::craft::default_seat_titles(def), source: (0, 0),
        });
        previous = Some(def);
    }
    craft.root_height = root_height_from_nodes(catalog, &craft.parts);
    Some(craft)
}

/// A part put on the side of `parent` (a cylinder about its stack axis)
/// as stock's editor attaches one by its surface node: facing out at
/// `azimuth` radians from the parent's +X toward its +Z, `height` metres
/// up the parent's axis from its origin. The parent's radius is where its
/// own surface node is (KSP's report). Stock turns the part by
/// `LookRotation(normal, up) * LookRotation(srfAttach.orientation, up)` and
/// puts its node on the surface (EditorLogic, surface attachment). `None`
/// if either part has no surface node, or the child's faces up or down.
pub fn on_surface(catalog: &Catalog, craft: &CraftDef, parent: usize, name: &str, azimuth: f64, height: f64, stage: Option<usize>) -> Option<CraftPart> {
    let base = craft.parts.get(parent)?;
    let radius = {
        let n = catalog.part(&base.part)?.surface_node.as_ref()?;
        (n.position[0].powi(2) + n.position[2].powi(2)).sqrt()
    };
    let def = catalog.part(name)?;
    let node = def.surface_node.as_ref()?;
    let o = node.orientation;
    let level = (o[0] * o[0] + o[2] * o[2]).sqrt();
    if level < 1e-6 {
        return None;
    }
    // Unity's LookRotation(f, up) turns about +Y by atan2(f.x, f.z), after
    // a turn about +X that raises +Z by as much as f is raised: a landing
    // strut's node is raised, which is what splays it.
    let normal = [azimuth.cos(), 0.0, azimuth.sin()];
    let turn = normal[0].atan2(normal[2]) + o[0].atan2(o[2]);
    let raise = -o[1].atan2(level);
    let ((s, c), (sr, cr)) = ((turn / 2.0).sin_cos(), (raise / 2.0).sin_cos());
    let q = [c * sr, s * cr, -s * sr, c * cr];
    let node_at = rotate(q, node.position);
    // As the editor reports it (Editor.cs): the node's orientation, turned
    // with the part, reversed.
    let facing = rotate(q, o);
    let length = facing.iter().map(|x| x * x).sum::<f64>().sqrt();
    let reported_normal = facing.map(|x| -x / length);
    let at = base.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]);
    let position = [at[0] + radius * normal[0] - node_at[0], at[1] + height - node_at[1], at[2] + radius * normal[2] - node_at[2]];
    let v3 = |v: [f64; 3]| pb::Vec3 { x: v[0] as f32, y: v[1] as f32, z: v[2] as f32 };
    Some(CraftPart {
        placement: Placement {
            org_pos: Some(v3(position)),
            org_rot: Some(pb::Quat { x: q[0] as f32, y: q[1] as f32, z: q[2] as f32, w: q[3] as f32 }),
            attachment: Some(pb::Attachment {
                parent_node_index: -1,
                child_node_index: -1,
                // In the parent's axes.
                srf_attach_pos: Some(v3([position[0] - at[0], position[1] - at[1], position[2] - at[2]])),
                srf_attach_normal: Some(v3(reported_normal)),
            }),
        },
        seat_titles: crate::craft::default_seat_titles(def),
        ..part(&def.name, Some(parent), stage)
    })
}

/// Add every known craft the catalogue has the parts for.
pub fn add_known(catalog: &mut Catalog) {
    // Radial parts on the ±X side of a stack, their own axis turned onto X.
    let side = std::f32::consts::FRAC_1_SQRT_2;
    let fixtures = [
        (
            "two-stage",
            "Nova Explorer",
            vec![
                placed("probeCore", None, None, [0.0, 0.0, 0.0]),
                placed("rtg", Some(0), None, [0.0, 0.5, 0.0]),
                placed("cryoTank", Some(0), None, [0.0, -1.3, 0.0]),
                placed("monoTank", Some(2), None, [0.0, -2.8, 0.0]),
                placed("vacEngine", Some(2), Some(2), [0.0, -3.6, 0.0]),
                placed("decoupler", Some(4), Some(1), [0.0, -4.1, 0.0]),
                placed("boosterTank", Some(5), None, [0.0, -5.7, 0.0]),
                placed("boosterEngine", Some(6), Some(0), [0.0, -7.8, 0.0]),
            ],
        ),
        ("probe", "Nova Probe", vec![placed("probeCore", None, None, [0.0, 0.0, 0.0])]),
        (
            "power-sat",
            "Nova Relay",
            vec![
                placed("probeCore", None, None, [0.0, 0.0, 0.0]),
                placed("solarPanel", Some(0), None, [0.45, 0.0, 0.0]),
                placed("cryoTank", Some(0), None, [0.0, -1.3, 0.0]),
                placed("fuelCell", Some(2), None, [0.0, -2.55, 0.0]),
                // For the fuel cell's heat (POW-14).
                placed("radiator", Some(2), None, [0.0, -1.3, 1.25]),
            ],
        ),
        (
            "hot-sat",
            "Nova Kettle",
            vec![
                placed("probeCore", None, None, [0.0, 0.0, 0.0]),
                placed("hotRtg", Some(0), None, [0.0, 0.5, 0.0]),
                placed("hotRtg", Some(1), None, [0.0, 1.1, 0.0]),
                CraftPart { tanks: Some(vec![TankDef::full("Ammonia".to_string(), 100.0, TIER_MLI)]), ..placed("serviceTank", Some(0), None, [0.0, -0.4, 0.0]) },
                placed("evaporator", Some(3), None, [0.0, -0.4, 0.725]),
            ],
        ),
        (
            "drop-tanks",
            "Nova Hauler",
            vec![
                placed("probeCore", None, None, [0.0, 0.0, 0.0]),
                placed("rtg", Some(0), None, [0.0, 0.5, 0.0]),
                placed("boosterTank", Some(0), None, [0.0, -1.7, 0.0]),
                placed("boosterEngine", Some(2), Some(0), [0.0, -3.8, 0.0]),
                placed_turned("decoupler", Some(2), Some(1), [0.725, -1.7, 0.0], [0.0, 0.0, side, side]),
                CraftPart { feeds: vec![NEVER_DISCARDED], ..placed("boosterTank", Some(4), None, [1.45, -1.7, 0.0]) },
                placed_turned("decoupler", Some(2), Some(1), [-0.725, -1.7, 0.0], [0.0, 0.0, -side, side]),
                CraftPart { feeds: vec![NEVER_DISCARDED], ..placed("boosterTank", Some(6), None, [-1.45, -1.7, 0.0]) },
            ],
        ),
        (
            // A kerosene core with two solid boosters on radial decouplers:
            // the first stage lights all three, the second drops the solids.
            "solid-boosters",
            "Nova Lifter",
            vec![
                placed("probeCore", None, None, [0.0, 0.0, 0.0]),
                placed("boosterTank", Some(0), None, [0.0, -1.7, 0.0]),
                placed("boosterEngine", Some(1), Some(0), [0.0, -3.8, 0.0]),
                placed_turned("decoupler", Some(1), Some(1), [0.725, -2.0, 0.0], [0.0, 0.0, side, side]),
                placed("solidBooster", Some(3), Some(0), [1.45, -2.0, 0.0]),
                placed_turned("decoupler", Some(1), Some(1), [-0.725, -2.0, 0.0], [0.0, 0.0, -side, side]),
                placed("solidBooster", Some(5), Some(0), [-1.45, -2.0, 0.0]),
            ],
        ),
    ];
    let attitude = (
        "attitude",
        "Nova Attitude",
        vec![
            placed("wheelCore", None, None, [0.0, 0.0, 0.0]),
            placed("monoTank", Some(0), None, [0.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [1.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [0.0, -1.0, 1.0]),
            placed("rcsBlock", Some(1), None, [-1.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [0.0, -1.0, -1.0]),
            placed("cryoTank", Some(1), None, [0.0, -2.5, 0.0]),
            placed("gimbalEngine", Some(6), Some(0), [0.1, -4.0, 0.0]),
        ],
    );
    let chute_probe = (
        "chute-probe",
        "Nova Lander",
        vec![
            // The fixture models' half-heights: the core's 0.2 m, the
            // pack's 0.15 m (fixtures/make_models.py).
            placed("probeCore", None, None, [0.0, 0.0, 0.0]),
            placed("fixtureChute", Some(0), Some(0), [0.0, 0.35, 0.0]),
        ],
    );
    let chute_stack = (
        "chute-stack",
        "Nova Chute Stack",
        vec![
            placed("probeCore", None, None, [0.0, 0.0, 0.0]),
            placed("fixtureChute", Some(0), Some(0), [0.0, 0.35, 0.0]),
            placed("fixtureNoseCone", Some(1), None, [0.0, 0.8, 0.0]),
        ],
    );
    // A fin's span is along its −X: one as it is on the −X side, the
    // others turned about Y so that the span points out of the engine.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let dart = (
        "dart",
        "Nova Dart",
        vec![
            placed("probeCore", None, None, [0.0, 0.0, 0.0]),
            placed("monoTank", Some(0), None, [0.0, 0.6, 0.0]),
            placed("fixtureNoseCone", Some(1), None, [0.0, 1.2, 0.0]),
            placed("boosterTank", Some(0), None, [0.0, -1.7, 0.0]),
            placed("boosterEngine", Some(3), Some(0), [0.0, -3.8, 0.0]),
            placed("fixtureFin", Some(4), None, [-0.625, -4.0, 0.0]),
            placed_turned("fixtureFin", Some(4), None, [0.625, -4.0, 0.0], [0.0, 1.0, 0.0, 0.0]),
            placed_turned("fixtureFin", Some(4), None, [0.0, -4.0, 0.625], [0.0, half, 0.0, half]),
            placed_turned("fixtureFin", Some(4), None, [0.0, -4.0, -0.625], [0.0, -half, 0.0, half]),
        ],
    );
    // The two-stage craft with the dart's four fins round its booster's
    // engine, so that it flies through the air nose first.
    let mut finned_parts = fixtures[0].2.clone();
    let engine = finned_parts.len() - 1;
    finned_parts.extend([
        placed("fixtureFin", Some(engine), None, [-0.625, -8.0, 0.0]),
        placed_turned("fixtureFin", Some(engine), None, [0.625, -8.0, 0.0], [0.0, 1.0, 0.0, 0.0]),
        placed_turned("fixtureFin", Some(engine), None, [0.0, -8.0, 0.625], [0.0, half, 0.0, half]),
        placed_turned("fixtureFin", Some(engine), None, [0.0, -8.0, -0.625], [0.0, -half, 0.0, half]),
    ]);
    let finned = ("two-stage-finned", "Nova Explorer", finned_parts);
    for (name, title, mut parts) in fixtures.into_iter().chain([attitude, chute_probe, chute_stack, dart, finned]) {
        if parts.iter().all(|p| catalog.part(&p.part).is_some()) {
            // Each part is new: its seats are titled from their consoles.
            for p in &mut parts {
                p.seat_titles = catalog.part(&p.part).map(|d| crate::craft::default_seat_titles(d)).unwrap_or_default();
            }
            // Only a craft with rest poses has a shape to stand on.
            let root_height = if parts.iter().any(|p| p.placement.org_pos.is_some()) { root_height_from_nodes(catalog, &parts) } else { 0.0 };
            catalog.insert_craft(CraftDef { name: name.to_string(), title: title.to_string(), parts, root_height });
        }
    }
    let slice = stack(
        catalog,
        SLICE,
        "Nova Slice",
        &[
            ("probeCoreOcto.v2", None),
            ("batteryBankMini", None),
            ("fuelTankSmallFlat", None),
            ("liquidEngine3.v2", Some(2)),
            ("Decoupler.1", Some(1)),
            ("fuelTank", None),
            ("liquidEngine2.v2", Some(0)),
        ],
    );
    if let Some(mut slice) = slice {
        // The LV-909 burns methane; a tank holds kerosene by default.
        slice.parts[2].tanks = Some(slice_upper_tanks());
        catalog.insert_craft(slice);
    }
    if let Some(craft) = stack(catalog, POD_HOPPER, "Pod Hopper", &[("mk1pod.v2", None), ("fuelTank", None), ("liquidEngine2.v2", Some(0))]) {
        catalog.insert_craft(craft);
    }
    if let Some(craft) = pod_lander(catalog) {
        catalog.insert_craft(craft);
    }
    if let Some(craft) = attitude_stock(catalog) {
        catalog.insert_craft(craft);
    }
    if let Some(craft) = drop(catalog) {
        catalog.insert_craft(craft);
    }
    if let Some(craft) = mun_rocket(catalog) {
        catalog.insert_craft(craft);
    }
}

/// The `pod-lander` craft.
fn pod_lander(catalog: &Catalog) -> Option<CraftDef> {
    let mut craft = stack(catalog, POD_LANDER, "Pod Lander", &[("mk1pod.v2", None), ("fuelTank", None), ("liquidEngine2.v2", Some(0))])?;
    for i in 0..4 {
        let azimuth = std::f64::consts::FRAC_PI_4 + f64::from(i) * std::f64::consts::FRAC_PI_2;
        craft.parts.push(on_surface(catalog, &craft, 1, "landingLeg1-2", azimuth, -0.6, None)?);
    }
    Some(craft)
}

/// The `drop` craft: stacked chute first, then rooted at the probe core,
/// as the editor roots a craft at its first command part. The chute hangs
/// on the core's top node by its bottom node.
///
/// Rooted at the core for a reason beyond habit. With the chute as root, a
/// chute that breaks off (AERO-17) keeps the vessel's id in KSP (the root's
/// children are decoupled) and the probe becomes the new vessel; the server
/// then goes on flying the lone chute, which cannot be controlled: it
/// chooses another vessel only when the active one ends (removed or
/// destroyed, `Core::choose_active_after`), never when a split leaves it
/// uncontrollable, though VES-1 says wreckage is never flown. That is a
/// defect of the active-vessel rule, not of the parachute; the harness's
/// `aero/chute` checks AERO-17, so it flies the craft that leaves the
/// rule out of it.
fn drop(catalog: &Catalog) -> Option<CraftDef> {
    let stacked = stack(catalog, DROP, "Nova Drop", &[("parachuteSingle", Some(0)), ("probeCoreOcto.v2", None)])?;
    let [chute, core] = <[CraftPart; 2]>::try_from(stacked.parts).ok()?;
    let at = |p: &CraftPart| p.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
    let (c, k) = (at(&chute), at(&core));
    let joint = core.placement.attachment?;
    let core = CraftPart {
        parent: None,
        placement: Placement { org_pos: Some(pb::Vec3 { x: 0.0, y: 0.0, z: 0.0 }), attachment: None, ..core.placement },
        ..core
    };
    let chute = CraftPart {
        parent: Some(0),
        placement: Placement {
            org_pos: Some(pb::Vec3 { x: c[0] - k[0], y: c[1] - k[1], z: c[2] - k[2] }),
            attachment: Some(pb::Attachment { parent_node_index: joint.child_node_index, child_node_index: joint.parent_node_index, ..joint }),
            ..chute.placement
        },
        ..chute
    };
    let parts = vec![core, chute];
    let root_height = root_height_from_nodes(catalog, &parts);
    Some(CraftDef { parts, root_height, ..stacked })
}

fn attitude_stock(catalog: &Catalog) -> Option<CraftDef> {
    let mut craft = stack(catalog, ATTITUDE_STOCK, "Nova Attitude (stock parts)", &[("probeCoreOcto.v2", None), ("fuelTank", None), ("liquidEngine2.v2", Some(0))])?;
    const TANK: usize = 1;
    // The blocks near the tank's top, a lever's length above the centre of
    // mass; the hydrazine tank at mid-height, between the first two.
    let top = catalog.part("fuelTank")?.node("top")?.1.position[1];
    let quarter = std::f64::consts::FRAC_PI_2;
    for i in 0..4 {
        let block = on_surface(catalog, &craft, TANK, "RCSblock.01.small", quarter * i as f64, top - 0.3, None)?;
        craft.parts.push(block);
    }
    let tank = on_surface(catalog, &craft, TANK, "radialRCSTank", quarter / 2.0, 0.0, None)?;
    craft.parts.push(tank);
    craft.root_height = root_height_from_nodes(catalog, &craft.parts);
    Some(craft)
}

/// The `mun-rocket` craft.
fn mun_rocket(catalog: &Catalog) -> Option<CraftDef> {
    let mut craft = stack(
        catalog,
        MUN_ROCKET,
        "Nova Mun Rocket",
        &[
            ("mk1pod.v2", None),
            ("Decoupler.1", Some(3)),
            ("fuelTank", None),
            ("liquidEngine3.v2", Some(2)),
            ("Decoupler.1", Some(2)),
            ("fuelTank.long", None),
            ("liquidEngine3.v2", Some(1)),
            ("Decoupler.1", Some(1)),
            ("adapterSize2-Size1", None),
            ("Rockomax64.BW", None),
            ("engineLargeSkipper.v2", Some(0)),
        ],
    )?;
    const LANDER: usize = 2;
    const TRANSFER: usize = 5;
    // A tank holds kerosene by default, which the LV-909 does not burn.
    let engine = catalog.part("liquidEngine3.v2")?.engine.as_ref()?;
    for tank in [LANDER, TRANSFER] {
        let volume = tank_volume(catalog.part(&craft.parts[tank].part)?)?;
        craft.parts[tank].tanks = Some(engine_loadout(volume, engine, |_| TIER_MLI));
    }
    // The legs as low on the tank as `pod-lander`'s. Folded they reach up
    // beside most of it, so the panels sit between them, two to a gap: the
    // Sun round the stack is never more than 45 degrees off two of them.
    for i in 0..4 {
        craft.parts.push(on_surface(catalog, &craft, LANDER, "landingLeg1-2", FRAC_PI_4 + f64::from(i) * FRAC_PI_2, -0.6, None)?);
    }
    for i in 0..4 {
        for height in [0.0, 0.5] {
            craft.parts.push(on_surface(catalog, &craft, LANDER, "solarPanels5", f64::from(i) * FRAC_PI_2, height, None)?);
        }
    }
    craft.parts.push(on_top(catalog, &craft, 0, "parachuteSingle", Some(4))?);
    Some(craft)
}

/// A part standing on `parent`: its `bottom` node on the `top` node of a
/// parent that is not turned.
fn on_top(catalog: &Catalog, craft: &CraftDef, parent: usize, name: &str, stage: Option<usize>) -> Option<CraftPart> {
    let base = craft.parts.get(parent)?;
    let def = catalog.part(name)?;
    let (parent_node, top) = catalog.part(&base.part)?.node("top")?;
    let (child_node, bottom) = def.node("bottom")?;
    let at = base.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
    let position = [0, 1, 2].map(|i| at[i] + (top.position[i] - bottom.position[i]) as f32);
    let mut p = placed(&def.name, Some(parent), stage, position);
    p.placement.attachment = Some(pb::Attachment { parent_node_index: parent_node as i32, child_node_index: child_node as i32, ..Default::default() });
    Some(p)
}
