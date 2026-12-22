//! Part meshes on the server: KSP's model files read and assembled as KSP's
//! part loader assembles them from a `PART` config, FAR's choice of
//! colliders or renderers, and the catalogue's shapes (plan Decisions 2,
//! 19, 20; aero.md AERO-2, the shape the air sees is the part's own).
//!
//! KSP-free but for the last two tests, which read a real install when
//! there is one at `$KSP_GAMEDATA` or `game/GameData` and pass without
//! checking anything otherwise.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{composing_catalog, shipped_definitions, TestServer, FIXTURE_BOUNDS};
use nova_proto::control as cp;
use nova_aero::geometry::test_shapes::cylinder;
use nova_aero::geometry::{box_mesh, PartShape, V3, MAX_TRIANGLES_PER_PART};
use nova_server::catalog::{Catalog, FIXTURE_MODELS};
use nova_server::meshes::{
    assemble_from_config, choose, placement_from_proto, resolve_report, MeshKind, MeshLibrary, MeshSource, Placement, Resolved, ShapeKey,
    MAX_CACHED_FAILURES, MAX_PLACEMENTS_PER_REPORT, MAX_TRIANGLES_PER_REPORT,
};

fn config(text: &str) -> ksp_cfg::Node {
    let parsed = ksp_cfg::parse(text);
    assert_eq!(parsed.diagnostics, vec![]);
    parsed.root.node("PART").expect("a PART").clone()
}

/// A fixture model, read as the library reads it.
fn fixture_model(name: &str) -> ksp_mu::Model {
    let path = format!("NovaFixture/Models/{name}.mu");
    let (_, bytes) = FIXTURE_MODELS.iter().find(|(p, _)| *p == path).expect("a fixture model");
    ksp_mu::read(bytes).expect("a sound model")
}

fn close3(a: V3, b: V3, tol: f64) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
}

/// Every placement resolved, in order.
fn resolve_all(library: &mut MeshLibrary, placements: &[Placement]) -> Vec<Resolved> {
    placements.iter().map(|p| library.resolve(p).expect("resolves")).collect()
}

fn objects(placements: &[Placement]) -> Vec<(String, MeshKind)> {
    placements.iter().map(|p| (p.object.clone(), p.kind)).collect()
}

/// A scratch GameData directory.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-meshes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture_bytes(name: &str) -> &'static [u8] {
    let path = format!("NovaFixture/Models/{name}.mu");
    FIXTURE_MODELS.iter().find(|(p, _)| *p == path).expect("a fixture model").1
}

// ---- The assembly ----------------------------------------------------------

/// Decision 2 (`PartLoader.CompileModel`): each MODEL node's model goes
/// under `model` (scaled by `rescaleFactor`), or under what `parent` finds
/// from it, at its `position`, `rotation` (Unity's Euler angles) and
/// `scale`; the file's own root transform is not used.
#[test]
fn a_model_node_places_its_model() {
    let part = config(
        "PART
        {
            name = testPart
            rescaleFactor = 2
            MODEL
            {
                model = NovaFixture/Models/radiator
                name = base
            }
            MODEL
            {
                model = NovaFixture/Models/fixtureFin
                parent = base/panel
                position = 1, 0, 0
                rotation = 0, 90, 0
                scale = 2, 1, 1
            }
        }",
    );
    let mut library = MeshLibrary::new(None);
    let (placements, warnings) = assemble_from_config(&part, "Test/Parts", &[], &mut library, None);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        objects(&placements),
        vec![
            ("radiator".to_string(), MeshKind::Renderer),
            ("radiator".to_string(), MeshKind::BoxCollider),
            ("panel".to_string(), MeshKind::Renderer),
            ("fixtureFin".to_string(), MeshKind::Renderer),
            ("fixtureFin".to_string(), MeshKind::MeshCollider),
        ]
    );
    let resolved = resolve_all(&mut library, &placements);

    let radiator = fixture_model("radiator");
    let fin = fixture_model("fixtureFin");
    let panel = &radiator.objects[radiator.objects[0].children[0] as usize];
    assert_eq!(panel.name, "panel");
    assert_eq!(panel.rotation, [0.0, 0.0, 0.0, 1.0], "the fixture's panel is only moved");
    let panel_at = panel.position.map(f64::from);
    let v = |p: [f32; 3]| p.map(f64::from);
    // The part's scale, 2, over everything.
    let in_part = |p: V3| p.map(|c| 2.0 * c);
    // Unity's Quaternion.Euler(0, 90, 0) turns +X to −Z and +Z to +X.
    let turn_y90 = |[x, y, z]: V3| [z, y, -x];
    let fin_in_panel = |p: V3| {
        let [x, y, z] = turn_y90([2.0 * p[0], p[1], p[2]]);
        [x + 1.0, y, z]
    };
    let expect = |mesh: &ksp_mu::Mesh, map: &dyn Fn(V3) -> V3, got: &PartShape| {
        assert_eq!(got.vertices.len(), mesh.vertices.len());
        for (a, b) in mesh.vertices.iter().zip(&got.vertices) {
            assert!(close3(map(v(*a)), *b, 1e-6), "{:?} placed at {b:?}, not {:?}", a, map(v(*a)));
        }
    };
    // The radiator's root is at the origin, whatever its file says.
    expect(radiator.objects[0].mesh.as_ref().unwrap(), &|p| in_part(p), &resolved[0].shape);
    // Its panel where the file puts it under the root.
    let panel_in_part = |p: V3| in_part([p[0] + panel_at[0], p[1] + panel_at[1], p[2] + panel_at[2]]);
    expect(panel.mesh.as_ref().unwrap(), &panel_in_part, &resolved[2].shape);
    // The fin under the panel, at its MODEL node's transform.
    expect(fin.objects[0].mesh.as_ref().unwrap(), &|p| panel_in_part(fin_in_panel(p)), &resolved[3].shape);
    let ksp_mu::ColliderShape::Mesh(collider) = &fin.objects[0].colliders[0].shape else { panic!("the fin's collider is a mesh") };
    // The collider is placed there too and taken as its convex hull (KSP
    // makes every mesh collider convex): each of the hull's vertices is a
    // placed vertex of the collider, and the two span the same box.
    let placed: Vec<V3> = collider.vertices.iter().map(|a| panel_in_part(fin_in_panel(v(*a)))).collect();
    let hull = &resolved[4].shape;
    for b in &hull.vertices {
        assert!(placed.iter().any(|a| close3(*a, *b, 1e-6)), "{b:?} is no vertex of the collider");
    }
    let placed_shape = PartShape { vertices: placed, triangles: collider.triangles.clone() };
    let ((lo, hi), (hlo, hhi)) = (placed_shape.bounds().unwrap(), hull.bounds().unwrap());
    assert!(close3(lo, hlo, 1e-6) && close3(hi, hhi, 1e-6), "{lo:?}..{hi:?} against {hlo:?}..{hhi:?}");
    // The box collider, scaled with the part.
    let ksp_mu::ColliderShape::Box { center, size } = radiator.objects[0].colliders[0].shape else { panic!("a box") };
    let (lo, hi) = resolved[1].shape.bounds().unwrap();
    for i in 0..3 {
        assert!((lo[i] - 2.0 * (center[i] - size[i] / 2.0) as f64).abs() < 1e-6 && (hi[i] - 2.0 * (center[i] + size[i] / 2.0) as f64).abs() < 1e-6);
    }
}

