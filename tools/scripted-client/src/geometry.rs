//! The fixture parts' actuators as KSP measures them: what the client
//! reports in `ReportPartGeometry`.

use crate::math::V3;

/// A nozzle: where it is and the way its exhaust leaves (thrust is
/// opposite), part axes, protocol convention.
#[derive(Clone, Copy, Debug)]
pub struct Nozzle {
    pub position: V3,
    pub direction: V3,
}

/// A gimbal: its pivot and the axes it turns the thrust about, part axes.
#[derive(Clone, Copy, Debug)]
pub struct Gimbal {
    pub pivot: V3,
    pub x: V3,
    pub y: V3,
}

/// What KSP measures of one part's actuators (`ReportPartGeometry`). How
/// hard each pushes is the server's to say (`PartOutput.thrust`,
/// `rcs_thrust`).
#[derive(Clone, Debug)]
pub struct Actuator {
    pub part: &'static str,
    pub rcs_nozzles: Vec<Nozzle>,
    pub thrusts: Vec<Nozzle>,
    pub gimbal: Option<Gimbal>,
    /// A reaction wheel: no geometry, only its pose is reported.
    pub wheel: bool,
}

/// The actuators KSP would measure: the fixture's RCS block with a nozzle at
/// its centre each way along each of its axes; the gimballed engine's one
/// thrust transform a metre below its origin, its gimbal half way; the
/// wheel probe core; every other engine's thrust transform (the server
/// applies no thrust along lines it has not been told of).
pub fn actuators() -> Vec<Actuator> {
    let six = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    vec![
        Actuator {
            part: "rcsBlock",
            rcs_nozzles: six.iter().map(|d| Nozzle { position: [0.0; 3], direction: *d }).collect(),
            thrusts: vec![],
            gimbal: None,
            wheel: false,
        },
        Actuator {
            part: "gimbalEngine",
            rcs_nozzles: vec![],
            thrusts: vec![Nozzle { position: [0.0, 0.0, -1.0], direction: [0.0, 0.0, -1.0] }],
            gimbal: Some(Gimbal { pivot: [0.0, 0.0, -0.5], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] }),
            wheel: false,
        },
        Actuator { part: "wheelCore", rcs_nozzles: vec![], thrusts: vec![], gimbal: None, wheel: true },
    ]
    .into_iter()
    .chain(
        // The stack engines: one thrust transform on the axis at the bottom
        // of each fixture model (`fixtures/make_models.py`), the exhaust
        // down the stack; the slice's stock engines on their axis.
        [("boosterEngine", -0.6), ("vacEngine", -0.4), ("solidBooster", -0.7), ("liquidEngine2.v2", 0.0), ("liquidEngine3.v2", 0.0)].map(
            |(part, bottom)| Actuator {
                part,
                rcs_nozzles: vec![],
                thrusts: vec![Nozzle { position: [0.0, 0.0, bottom], direction: [0.0, 0.0, -1.0] }],
                gimbal: None,
                wheel: false,
            },
        ),
    )
    .collect()
}

/// The table above as KSP reports it.
pub fn geometry_report() -> nova_proto::control::ReportPartGeometry {
    nova_proto::control::ReportPartGeometry { parts: actuators().iter().filter(|a| !a.wheel).map(part_geometry).collect(), meshes: stock_meshes() }
}

fn part_geometry(a: &Actuator) -> nova_proto::control::PartGeometry {
    use nova_proto::control as cp;
    let v = |a: V3| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let nozzle = |n: &Nozzle| cp::Nozzle { position: v(n.position), direction: v(n.direction) };
    cp::PartGeometry {
        name: a.part.into(),
        rcs_nozzles: a.rcs_nozzles.iter().map(nozzle).collect(),
        thrusts: a.thrusts.iter().map(nozzle).collect(),
        has_gimbal: a.gimbal.is_some(),
        gimbal_pivot: a.gimbal.and_then(|g| v(g.pivot)),
        gimbal_x: a.gimbal.and_then(|g| v(g.x)),
        gimbal_y: a.gimbal.and_then(|g| v(g.y)),
        ..Default::default()
    }
}

