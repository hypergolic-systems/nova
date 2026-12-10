//! The crafts the server knows.
//!
//! STAND-IN for server-side craft documents (docs/architecture.md §9):
//! until the editor exists, the crafts that can be launched are the
//! fixtures here, each offered when the catalogue simulates all of its
//! parts. Vessel definitions originate on the server: the client
//! never constructs one.
//!
//! On the fixture parts (`fixtures/GameData`):
//!
//! `two-stage`: a probe core with an RTG on a hydrolox upper stage, over a
//! kerolox booster. Firing order: booster engine; decoupler; upper engine.
//!
//! `probe`: a probe core alone, running its battery down.
//!
//! `power-sat`: a probe core with a solar panel, a fuel cell and a
//! cryogenic tank for it: the battery cycles with day and night, and the
//! fuel cell carries it through the night.
//!
//! `drop-tanks`: a kerolox core with two radial drop tanks marked as
//! feeding the core. Firing order: engine; both decouplers.
//!
//! These four have no rest poses: nothing draws them.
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

use nova_proto::save as pb;

use crate::catalog::{Catalog, CraftDef, CraftPart, Placement, TankDef, TIER_MLI};
use crate::world::NEVER_DISCARDED;

pub const SLICE: &str = "slice";

/// How the slice craft fills its FL-T100 (500 L): methane and oxygen at
/// the LV-909's 4:5 by volume, in round numbers.
pub fn slice_upper_tanks() -> Vec<TankDef> {
    vec![
        TankDef { resource: "Methane".to_string(), capacity: 220.0, tier: TIER_MLI },
        TankDef { resource: "Liquid Oxygen".to_string(), capacity: 275.0, tier: TIER_MLI },
    ]
}

/// Gap left under a craft put on a launch site, metres.
const LAUNCH_CLEARANCE: f64 = 0.15;

fn part(name: &str, parent: Option<usize>, stage: Option<usize>) -> CraftPart {
    CraftPart { part: name.to_string(), parent, stage, feeds: Vec::new(), placement: Placement::default(), tanks: None }
}

fn feeding(name: &str, parent: Option<usize>, feeds: &[i32]) -> CraftPart {
    CraftPart { feeds: feeds.to_vec(), ..part(name, parent, None) }
}

/// A craft that is one stack, top first: each part's `top` node on the
/// `bottom` node of the one before it. `None` if a part is not simulated or
/// its node is not known.
pub fn stack(catalog: &Catalog, name: &str, title: &str, parts: &[(&str, Option<usize>)]) -> Option<CraftDef> {
    let mut craft = CraftDef { name: name.to_string(), title: title.to_string(), parts: Vec::new(), root_height: 0.0 };
    // Of the current part's origin, in the root's axes (KSP's: +Y up the stack).
    let mut position = [0.0f64; 3];
    let mut lowest = 0.0f64;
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
        for node in &def.attach_nodes {
            lowest = lowest.min(position[1] + node.position[1]);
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
        });
        previous = Some(def);
    }
    craft.root_height = -lowest + LAUNCH_CLEARANCE;
    Some(craft)
}

/// Add every known craft the catalogue has the parts for.
pub fn add_known(catalog: &mut Catalog) {
    let fixtures = [
        (
            "two-stage",
            "Nova Explorer",
            vec![
                part("probeCore", None, None),
                part("rtg", Some(0), None),
                part("cryoTank", Some(0), None),
                part("monoTank", Some(2), None),
                part("vacEngine", Some(2), Some(2)),
                part("decoupler", Some(4), Some(1)),
                part("boosterTank", Some(5), None),
                part("boosterEngine", Some(6), Some(0)),
            ],
        ),
        ("probe", "Nova Probe", vec![part("probeCore", None, None)]),
        (
            "power-sat",
            "Nova Relay",
            vec![
                part("probeCore", None, None),
                part("solarPanel", Some(0), None),
                part("cryoTank", Some(0), None),
                part("fuelCell", Some(2), None),
            ],
        ),
        (
            "drop-tanks",
            "Nova Hauler",
            vec![
                part("probeCore", None, None),
                part("rtg", Some(0), None),
                part("boosterTank", Some(0), None),
                part("boosterEngine", Some(2), Some(0)),
                part("decoupler", Some(2), Some(1)),
                feeding("boosterTank", Some(4), &[NEVER_DISCARDED]),
                part("decoupler", Some(2), Some(1)),
                feeding("boosterTank", Some(6), &[NEVER_DISCARDED]),
            ],
        ),
    ];
    for (name, title, parts) in fixtures {
        if parts.iter().all(|p| catalog.part(&p.part).is_some()) {
            catalog.insert_craft(CraftDef { name: name.to_string(), title: title.to_string(), parts, root_height: 0.0 });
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
}