/// Decision 2: with no MODEL node KSP takes the model in the config's own
/// directory, at the origin, scaled by `rescaleFactor` (1.25 by default);
/// with several there, the server takes the first by name and says so.
#[test]
fn the_model_in_the_directory_is_used_without_model_nodes() {
    let gamedata = scratch("directory");
    let dir = gamedata.join("Maker/Parts/thing");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("thing.mu"), fixture_bytes("probeCore")).unwrap();
    std::fs::write(dir.join("thing.cfg"), "PART\n{\n\tname = thing\n}\n").unwrap();
    let part = config("PART\n{\n\tname = thing\n\tmesh = elsewhere.mu\n}\n");

    let mut library = MeshLibrary::new(Some(&gamedata));
    let models = library.models_in("Maker/Parts/thing");
    assert_eq!(models, vec!["Maker/Parts/thing/thing".to_string()]);
    let (placements, warnings) = assemble_from_config(&part, "Maker/Parts/thing", &models, &mut library, None);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(objects(&placements), vec![("probeCore".to_string(), MeshKind::Renderer), ("probeCore".to_string(), MeshKind::MeshCollider)]);
    let resolved = resolve_all(&mut library, &placements);
    let model = fixture_model("probeCore");
    for (a, b) in model.objects[0].mesh.as_ref().unwrap().vertices.iter().zip(&resolved[0].shape.vertices) {
        assert!(close3(a.map(|c| 1.25 * c as f64), *b, 1e-6), "scaled by KSP's default rescaleFactor");
    }

    // A second model in the directory: the first by name, and a warning.
    std::fs::write(dir.join("another.mu"), fixture_bytes("decoupler")).unwrap();
    let models = library.models_in("Maker/Parts/thing");
    assert_eq!(models, vec!["Maker/Parts/thing/another".to_string(), "Maker/Parts/thing/thing".to_string()]);
    let (placements, warnings) = assemble_from_config(&part, "Maker/Parts/thing", &models, &mut library, None);
    assert_eq!(placements[0].source, MeshSource::File { model: "Maker/Parts/thing/another".into(), path: vec![], component: 0 });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("\"thing\"") && warnings[0].contains("2 models"), "{}", warnings[0]);

    // None at all: a warning, and no meshes.
    let (placements, warnings) = assemble_from_config(&part, "Maker/Parts/empty", &[], &mut library, None);
    assert!(placements.is_empty() && warnings.len() == 1, "{warnings:?}");
    let _ = std::fs::remove_dir_all(&gamedata);
}

/// Decision 2, as `Install.TakeOver` sets the prefab: the base variant's
/// objects on or off (each the first of its name), every engine shroud
/// named by `jettisonName` off; an object off leaves out all below it.
#[test]
fn the_base_variant_and_shrouds_are_applied() {
    let models = "
            MODEL
            {
                model = NovaFixture/Models/radiator
            }
            MODEL
            {
                model = NovaFixture/Models/solarPanel
                name = Shroud
            }";
    let variants = "
            MODULE
            {
                name = ModulePartVariants
                baseVariant = Bare
                VARIANT
                {
                    name = Bare
                    GAMEOBJECTS
                    {
                        panel = false
                    }
                }
                VARIANT
                {
                    name = Full
                    GAMEOBJECTS
                    {
                        panel = true
                    }
                }
            }";
    let jettison = "
            MODULE
            {
                name = ModuleJettison
                jettisonName = Fairing, Shroud
            }";
    let mut library = MeshLibrary::new(None);

    // The variant alone: the first `panel` (the radiator's) is off, the
    // solar panel's stays.
    let part = config(&format!("PART\n{{\n name = v\n{models}\n{variants}\n}}"));
    let (placements, warnings) = assemble_from_config(&part, "Test", &[], &mut library, None);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        objects(&placements),
        vec![
            ("radiator".to_string(), MeshKind::Renderer),
            ("radiator".to_string(), MeshKind::BoxCollider),
            ("solarPanel".to_string(), MeshKind::Renderer),
            ("solarPanel".to_string(), MeshKind::BoxCollider),
            ("panel".to_string(), MeshKind::Renderer),
        ]
    );
    let solar_panel = &placements[4];
    assert_eq!(solar_panel.source, MeshSource::File { model: "NovaFixture/Models/solarPanel".into(), path: vec![0], component: 0 });

    // With the shroud off too: the whole solar panel model is gone.
    let part = config(&format!("PART\n{{\n name = v\n{models}\n{variants}\n{jettison}\n}}"));
    let (placements, _) = assemble_from_config(&part, "Test", &[], &mut library, None);
    assert_eq!(objects(&placements), vec![("radiator".to_string(), MeshKind::Renderer), ("radiator".to_string(), MeshKind::BoxCollider)]);

    let panels = |variants: &str, library: &mut MeshLibrary| {
        let part = config(&format!("PART\n{{\n name = v\n{models}\n{variants}\n}}"));
        let (placements, warnings) = assemble_from_config(&part, "Test", &[], library, None);
        assert_eq!(warnings, Vec::<String>::new());
        placements.iter().filter(|p| p.object == "panel").count()
    };
    // `baseVariant` names the second: its objects, the panel on.
    assert_eq!(panels(&variants.replace("baseVariant = Bare", "baseVariant = Full"), &mut library), 2);
    // `baseVariant` names none of them: the first, as `GetVariantIndex`
    // answers 0 (ModulePartVariants.cs 735–760, 1375).
    assert_eq!(panels(&variants.replace("baseVariant = Bare", "baseVariant = Gold"), &mut library), 1);
    // No `baseVariant`: KSP's base variant is the part itself, inserted
    // first with no objects to switch (ModulePartVariants.cs 1392–1394), so
    // nothing is switched, though the first variant would turn the panel off.
    assert_eq!(panels(&variants.replace("baseVariant = Bare", ""), &mut library), 2);
}

