//! The black box (docs/superpowers/specs/2026-12-19-black-box-design.md):
//! a catalogue gives the sources it was built from, and the catalogue
//! rebuilt from them is the same catalogue.

mod common;

use nova_proto::control as cp;
use nova_server::catalog::Catalog;

use common::session::Session;

/// The catalogue rebuilt from `c`'s sources, after a round trip through
/// the journal's encoding.
fn rebuilt(c: &Catalog) -> Catalog {
    use prost::Message;
    let bytes = c.sources().encode_to_vec();
    let sources = nova_server::journal::pj::CatalogSources::decode(bytes.as_slice()).expect("the sources decode");
    Catalog::from_sources_journal(&sources).expect("the catalogue rebuilds")
}

fn assert_rebuilds(c: &Catalog) {
    let again = rebuilt(c);
    assert_eq!(format!("{again:?}"), format!("{c:?}"));
    // And what it was built from is the same again.
    assert_eq!(again.sources(), c.sources());
}

#[test]
fn builtin_catalog_rebuilds() {
    assert_rebuilds(Catalog::builtin());
}

#[test]
fn stock_catalog_rebuilds() {
    assert_rebuilds(&common::stock_catalog());
}

/// KSP's body table in outline: a sun and one planet.
fn bodies() -> Vec<cp::BodyDef> {
    let body = |index: u32, name: &str, parent: i32| cp::BodyDef {
        index,
        name: name.into(),
        parent,
        mu: 3.5316e12,
        radius: 600_000.0,
        soi_radius: if parent < 0 { f64::INFINITY } else { 84_159_286.0 },
        rotates: true,
        rotation_period: 21_549.425,
        orbit: (parent >= 0).then(|| cp::Orbit { body: parent as u32, semi_major_axis: 13_599_840_256.0, ..Default::default() }),
        ocean: Some(parent >= 0),
        highest_terrain_m: Some(if parent >= 0 { 6_767.0 } else { 0.0 }),
        ..Default::default()
    };
    vec![body(0, "Sun", -1), body(1, "Kerbin", 0)]
}

/// A catalogue changed by KSP's reports: an install, then the geometry of
/// an engine (its actuators and its meshes, one given as triangles and one
/// as a file reference the server asks for).
#[test]
fn reported_catalog_rebuilds() {
    let mut s = Session::new("journal-catalog-reported", common::stock_catalog());
    let site = cp::LaunchSite { name: "LaunchPad".into(), body: 1, latitude: -0.0972, longitude: -74.5577, altitude: 70.0 };
    s.command(cp::command::Op::ReportInstall(cp::ReportInstall {
        parts: common::loaded_parts(&common::stock_shaped_gamedata()),
        bodies: bodies(),
        launch_sites: vec![site],
    }));
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let cube = nova_aero::geometry::box_mesh([0.0; 3], [1.0, 2.0, 1.0]);
    let triangles = cp::MeshTriangles {
        vertices: cube.vertices.iter().flat_map(|v| v.map(|c| c as f32)).collect(),
        indices: cube.triangles.iter().flatten().copied().collect(),
    };
    s.command(cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry {
        parts: vec![cp::PartGeometry {
            name: "liquidEngine3.v2".into(),
            thrusts: vec![cp::Nozzle { position: v(0.0, -0.5, 0.0), direction: v(0.0, -1.0, 0.0) }],
            ..Default::default()
        }],
        meshes: vec![
            cp::PartMeshes {
                name: "fuelTank".into(),
                variant: String::new(),
                state: cp::ShapeState::Fixed as i32,
                meshes: vec![cp::MeshPlacement {
                    kind: cp::MeshKind::Renderer as i32,
                    triangles: Some(triangles),
                    object: "body".into(),
                    ..Default::default()
                }],
            },
            cp::PartMeshes {
                name: "liquidEngine3.v2".into(),
                variant: String::new(),
                state: cp::ShapeState::Fixed as i32,
                meshes: vec![cp::MeshPlacement {
                    kind: cp::MeshKind::Renderer as i32,
                    model: "Squad/Parts/Engine/liquidEngine48-7S/model".into(),
                    to_part: vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                    object: "nozzle".into(),
                    ..Default::default()
                }],
            },
        ],
    }));
    let c = s.core.catalog();
    assert!(c.reported(), "the install was taken");
    assert!(c.shape_reported("fuelTank", nova_server::meshes::ShapeKey::Fixed), "the tank's meshes were taken");
    assert_rebuilds(c);
}