/// What KSP would report of the parts of the `attitude-stock`, `pod-hopper`,
/// `pod-lander` and `mun-rocket` crafts, for flying and landing them with no
/// KSP: send it after the client's own report ([`geometry_report`]), which
/// knows the LV-T45 and the LV-909 as plain cylinders whose engines do not
/// swivel, and nothing of the RCS or the Skipper. Actuators and sizes are
/// read off stock's models (transforms, and the extents of the base
/// variant's colliders): the engine stands on its bell, 0.316 m in radius.
/// The shapes are plain solids of those extents, not the models' own
/// triangles.
pub fn attitude_stock_report() -> nova_proto::control::ReportPartGeometry {
    // RCSblock_01_small is its model at 0.625 of its size.
    let horn = |p: V3, direction: V3| Nozzle { position: p.map(|c| c * 0.625), direction };
    let engine = Actuator {
        part: "liquidEngine2.v2",
        rcs_nozzles: vec![],
        thrusts: vec![Nozzle { position: [0.0, 0.0, -1.158], direction: [0.0, 0.0, -1.0] }],
        gimbal: Some(Gimbal { pivot: [0.0, 0.0, -0.9159], x: [1.0, 0.0, 0.0], y: [0.0, -1.0, 0.0] }),
        wheel: false,
    };
    let terrier = Actuator {
        part: "liquidEngine3.v2",
        rcs_nozzles: vec![],
        thrusts: vec![Nozzle { position: [0.0, 0.0, -0.7382], direction: [0.0, 0.0, -1.0] }],
        gimbal: Some(Gimbal { pivot: [0.0, 0.0, -0.0882], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] }),
        wheel: false,
    };
    // Its nozzle's transform and its gimbal are one, at the part's origin.
    let skipper = Actuator {
        part: "engineLargeSkipper.v2",
        rcs_nozzles: vec![],
        thrusts: vec![Nozzle { position: [0.0; 3], direction: [0.0, 0.0, -1.0] }],
        gimbal: Some(Gimbal { pivot: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] }),
        wheel: false,
    };
    let block = Actuator {
        part: "RCSblock.01.small",
        rcs_nozzles: vec![
            horn([-0.0861, 0.0701, -0.0008], [0.0, 1.0, 0.0]),
            horn([-0.0850, -0.0656, -0.0009], [0.0, -1.0, 0.0]),
            horn([-0.0904, 0.0, 0.0650], [0.0, 0.0, 1.0]),
            horn([-0.0904, 0.0, -0.0647], [0.0, 0.0, -1.0]),
        ],
        thrusts: vec![],
        gimbal: None,
        wheel: false,
    };
    let mut meshes = vec![
        solid("probeCoreOcto.v2", vec![cylinder(0.339, -0.192, 0.192, 8)]),
        solid("mk1pod.v2", vec![frustum(0.625, 0.33, -0.405, 0.642, 16)]),
        solid("fuelTank", vec![cylinder(0.625, -0.9125, 0.9817, 16)]),
        solid("liquidEngine2.v2", vec![cylinder(0.625, -0.464, 0.0, 16), cylinder(0.316, -1.63, -0.464, 24)]),
        solid("RCSblock.01.small", vec![slab([-0.106, -0.066, -0.068], [-0.031, 0.066, 0.068])]),
        solid("radialRCSTank", vec![cylinder(0.28, -0.33, 0.33, 16)]),
        solid("fuelTank.long", vec![cylinder(0.625, -1.881, 1.881, 16)]),
        // Its ring of tanks, and its bell.
        solid("liquidEngine3.v2", vec![cylinder(0.625, -0.262, 0.0, 16), frustum(0.374, 0.31, -0.76, -0.262, 24)]),
        // Between its nodes, as its colliders are. The shape the server takes
        // from KSP's report is the model's own, 0.03 m more each way.
        solid("Decoupler.1", vec![cylinder(0.625, -0.05, 0.05, 16)]),
        solid("adapterSize2-Size1", vec![frustum(1.25, 0.625, -1.25, 1.25, 24)]),
        solid("Rockomax64.BW", vec![cylinder(1.25, -3.73, 3.73, 24)]),
        // Its mount, and its bell.
        solid("engineLargeSkipper.v2", vec![frustum(0.377, 1.25, -0.311, 1.004, 24), frustum(0.64, 0.294, -1.35, 0.049, 24)]),
        solid("solarPanels5", vec![slab([-0.173, -0.237, 0.002], [0.173, 0.237, 0.068])]),
        solid("parachuteSingle", vec![frustum(0.299, 0.12, 0.0, 0.261, 16)]),
    ];
    meshes.extend(legs().iter().flat_map(leg_meshes));
    let panel = nova_proto::control::PartGeometry {
        name: "solarPanels5".into(),
        sun_axis: Some(nova_proto::control::Vec3d { x: 0.0, y: 0.0, z: 1.0 }),
        ..Default::default()
    };
    let parts = [engine, terrier, skipper, block].iter().map(part_geometry).chain(legs().iter().map(leg_geometry)).chain([panel]).collect();
    nova_proto::control::ReportPartGeometry { parts, meshes }
}