/// `ConfigNode.ParseVector3`: commas, spaces or tabs between the numbers;
/// anything but three numbers is zero, with a warning.
#[test]
fn vectors_are_parsed_as_ksp_parses_them() {
    let part = |position: &str| {
        config(&format!("PART\n{{\n name = p\n MODEL\n {{\n  model = NovaFixture/Models/decoupler\n  position = {position}\n }}\n}}"))
    };
    let mut library = MeshLibrary::new(None);
    let model = fixture_model("decoupler");
    let first = model.objects[0].mesh.as_ref().unwrap().vertices[0].map(f64::from);
    for (text, offset, warned) in [("1, 2, 3", [1.0, 2.0, 3.0], false), ("1 2\t3", [1.0, 2.0, 3.0], false), ("1,,2 ,3", [1.0, 2.0, 3.0], false), ("1, 2", [0.0; 3], true), ("1, x, 3", [0.0; 3], true)] {
        let (placements, warnings) = assemble_from_config(&part(text), "Test", &[], &mut library, None);
        assert_eq!(!warnings.is_empty(), warned, "{text:?}: {warnings:?}");
        let r = library.resolve(&placements[0]).unwrap();
        let expect = [first[0] * 1.25 + offset[0] * 1.25, first[1] * 1.25 + offset[1] * 1.25, first[2] * 1.25 + offset[2] * 1.25];
        assert!(close3(r.shape.vertices[0], expect, 1e-6), "{text:?}: {:?} not {expect:?}", r.shape.vertices[0]);
    }
}

/// A MODEL node naming a model there is none of: a warning naming the
/// part, and the rest of the part assembled.
#[test]
fn a_model_that_cannot_be_read_is_left_out_with_a_warning() {
    let part = config("PART\n{\n name = broken\n MODEL\n {\n  model = Nowhere/nothing\n }\n MODEL\n {\n  model = NovaFixture/Models/decoupler\n }\n}");
    let (placements, warnings) = assemble_from_config(&part, "Test", &[], &mut MeshLibrary::new(None), None);
    assert_eq!(placements.len(), 2);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("\"broken\"") && warnings[0].contains("Nowhere/nothing"), "{}", warnings[0]);
}

// ---- FAR's choice ---------------------------------------------------------------

fn resolved(kind: MeshKind, trigger: bool, shape: PartShape) -> Resolved {
    Resolved { kind, layer: 0, trigger, strut: false, shape }
}

/// Decision 2 (study §1.1.3): colliders when they cover the renderers
/// (footprint within 60 %, height within 20 %, centres within 0.3 m),
/// renderers otherwise; a trigger is not a collider.
#[test]
fn far_s_rule_chooses_colliders_that_cover_the_renderers_and_renderers_otherwise() {
    let renderer = resolved(MeshKind::Renderer, false, cylinder(0.625, 2.0, 24));
    let covering = resolved(MeshKind::BoxCollider, false, box_mesh([0.0; 3], [1.25, 2.0, 1.25]));
    let chosen = choose(&[renderer.clone(), covering.clone()]).unwrap();
    assert_eq!(chosen, covering.shape, "a box covering a cylinder: the colliders");

    let short = resolved(MeshKind::BoxCollider, false, box_mesh([0.0; 3], [1.25, 2.0 / 3.0, 1.25]));
    assert_eq!(choose(&[renderer.clone(), short]).unwrap(), renderer.shape, "a collider a third of the height: the renderers");

    let off_centre = resolved(MeshKind::BoxCollider, false, box_mesh([0.0, 0.5, 0.0], [1.25, 2.0, 1.25]));
    assert_eq!(choose(&[renderer.clone(), off_centre]).unwrap(), renderer.shape, "centres 0.5 m apart: the renderers");

    let trigger = Resolved { trigger: true, ..covering.clone() };
    assert_eq!(choose(&[renderer.clone(), trigger]).unwrap(), renderer.shape, "a trigger is not counted");

    // Renderers on TransparentFX are not counted: the colliders alone.
    let fx = Resolved { layer: 1, ..renderer.clone() };
    assert_eq!(choose(&[fx, covering.clone()]).unwrap(), covering.shape);
    assert!(choose(&[]).unwrap().is_empty());
}

