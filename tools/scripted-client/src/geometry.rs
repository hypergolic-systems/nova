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
    use nova_proto::control as cp;
    let v = |a: V3| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let nozzle = |n: &Nozzle| cp::Nozzle { position: v(n.position), direction: v(n.direction) };
    cp::ReportPartGeometry {
        parts: actuators()
            .iter()
            .filter(|a| !a.wheel)
            .map(|a| cp::PartGeometry {
                name: a.part.into(),
                rcs_nozzles: a.rcs_nozzles.iter().map(nozzle).collect(),
                thrusts: a.thrusts.iter().map(nozzle).collect(),
                has_gimbal: a.gimbal.is_some(),
                gimbal_pivot: a.gimbal.and_then(|g| v(g.pivot)),
                gimbal_x: a.gimbal.and_then(|g| v(g.x)),
                gimbal_y: a.gimbal.and_then(|g| v(g.y)),
                ..Default::default()
            })
            .collect(),
        meshes: stock_meshes(),
    }
}


/// The slice's stock parts as KSP would report their meshes when the
/// server cannot read the models (`ReportPartGeometry.meshes`, triangles
/// given): each a closed cylinder between its bottom and top attach nodes
/// (`server/nova-server/fixtures/extracted`), 1.25 m across (0.625 m for
/// the 0.625 m parts), as a renderer and a mesh collider. A part the
/// server does not simulate is passed over by it.
pub fn stock_meshes() -> Vec<nova_proto::control::PartMeshes> {
    use nova_proto::control as cp;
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
        .map(|&(name, r, bottom, top)| {
            let triangles = cylinder(r, bottom, top, 16);
            let placement = |kind: cp::MeshKind| cp::MeshPlacement {
                kind: kind as i32,
                triangles: Some(triangles.clone()),
                object: "stand-in".into(),
                ..Default::default()
            };
            cp::PartMeshes {
                name: name.into(),
                variant: String::new(),
                state: cp::ShapeState::Fixed as i32,
                meshes: vec![placement(cp::MeshKind::Renderer), placement(cp::MeshKind::MeshCollider)],
            }
        })
        .collect()
}

/// A closed cylinder about KSP's +Y from `bottom` to `top`, triangles facing
/// out.
fn cylinder(r: f64, bottom: f64, top: f64, n: u32) -> nova_proto::control::MeshTriangles {
    let mut vertices = Vec::new();
    for y in [bottom, top] {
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