/// One of stock's landing legs, KSP part axes: read off its model.
struct Leg {
    part: &'static str,
    /// What its foot turns about, how far above the sole, and the way up
    /// the strut, the leg out.
    foot: V3,
    sole: f64,
    axis: V3,
    /// The share of its animation at which the foot is on that axis, how
    /// far up it then is, and the share at which it is out.
    on_axis: f64,
    drawn: f64,
    out: f64,
}

fn legs() -> [Leg; 3] {
    [
        Leg { part: "landingLeg1", foot: [0.0, -1.849, 0.277], sole: 0.076, axis: [0.0, 1.0, 0.0], on_axis: 0.30, drawn: 0.97, out: 0.80 },
        Leg { part: "landingLeg1-2", foot: [0.0, -2.012, 0.104], sole: 0.111, axis: [0.0, 1.0, 0.0], on_axis: 0.72, drawn: 0.63, out: 0.90 },
        Leg { part: "miniLandingLeg", foot: [-0.586, -0.885, 0.0], sole: 0.0, axis: [0.272, 0.962, 0.0], on_axis: 0.50, drawn: 0.40, out: 1.0 },
    ]
}

fn leg_geometry(l: &Leg) -> nova_proto::control::PartGeometry {
    use nova_proto::control as cp;
    let v = |a: V3| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let drawn = (0..=100)
        .map(|i| f64::from(i) / 100.0)
        .map(|x| if x < l.on_axis { -1.0 } else { l.drawn * ((l.out - x) / (l.out - l.on_axis)).max(0.0) })
        .collect();
    cp::PartGeometry { name: l.part.into(), leg: Some(cp::LegGeometry { foot: v(l.foot), axis: v(l.axis), drawn, sole: l.sole }), ..Default::default() }
}

/// Its housing against the part it is on, and its strut: folded up beside
/// it, or out.
fn leg_meshes(l: &Leg) -> [nova_proto::control::PartMeshes; 2] {
    use nova_proto::control as cp;
    let housing = slab([-0.1, -0.5, -0.05], [0.1, 0.5, 0.2]);
    let pole = |lo: f64, hi: f64| {
        let (x, z) = (l.foot[0] as f32, l.foot[2] as f32);
        slab([x - 0.05, lo as f32, z - 0.05], [x + 0.05, hi as f32, z + 0.05])
    };
    let state = |state: cp::ShapeState, strut: cp::MeshTriangles| {
        let mut of = solid(l.part, vec![housing.clone(), strut]);
        of.state = state as i32;
        for m in &mut of.meshes[2..] {
            m.strut = true;
        }
        of
    };
    [state(cp::ShapeState::Folded, slab([-0.05, -0.5, 0.2], [0.05, 0.5, 0.25])), state(cp::ShapeState::Extended, pole(l.foot[1], -0.4))]
}