/// Decision 19: a part whose chosen meshes exceed the triangle limit is
/// refused, not cut down; the catalogue names it.
#[test]
fn a_part_over_the_triangle_limit_has_no_shape() {
    // Two renderers that fit alone and not together.
    let half = MAX_TRIANGLES_PER_PART / 2 + 1;
    let many = |x: f64| {
        let vertices: Vec<V3> = (0..half).flat_map(|i| [[x, i as f64 * 1e-3, 0.0], [x + 1.0, i as f64 * 1e-3, 0.0], [x, i as f64 * 1e-3, 1.0]]).collect();
        let triangles = (0..half as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        resolved(MeshKind::Renderer, false, PartShape::new(vertices, triangles).unwrap())
    };
    let e = choose(&[many(0.0), many(2.0)]).expect_err("over the limit");
    assert!(e.contains(&format!("{}", 2 * half)), "{e}");
    let mut c = Catalog::builtin().clone();
    let before = c.shape("decoupler", ShapeKey::Fixed).unwrap().clone();
    let e = c.set_part_meshes("decoupler", ShapeKey::Fixed, &[many(0.0), many(2.0)]).expect_err("refused");
    assert!(e.contains("TD-25 Decoupler"), "named by title: {e}");
    assert_eq!(c.shape("decoupler", ShapeKey::Fixed), Some(&before), "nothing changed");
}

// ---- Hostile input (Review Focus 4) ---------------------------------------------

/// No URL leaves GameData, and nothing is read trying.
#[test]
fn urls_cannot_leave_gamedata() {
    let outside = scratch("outside");
    let gamedata = outside.join("GameData");
    std::fs::create_dir_all(&gamedata).unwrap();
    std::fs::write(outside.join("x.mu"), fixture_bytes("decoupler")).unwrap();
    let mut library = MeshLibrary::new(Some(&gamedata));
    for url in ["../x", "/etc/passwd", "a\\b", "a\0b", "", "./../x", "Squad/../../x"] {
        let e = library.model(url).expect_err(url);
        assert!(e.contains("GameData") || e.contains("URL"), "{url:?}: {e}");
    }
    assert!(library.models_in("..").is_empty());
    let _ = std::fs::remove_dir_all(&outside);
}

/// Review Focus 4: a placement that names nothing, a matrix that is
/// singular or not finite, triangles that are not numbers: errors, never a
/// panic.
#[test]
fn bad_placements_are_errors_not_panics() {
    let mut library = MeshLibrary::new(None);
    let file = |path: Vec<u32>, kind: MeshKind, component: u32| Placement {
        strut: false,
        kind,
        source: MeshSource::File { model: "NovaFixture/Models/radiator".into(), path, component },
        to_part: nova_aero::geometry::Affine::IDENTITY,
        layer: 0,
        trigger: false,
        object: "x".into(),
    };
    assert!(library.resolve(&file(vec![7], MeshKind::Renderer, 0)).is_err(), "no such object");
    assert!(library.resolve(&file(vec![], MeshKind::SphereCollider, 0)).is_err(), "no such collider");
    assert!(library.resolve(&file(vec![], MeshKind::BoxCollider, 1)).is_err(), "only one box");
    let mut singular = file(vec![], MeshKind::Renderer, 0);
    singular.to_part.m[0][0] = 0.0;
    singular.to_part.m[1][1] = 0.0;
    assert!(library.resolve(&singular).is_err());
    let mut nan = file(vec![], MeshKind::Renderer, 0);
    nan.to_part.m[2][3] = f64::NAN;
    assert!(library.resolve(&nan).is_err());
    let triangles = Placement {
        source: MeshSource::Triangles(PartShape { vertices: vec![[f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], triangles: vec![[0, 1, 2]] }),
        ..file(vec![], MeshKind::Renderer, 0)
    };
    assert!(library.resolve(&triangles).is_err());
    let out_of_range = Placement {
        source: MeshSource::Triangles(PartShape { vertices: vec![[0.0; 3]], triangles: vec![[0, 1, 2]] }),
        ..file(vec![], MeshKind::Renderer, 0)
    };
    assert!(library.resolve(&out_of_range).is_err());
    // A corrupt file is an error too.
    let gamedata = scratch("corrupt");
    std::fs::write(gamedata.join("bad.mu"), &fixture_bytes("decoupler")[..100]).unwrap();
    assert!(MeshLibrary::new(Some(&gamedata)).model("bad").is_err());
    // A directory named like a model is not one.
    std::fs::create_dir_all(gamedata.join("dir.mu")).unwrap();
    assert!(MeshLibrary::new(Some(&gamedata)).model("dir").unwrap_err().contains("not a file"));
    // Only a lower-case `.mu` is a model, as KSP's GameDatabase has it.
    std::fs::write(gamedata.join("upper.MU"), fixture_bytes("decoupler")).unwrap();
    std::fs::write(gamedata.join("lower.mu"), fixture_bytes("decoupler")).unwrap();
    std::fs::create_dir_all(gamedata.join("sub")).unwrap();
    std::fs::rename(gamedata.join("upper.MU"), gamedata.join("sub/upper.MU")).unwrap();
    std::fs::rename(gamedata.join("lower.mu"), gamedata.join("sub/lower.mu")).unwrap();
    assert_eq!(MeshLibrary::new(Some(&gamedata)).models_in("sub"), vec!["sub/lower".to_string()]);
    let _ = std::fs::remove_dir_all(&gamedata);
}

/// Review Focus 4, Task 9's review: a peer names the URLs, so the failed
/// reads a library remembers are capped; past the cap a failure is still
/// a failure, only not remembered.
#[test]
fn a_peer_cannot_grow_the_library_without_bound() {
    let mut library = MeshLibrary::new(None);
    for i in 0..MAX_CACHED_FAILURES + 100 {
        assert!(library.model(&format!("Nowhere/model{i}")).is_err());
    }
    assert_eq!(library.cached_failures(), MAX_CACHED_FAILURES);
    assert!(library.model("Nowhere/model0").is_err(), "a remembered failure");
    assert!(library.model(&format!("Nowhere/model{}", MAX_CACHED_FAILURES + 50)).is_err(), "a failure past the cap");
    assert_eq!(library.cached_failures(), MAX_CACHED_FAILURES);
    // A URL outside GameData is refused before the cache: never remembered.
    let mut library = MeshLibrary::new(None);
    assert!(library.model("../x").is_err());
    assert_eq!(library.cached_failures(), 0);
    // A model that can be read still is.
    assert!(library.model("NovaFixture/Models/decoupler").is_ok());
}

// ---- KSP's report (Decision 20) ---------------------------------------------------

/// The path of the first object of a fixture model that has a renderer.
fn renderer_path(name: &str) -> Vec<u32> {
    let model = fixture_model(name);
    let index = model.objects.iter().position(|o| o.mesh.is_some()).expect("a renderer");
    model.path(index as u32)
}

/// Rows of a 3×4 map: scaled by 2 about the part's origin, then moved.
const TO_PART: [f64; 12] = [2.0, 0.0, 0.0, 0.1, 0.0, 2.0, 0.0, -0.2, 0.0, 0.0, 2.0, 0.3];

fn file_placement(model: &str, path: Vec<u32>) -> cp::MeshPlacement {
    cp::MeshPlacement {
        strut: false,
        kind: cp::MeshKind::Renderer as i32,
        model: model.into(),
        path,
        component: 0,
        to_part: TO_PART.to_vec(),
        object: "body".into(),
        ..Default::default()
    }
}

/// Decision 20: every file placement the library can read becomes its
/// triangles in the part's axes, what `resolve` gives (as `float`, the
/// protocol's type), with no model and no matrix; one it cannot read (a
/// URL that leaves GameData, a model it lacks) stays a reference, and a URL
/// outside GameData is not even tried.
#[test]
fn resolve_report_turns_files_into_triangles() {
    let mut library = MeshLibrary::new(None);
    let good = file_placement("NovaFixture/Models/decoupler", renderer_path("decoupler"));
    let outside = file_placement("NovaFixture/../NovaFixture/Models/decoupler", renderer_path("decoupler"));
    let missing = file_placement("NovaFixture/Models/noSuchModel", vec![]);
    let given = cp::MeshPlacement {
        strut: false,
        kind: cp::MeshKind::BoxCollider as i32,
        triangles: Some(cp::MeshTriangles { vertices: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: vec![0, 1, 2] }),
        ..Default::default()
    };
    let mut report = cp::ReportPartGeometry {
        parts: vec![],
        meshes: vec![cp::PartMeshes {
            name: "decoupler".into(),
            variant: String::new(),
            state: cp::ShapeState::Fixed as i32,
            meshes: vec![good.clone(), outside.clone(), missing.clone(), given.clone()],
        }],
    };
    resolve_report(&mut library, &mut report);
    let after = &report.meshes[0].meshes;

    let expected = library.resolve(&placement_from_proto(&good).unwrap()).unwrap().shape;
    assert!(!expected.is_empty());
    let t = after[0].triangles.as_ref().expect("resolved to triangles");
    let vertices: Vec<f32> = expected.vertices.iter().flat_map(|v| v.map(|c| c as f32)).collect();
    let indices: Vec<u32> = expected.triangles.iter().flatten().copied().collect();
    assert_eq!((&t.vertices, &t.indices), (&vertices, &indices));
    assert!(after[0].model.is_empty() && after[0].to_part.is_empty());
    assert_eq!((after[0].kind, &after[0].object), (good.kind, &good.object));
    // What the core then reads is a sound triangles placement.
    assert!(matches!(placement_from_proto(&after[0]).unwrap().source, MeshSource::Triangles(_)));

    assert_eq!(after[1], outside, "a URL leaving GameData stays a reference");
    assert_eq!(after[2], missing, "a model the library lacks stays a reference");
    assert_eq!(after[3], given, "triangles stay as they were");
    // Only the missing model was tried and failed; the URL outside
    // GameData was refused by its words.
    assert_eq!(library.cached_failures(), 1);
}

/// A report of `parts` parts, each naming the fixture model `model` in all
/// of its 256 placements.
fn flood(model: &str, parts: usize) -> cp::ReportPartGeometry {
    let placement = file_placement(&format!("NovaFixture/Models/{model}"), renderer_path(model));
    let part = cp::PartMeshes {
        name: "x".into(),
        variant: String::new(),
        state: cp::ShapeState::Fixed as i32,
        meshes: vec![placement; nova_server::meshes::MAX_MESHES_PER_PART],
    };
    cp::ReportPartGeometry { parts: vec![], meshes: vec![part; parts] }
}

/// How many placements were resolved, checking that they come first and
/// everything after them is still a file reference.
fn resolved_prefix(report: &cp::ReportPartGeometry) -> usize {
    let all: Vec<&cp::MeshPlacement> = report.meshes.iter().flat_map(|p| &p.meshes).collect();
    let n = all.iter().take_while(|m| m.triangles.is_some()).count();
    assert!(all[n..].iter().all(|m| m.triangles.is_none() && !m.model.is_empty()), "the rest stay references");
    n
}

/// Review Focus 4: a peer cannot make the server's one thread place a
/// mesh without end. Each placement's triangles are counted before they
/// are placed, and resolving stops once the report's budget is spent; the
/// rest stay references (the core asks KSP for them).
#[test]
fn a_report_resolves_no_more_than_its_triangle_budget() {
    let model = fixture_model("boosterEngine");
    let per = model.object(&renderer_path("boosterEngine")).unwrap().1.mesh.as_ref().unwrap().triangles.len();
    let fits = MAX_TRIANGLES_PER_REPORT / per;
    assert!(fits < MAX_PLACEMENTS_PER_REPORT, "the budget, not the placement cap, is what stops it");
    let mut report = flood("boosterEngine", 64);
    let started = std::time::Instant::now();
    resolve_report(&mut MeshLibrary::new(None), &mut report);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "took {:?}", started.elapsed());
    assert_eq!(resolved_prefix(&report), fits);
}

/// Review Focus 4: at most `MAX_PLACEMENTS_PER_REPORT` file placements of
/// a report are looked at, however small their meshes.
#[test]
fn a_report_looks_at_no_more_than_its_placement_cap() {
    let mut report = flood("fixtureFin", MAX_PLACEMENTS_PER_REPORT / nova_server::meshes::MAX_MESHES_PER_PART + 8);
    resolve_report(&mut MeshLibrary::new(None), &mut report);
    assert_eq!(resolved_prefix(&report), MAX_PLACEMENTS_PER_REPORT);
}

/// The network layer resolves KSP's report before the core sees it: a
/// real server asks with `SendMeshes` for the placement whose model it
/// cannot read, and only for that one.
#[test]
fn the_server_asks_only_for_meshes_it_cannot_read() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let report = cp::ReportPartGeometry {
        parts: vec![],
        meshes: vec![cp::PartMeshes {
            name: "boosterTank".into(),
            variant: String::new(),
            state: cp::ShapeState::Fixed as i32,
            meshes: vec![
                file_placement("NovaFixture/Models/boosterTank", renderer_path("boosterTank")),
                file_placement("NovaFixture/Models/noSuchModel", vec![]),
            ],
        }],
    };
    c.command_ok(cp::command::Op::ReportPartGeometry(report)).expect("accepted");
    let wanted = cp::MeshWanted { part: "boosterTank".into(), state: cp::ShapeState::Fixed as i32, mesh: 1 };
    assert_eq!(c.send_meshes, vec![cp::SendMeshes { wanted: vec![wanted] }]);
}

// ---- The catalogue ----------------------------------------------------------------

/// Every fixture part has a shape from its model, and the five that KSP is
/// made to report nodes for in tests (`common::FIXTURE_BOUNDS`) have their
/// nodes on their shape's bounds.
#[test]
fn every_fixture_part_has_a_shape() {
    // The compiled-in models are the directory's.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/GameData/NovaFixture/Models");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    on_disk.sort();
    let listed: Vec<String> = FIXTURE_MODELS.iter().map(|(p, _)| p.trim_start_matches("NovaFixture/Models/").to_string()).collect();
    assert_eq!(listed, on_disk, "FIXTURE_MODELS in catalog.rs lists every model of fixtures/GameData/NovaFixture/Models");
    for (path, bytes) in FIXTURE_MODELS {
        assert_eq!(std::fs::read(dir.join(path.trim_start_matches("NovaFixture/Models/"))).unwrap(), *bytes);
    }

    let c = Catalog::builtin();
    assert_eq!(c.warnings(), &[] as &[String]);
    for part in c.parts() {
        let shape = c.shape(&part.name, ShapeKey::Fixed).unwrap_or_else(|| panic!("{} has a shape", part.name));
        assert!(!shape.is_empty());
        assert!(Arc::ptr_eq(shape, c.shape(&part.name, ShapeKey::Extended).unwrap()), "no other state: the fixed one");
    }
    // Every fixture part that has attach nodes anywhere: the built-in
    // catalogue gives none (no KSP, nothing extracted for the fixture), and
    // the tests' stand-in for KSP's report gives stack nodes to the five of
    // `FIXTURE_BOUNDS` and the crew pod (`common::composing_catalog`). Its surface node is
    // left out: it is made up at the part's origin, inside the part, where
    // KSP's would be on its skin.
    assert!(c.parts().all(|p| p.attach_nodes.is_empty() && p.surface_node.is_none()));
    let c = composing_catalog(1);
    let mut with_nodes = Vec::new();
    for part in c.parts().filter(|p| p.shape.is_none() && !p.attach_nodes.is_empty()) {
        let (lo, hi) = c.shape(&part.name, ShapeKey::Fixed).expect("a shape").bounds().unwrap();
        for node in &part.attach_nodes {
            let p = node.position;
            let inside = (0..3).all(|i| p[i] >= lo[i] - 0.01 && p[i] <= hi[i] + 0.01);
            let on_face = (0..3).any(|i| (p[i] - lo[i]).abs() <= 0.01 || (p[i] - hi[i]).abs() <= 0.01);
            assert!(inside && on_face, "{}'s node {} at {p:?} is not on its bounds {lo:?}..{hi:?}", part.name, node.id);
        }
        with_nodes.push(part.name.clone());
    }
    // `composing_catalog` gives the crew pod nodes too.
    let mut expected: Vec<String> = FIXTURE_BOUNDS.iter().map(|(n, _, _)| n.to_string()).chain(["crewPod".to_string()]).collect();
    expected.sort();
    assert_eq!(with_nodes, expected);
}