/// `part` made of closed `shapes`, each a renderer and a mesh collider.
fn solid(part: &str, shapes: Vec<nova_proto::control::MeshTriangles>) -> nova_proto::control::PartMeshes {
    use nova_proto::control as cp;
    let placement = |kind: cp::MeshKind, triangles: &cp::MeshTriangles| cp::MeshPlacement {
        kind: kind as i32,
        triangles: Some(triangles.clone()),
        object: "stand-in".into(),
        ..Default::default()
    };
    cp::PartMeshes {
        name: part.into(),
        variant: String::new(),
        state: cp::ShapeState::Fixed as i32,
        meshes: shapes.iter().flat_map(|t| [placement(cp::MeshKind::Renderer, t), placement(cp::MeshKind::MeshCollider, t)]).collect(),
    }
}

/// A box between two corners, KSP part axes, triangles facing out.
fn slab(lo: [f32; 3], hi: [f32; 3]) -> nova_proto::control::MeshTriangles {
    let mut vertices = Vec::new();
    for x in [lo[0], hi[0]] {
        for y in [lo[1], hi[1]] {
            for z in [lo[2], hi[2]] {
                vertices.extend([x, y, z]);
            }
        }
    }
    // Index = 4·(x high) + 2·(y high) + (z high).
    let sides: [[u32; 4]; 6] = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
    let indices = sides.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
    nova_proto::control::MeshTriangles { vertices, indices }
}

/// The slice's stock parts as KSP would report their meshes when the
/// server cannot read the models (`ReportPartGeometry.meshes`, triangles
/// given): each a closed cylinder between its bottom and top attach nodes
/// (`server/nova-server/fixtures/extracted`), 1.25 m across (0.625 m for
/// the 0.625 m parts), as a renderer and a mesh collider. A part the
/// server does not simulate is passed over by it.
pub fn stock_meshes() -> Vec<nova_proto::control::PartMeshes> {
    let parts: [(&str, f64, f64, f64); 7] = [
        ("probeCoreOcto.v2", 0.3125, -0.187, 0.187),
        ("batteryBankMini", 0.3125, -0.1, 0.1),
        ("fuelTankSmallFlat", 0.625, -0.3125, 0.3125),
        ("liquidEngine3.v2", 0.625, -0.83, 0.0),
        ("Decoupler.1", 0.625, -0.05, 0.05),
        ("fuelTank", 0.625, -0.9125, 0.9817),
        ("liquidEngine2.v2", 0.625, -1.63, 0.0),
    ];
    parts
        .iter()
        .map(|&(name, r, bottom, top)| solid(name, vec![cylinder(r, bottom, top, 16)]))
        .collect()
}

/// A closed cylinder about KSP's +Y from `bottom` to `top`, triangles facing
/// out.
fn cylinder(r: f64, bottom: f64, top: f64, n: u32) -> nova_proto::control::MeshTriangles {
    frustum(r, r, bottom, top, n)
}

/// The same, narrowing from `r_bottom` to `r_top`.
fn frustum(r_bottom: f64, r_top: f64, bottom: f64, top: f64, n: u32) -> nova_proto::control::MeshTriangles {
    let mut vertices = Vec::new();
    for (y, r) in [(bottom, r_bottom), (top, r_top)] {
        for i in 0..n {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            vertices.extend([(r * a.cos()) as f32, y as f32, (r * a.sin()) as f32]);
        }
    }
    vertices.extend([0.0, bottom as f32, 0.0, 0.0, top as f32, 0.0]);
    let (cb, ct) = (2 * n, 2 * n + 1);
    let mut indices = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        indices.extend([i, n + i, n + j, i, n + j, j]);
        indices.extend([cb, i, j, ct, n + j, n + i]);
    }
    nova_proto::control::MeshTriangles { vertices, indices }
}