/// What KSP reports of a part's meshes replaces what its config
/// assembles, for that state; a state with no shape falls back to `Fixed`.
#[test]
fn reported_meshes_replace_the_configs() {
    let mut c = Catalog::builtin().clone();
    let cube = resolved(MeshKind::Renderer, false, box_mesh([0.0; 3], [1.0; 3]));
    assert!(!c.set_part_meshes("noSuchPart", ShapeKey::Fixed, std::slice::from_ref(&cube)).unwrap());
    let fixed = c.shape("decoupler", ShapeKey::Fixed).unwrap().clone();
    assert!(c.set_part_meshes("decoupler", ShapeKey::Extended, std::slice::from_ref(&cube)).unwrap());
    assert_eq!(**c.shape("decoupler", ShapeKey::Extended).unwrap(), cube.shape);
    assert_eq!(c.shape("decoupler", ShapeKey::Folded).unwrap(), &fixed);
    // A state KSP's report left empty has no shape, not the `Fixed` one; a
    // state never reported still falls back to it.
    assert!(c.set_part_meshes("decoupler", ShapeKey::Extended, &[]).unwrap());
    assert!(c.shape("decoupler", ShapeKey::Extended).is_none());
    assert_eq!(c.shape("decoupler", ShapeKey::Folded).unwrap(), &fixed);
    assert!(c.set_part_meshes("decoupler", ShapeKey::Fixed, &[]).unwrap());
    assert!(c.shape("decoupler", ShapeKey::Fixed).is_none(), "KSP has no mesh for it: no shape, not the config's");
}

// ---- A real install ----------------------------------------------------------------

fn stock_gamedata() -> Option<PathBuf> {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if dir.join("Squad").is_dir() {
        Some(dir)
    } else {
        eprintln!("no KSP install at {}: stock mesh tests skipped", dir.display());
        None
    }
}

fn stock_catalog(gamedata: &Path) -> Catalog {
    Catalog::from_dirs(Some(gamedata), &[shipped_definitions()])
}

/// Every stock part Nova has a design for assembles from its config into a
/// shape, within Decision 19's limit with room to spare.
#[test]
fn every_defined_stock_part_assembles() {
    let Some(gamedata) = stock_gamedata() else { return };
    let c = stock_catalog(&gamedata);
    for w in c.warnings() {
        assert!(w.contains("/Parts/Restock/") || w.contains("/Parts/Nova/"), "{w}");
    }
    let stock: Vec<_> = c.parts().filter(|p| p.file.contains("Parts/Stock/")).collect();
    assert!(stock.len() > 100, "{} stock parts", stock.len());
    let mut largest = (0, String::new());
    for part in &stock {
        let shape = c.shape(&part.name, ShapeKey::Fixed).unwrap_or_else(|| panic!("{} has no shape", part.name));
        assert!(!shape.is_empty(), "{}", part.name);
        largest = largest.max((shape.triangles.len(), part.name.clone()));
    }
    println!("the largest defined stock part: {} with {} triangles", largest.1, largest.0);
    assert!(largest.0 <= MAX_TRIANGLES_PER_PART / 2, "{largest:?}");
}

/// The FL-T400 is 1.25 m across: its renderer spans ±0.625 m in x and z
/// within 2 %. Its shape is its collider (FAR's rule: the collider covers
/// the renderer), a twelve-sided prism inscribed in that circle with
/// corners 15° off the axes, so it spans ±0.625·cos 15° (the brief's 2 %
/// on the shape itself does not hold for stock's own collider).
#[test]
fn the_slice_parts_have_their_size() {
    let Some(gamedata) = stock_gamedata() else { return };
    let c = stock_catalog(&gamedata);
    let (lo, hi) = c.shape("fuelTank", ShapeKey::Fixed).expect("the FL-T400 has a shape").bounds().unwrap();
    let inscribed = 0.625 * 15f64.to_radians().cos();
    for i in [0, 2] {
        assert!((lo[i] + inscribed).abs() <= 1e-3 && (hi[i] - inscribed).abs() <= 1e-3, "{lo:?}..{hi:?}");
    }

    let dir = "Squad/Parts/FuelTank/Size1_Tanks";
    let text = std::fs::read_to_string(gamedata.join(dir).join("fuelTankT400.cfg")).unwrap();
    let part = ksp_cfg::parse(&text).root.node("PART").unwrap().clone();
    let mut library = MeshLibrary::new(Some(&gamedata));
    let (placements, warnings) = assemble_from_config(&part, dir, &library.models_in(dir), &mut library, None);
    assert_eq!(warnings, Vec::<String>::new());
    let renderers: Vec<Resolved> =
        resolve_all(&mut library, &placements).into_iter().filter(|r| r.kind == MeshKind::Renderer).collect();
    let mut all = PartShape::default();
    for r in &renderers {
        all.append(&r.shape, &nova_aero::geometry::Affine::IDENTITY).unwrap();
    }
    let (lo, hi) = all.bounds().unwrap();
    for i in [0, 2] {
        assert!((lo[i] + 0.625).abs() <= 0.0125 && (hi[i] - 0.625).abs() <= 0.0125, "{lo:?}..{hi:?}");
    }
}


/// Decision 14: a parachute's canopy is a term of the model, not a shape.
/// The fixture chute's model has a `canopy` object, a disc of the canopy's
/// area above the pack, which its definition names (`canopy_transform`);
/// the config's assembly leaves it out, and the part's shape is the pack.
#[test]
fn a_parachute_s_canopy_is_not_its_shape() {
    let part = config(
        "PART
        {
            name = fixtureChute
            rescaleFactor = 1
            MODEL
            {
                model = NovaFixture/Models/fixtureChute
            }
        }",
    );
    let mut library = MeshLibrary::new(None);
    let (all, warnings) = assemble_from_config(&part, "Test", &[], &mut library, None);
    assert_eq!(warnings, Vec::<String>::new());
    assert!(all.iter().any(|p| p.object == "canopy"), "the model has a canopy: {:?}", objects(&all));
    let (placements, warnings) = assemble_from_config(&part, "Test", &[], &mut library, Some("canopy"));
    assert_eq!(warnings, Vec::<String>::new());
    assert!(!placements.is_empty());
    assert!(placements.iter().all(|p| p.object != "canopy"), "no mesh of the canopy: {:?}", objects(&placements));

    // What the catalogue holds as the part's shape is the pack: inside the
    // canopy's radius by far.
    let c = Catalog::builtin();
    let chute = c.part("fixtureChute").unwrap();
    assert_eq!(chute.parachute.as_ref().unwrap().canopy_transform, "canopy");
    let canopy_radius = (chute.parachute.as_ref().unwrap().canopy_area_m2 / std::f64::consts::PI).sqrt();
    let (lo, hi) = c.shape("fixtureChute", ShapeKey::Fixed).expect("the pack's shape").bounds().unwrap();
    for i in 0..3 {
        assert!(lo[i] > -canopy_radius / 2.0 && hi[i] < canopy_radius / 2.0, "{lo:?}..{hi:?} holds no canopy");
    }
}

/// The largest cross-section of `shape` across Y, voxelised alone on a
/// controlled vessel's budget, over the disc its Y-wise bounds span.
fn fill_of_disc(shape: &PartShape) -> f64 {
    use nova_aero::voxel::{exposure, voxelise, VoxelPart};
    let grid = voxelise(&[VoxelPart { index: 0, pose: nova_aero::geometry::Pose::IDENTITY, shape }], 250_000);
    let s = nova_aero::sections::sections(&grid, &exposure(&grid, 1), 1);
    let (lo, hi) = shape.bounds().unwrap();
    let r = ((hi[0] - lo[0]).max(hi[2] - lo[2])) / 2.0;
    s.max_area_m2 / (std::f64::consts::PI * r * r)
}

/// AERO-3: a mesh collider is the convex solid it bounds, as KSP (which
/// makes every one convex) and PhysX take it. A twelve-sided wall with no
/// end caps, given as a collider, voxelises solid: its section fills the
/// twelve-gon inscribed in its disc (0.955 of it), not a shell the air
/// floods through its open ends.
#[test]
fn an_open_mesh_collider_is_the_solid_it_bounds() {
    let (r, len, sides) = (0.625f64, 1.875, 12usize);
    let mut wall = PartShape::default();
    let at = |k: usize, y: f64| {
        let a = 2.0 * std::f64::consts::PI * (k % sides) as f64 / sides as f64;
        [r * a.cos(), y, r * a.sin()]
    };
    for k in 0..sides {
        let v = wall.vertices.len() as u32;
        wall.vertices.extend([at(k, 0.0), at(k + 1, 0.0), at(k + 1, len), at(k, len)]);
        wall.triangles.extend([[v, v + 2, v + 1], [v, v + 3, v + 2]]);
    }
    let placement = Placement {
        strut: false,
        kind: MeshKind::MeshCollider,
        source: MeshSource::Triangles(wall.clone()),
        to_part: nova_aero::geometry::Affine::IDENTITY,
        layer: 0,
        trigger: false,
        object: "wall".into(),
    };
    let collider = nova_server::meshes::resolve_given(&placement).unwrap();
    let twelve_gon = 0.5 * sides as f64 * (2.0 * std::f64::consts::PI / sides as f64).sin() / std::f64::consts::PI;
    let fill = fill_of_disc(&collider.shape);
    assert!((fill - twelve_gon).abs() < 0.03, "collider fills {fill} of its disc, against {twelve_gon}");
    // A renderer is taken as it is: the open wall is a shell.
    let shell = nova_server::meshes::resolve_given(&Placement { kind: MeshKind::Renderer, ..placement }).unwrap();
    assert!(fill_of_disc(&shell.shape) < 0.2);
}

/// AERO-3: stock's parts whose shape is a mesh collider open at its ends
/// (the Mk1 pod, the S3-3600 and S3-7200 tanks) fill their disc as their
/// renderers do.
#[test]
fn stock_open_colliders_fill_their_disc_as_their_renderers_do() {
    let Some(gamedata) = stock_gamedata() else { return };
    let mut library = MeshLibrary::new(Some(&gamedata));
    for (dir, file) in [
        ("Squad/Parts/Command/mk1pod_v2", "mk1Pod_v2.cfg"),
        ("Squad/Parts/FuelTank/Size3Tanks", "medium.cfg"),
        ("Squad/Parts/FuelTank/Size3Tanks", "large.cfg"),
    ] {
        let text = std::fs::read_to_string(gamedata.join(dir).join(file)).unwrap();
        let part = ksp_cfg::parse(&text).root.node("PART").unwrap().clone();
        let (placements, _) = assemble_from_config(&part, dir, &library.models_in(dir), &mut library, None);
        let resolved = resolve_all(&mut library, &placements);
        let shape = choose(&resolved).unwrap();
        let mut renderers = PartShape::default();
        for r in resolved.iter().filter(|r| r.kind == MeshKind::Renderer) {
            renderers.append(&r.shape, &nova_aero::geometry::Affine::IDENTITY).unwrap();
        }
        let (ours, theirs) = (fill_of_disc(&shape), fill_of_disc(&renderers));
        println!("{file}: the shape fills {ours} of its disc, the renderers {theirs}");
        assert!(ours >= 0.9 * theirs && ours > 0.5, "{file}: {ours} against the renderers' {theirs}");
    }
}

/// A stock part's shape by name, from its config in a real install.
fn stock_part(files: &[ksp_cfg::File], library: &mut MeshLibrary, name: &str) -> PartShape {
    for f in files.iter().filter(|f| !f.path.contains("zDeprecated")) {
        for node in f.parsed.root.nodes_named("PART") {
            if node.get("name").map(str::trim) == Some(name) {
                let dir = f.path.rsplit_once('/').map_or("", |(d, _)| d);
                let (placements, _) = assemble_from_config(node, dir, &library.models_in(dir), library, None);
                return choose(&resolve_all(library, &placements)).unwrap();
            }
        }
    }
    panic!("no part {name}");
}

/// FAR's base critical Mach by fineness (study §3.6), restated.
fn far_table(fr: f64) -> f64 {
    if fr <= 1.5 {
        0.285
    } else if fr <= 3.0 {
        0.33 * fr - 0.21
    } else if fr <= 4.0 {
        0.07 * fr + 0.57
    } else if fr <= 6.0 {
        0.025 * fr + 0.75
    } else if fr <= 10.0 {
        0.00625 * fr + 0.8625
    } else {
        0.925
    }
}

/// AERO-1: the stock part that fairs a step is the fix, and costs nothing;
/// a blunt top is a mistake, and costs. Stock's nose cones on their tanks
/// and its fairing adapters (narrow end forward, under a long cone) begin
/// their drag rise at FAR's table value for their fineness; a flat-topped
/// tank and a probe core sitting on one well before it, an unfaired step to
/// twice the size and the FL-A5 (a turn of about 60°) before it. Stacked top to bottom by their meshes' bounds, on a
/// controlled vessel's budget.
#[test]
fn stock_nose_cones_and_adapters_are_forgiven_and_blunt_tops_are_not() {
    use nova_aero::geometry::{revolve, Pose};
    use nova_aero::sections::{critical_mach, sections};
    use nova_aero::voxel::{exposure, voxelise, VoxelPart};
    let Some(gamedata) = stock_gamedata() else { return };
    let files = ksp_cfg::read_gamedata(&gamedata).unwrap();
    let mut library = MeshLibrary::new(Some(&gamedata));
    let of_table = |names: &[&str], library: &mut MeshLibrary| {
        let mut placed: Vec<(PartShape, Pose)> = Vec::new();
        let mut top = 0.0;
        for n in names {
            let shape = match n.strip_prefix("cone:") {
                // A cone four diameters long, `r` at its base.
                Some(r) => {
                    let r: f64 = r.parse().unwrap();
                    revolve(&[(r, 0.0), (0.0, 8.0 * r)], 48)
                }
                None => stock_part(&files, library, n),
            };
            let (lo, hi) = shape.bounds().unwrap();
            placed.push((shape, Pose { position: [0.0, top - hi[1], 0.0], ..Pose::IDENTITY }));
            top -= hi[1] - lo[1];
        }
        let parts: Vec<VoxelPart> = placed.iter().enumerate().map(|(index, (shape, pose))| VoxelPart { index, pose: *pose, shape }).collect();
        let grid = voxelise(&parts, 250_000);
        let s = sections(&grid, &exposure(&grid, parts.len()), 1);
        let fr = s.length_m / (2.0 * (s.max_area_m2 / std::f64::consts::PI).sqrt());
        critical_mach(&s, true) / far_table(fr)
    };
    let forgiven: [&[&str]; 10] = [
        &["noseCone", "fuelTank", "fuelTank"],
        &["pointyNoseConeA", "fuelTank", "fuelTank"],
        &["pointyNoseConeB", "fuelTank", "fuelTank"],
        &["standardNoseCone", "miniFuelTank", "miniFuelTank", "miniFuelTank"],
        &["avionicsNoseCone", "miniFuelTank", "miniFuelTank", "miniFuelTank"],
        &["rocketNoseCone_v3", "Rockomax32_BW"],
        &["rocketNoseConeSize3", "Size3LargeTank"],
        &["cone:0.625", "fuelTank", "adapterSize2-Size1", "Rockomax32_BW"],
        &["cone:0.625", "fuelTank", "adapterSize2-Size1Slant", "Rockomax32_BW"],
        &["cone:0.3125", "miniFuelTank", "miniFuelTank", "adapterSmallMiniTall", "fuelTank", "fuelTank"],
    ];
    for names in forgiven {
        let r = of_table(names, &mut library);
        println!("{names:?}: {r} of FAR's table");
        assert!(r >= 0.999, "{names:?}: {r}");
    }
    // A flat top or a probe core on a tank: a whole face. An unfaired step
    // to twice the size, or the FL-A5 (a turn of about 60° in 0.16 m): three
    // quarters of one.
    let blunt: [(&[&str], f64); 6] = [
        (&["fuelTank", "fuelTank"], 0.8),
        (&["probeCoreOcto2_v2", "fuelTank", "fuelTank"], 0.8),
        (&["probeCoreOcto_v2", "fuelTank", "fuelTank"], 0.8),
        (&["probeCoreHex_v2", "fuelTank", "fuelTank"], 0.8),
        (&["cone:0.625", "fuelTank", "Rockomax32_BW"], 0.92),
        (&["cone:0.3125", "miniFuelTank", "miniFuelTank", "adapterSmallMiniShort", "fuelTank", "fuelTank"], 0.92),
    ];
    for (names, most) in blunt {
        let r = of_table(names, &mut library);
        println!("{names:?}: {r} of FAR's table");
        assert!(r <= most, "{names:?}: {r}");
    }
}
