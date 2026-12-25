//! Changes to the ground the server makes (`nova_server::ground_edits`):
//! what they do to the vessels on it, that they are the world's, and that
//! the client is told of them.

mod common;

use std::sync::Arc;

use common::made::{data_dir, height, in_cave, level, set_beside, Rig, LEVEL};
use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_proto::control::command::Op;
use nova_proto::control::dev_terrain_edit::Shape;
use nova_server::made_ground::surface_height;
use nova_server::trajectory::PatchEnd;
use nova_server::world::{Kinematics, Situation};
use nova_terrain::{Edit, Planet, Terrain};

fn crater(radius_m: f64, depth_m: f64) -> Shape {
    Shape::Crater(cp::TerrainCrater { radius_m, depth_m })
}

fn mound(radius_m: f64, height_m: f64) -> Shape {
    Shape::Mound(cp::TerrainMound { radius_m, height_m })
}

fn flatten(radius_m: f64, height_m: f64) -> Shape {
    Shape::Flatten(cp::TerrainFlatten { radius_m, height_m })
}

fn edit(body: u32, (latitude, longitude): (f64, f64), shape: Shape) -> Op {
    Op::DevTerrainEdit(cp::DevTerrainEdit { body, latitude, longitude, shape: Some(shape) })
}

fn direction((lat, lon): (f64, f64)) -> V3 {
    V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin())
}

fn changes(rig: &Rig) -> usize {
    rig.core.world().terrain_edits.values().map(Vec::len).sum()
}

/// The tick by which every change the client was last told of is there.
fn due(rig: &Rig) -> u64 {
    rig.lists.last().expect("the client was told").edits.iter().map(|e| e.tick).max().unwrap_or(0)
}

/// Tick until every change asked for is there; how many ticks it took.
fn arrive(rig: &mut Rig) -> u64 {
    let due = due(rig);
    let from = rig.core.tick();
    while rig.core.tick() < due {
        rig.tick();
    }
    due.saturating_sub(from)
}

/// The changes a list tells of, by body.
fn told(list: &cp::TerrainEdits) -> Vec<(u32, Edit)> {
    list.edits.iter().map(|e| (e.body, Edit::from_bytes(&e.edit).expect("an edit"))).collect()
}

fn there(rig: &Rig) -> Vec<(u32, Edit)> {
    rig.core.world().terrain_edits.iter().flat_map(|(b, e)| e.iter().map(|e| (*b, *e))).collect()
}

fn scene(rig: &mut Rig, scene: cp::Scene) {
    rig.command(Op::RequestScene(cp::RequestScene { scene: scene as i32 }));
}

fn ticks(rig: &mut Rig, n: usize) {
    for _ in 0..n {
        rig.tick();
    }
}

/// `craft` at rest on level ground of the Mun: it, the Mun, and where.
fn standing(rig: &mut Rig, craft: &str) -> (u32, u32, (f64, f64)) {
    standing_near(rig, craft, (0.3, 0.7))
}

fn standing_near(rig: &mut Rig, craft: &str, (lat, lon): (f64, f64)) -> (u32, u32, (f64, f64)) {
    let mun = rig.body("Mun").id.0;
    let at = level(&rig.terrain(mun), lat, lon);
    let v = rig.landed(craft, mun, at.0, at.1);
    ticks(rig, 500);
    assert!(rig.core.world().vessels[&v].landed());
    (v, mun, at)
}

/// The ground dug away under it, a vessel falls into the hole and stands
/// on its floor.
#[test]
fn a_vessel_over_a_new_crater_falls_into_it() {
    let mut rig = Rig::new("edit-crater", 0);
    let (v, mun, at) = standing(&mut rig, "probe");
    let whole = rig.parts(v);
    let stood = rig.fixed(v);
    rig.command(edit(mun, at, crater(40.0, 6.0)));
    let due = due(&rig);
    while rig.core.tick() + 1 < due {
        rig.tick();
        assert!((rig.fixed(v) - stood).length() < 0.01, "it stands until the ground is gone");
        assert_eq!(changes(&rig), 0);
    }
    rig.tick();
    assert_eq!(changes(&rig), 1);
    let mut fell = false;
    for _ in 0..3000 {
        rig.tick();
        fell |= rig.kinematics(v).situation == Situation::Flying;
    }
    assert!(fell, "it was in the air");
    assert_eq!(rig.parts(v), whole);
    assert!(rig.core.world().vessels[&v].landed());
    assert!(rig.clearance(v).abs() < 0.1, "{} m above the ground", rig.clearance(v));
    let down = stood.length() - rig.fixed(v).length();
    assert!((5.0..6.5).contains(&down), "{down} m down");
}

/// Ground raised under a standing vessel, a little or by many times its
/// height, has it standing on top, whole: not in it, and not thrown off it.
#[test]
fn a_vessel_rises_with_the_ground_it_stands_on() {
    for (what, craft, radius_m, up, fill) in [
        ("a small mound", "probe", 20.0, 0.3, false),
        ("a mound", "probe", 60.0, 25.0, false),
        ("a wide mound under a tall craft", "dart", 300.0, 25.0, false),
        ("a fill", "probe", 80.0, 30.0, true),
        ("a small fill", "dart", 40.0, 0.5, true),
    ] {
        let mut rig = Rig::new(&format!("edit-rises-{radius_m}-{up}-{craft}"), 0);
        // A hillside cannot be filled much: on the plain.
        let (v, mun, at) = standing_near(&mut rig, craft, if fill { (0.12, 0.56) } else { (0.3, 0.7) });
        let whole = rig.parts(v);
        let before = rig.fixed(v).length();
        let ground = surface_height(&rig.terrain(mun), direction(at));
        rig.command(edit(mun, at, if fill { flatten(radius_m, ground + up) } else { mound(radius_m, up) }));
        arrive(&mut rig);
        for i in 0..500 {
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{what}, tick {i}");
            assert!(rig.clearance(v) > -0.1, "{what}, tick {i}: {} m above the ground", rig.clearance(v));
            let k = rig.kinematics(v);
            let b = rig.body("Mun");
            let over = V3::from_array(k.velocity) - V3::new(0.0, 0.0, nova_server::world::spin(&b)).cross(V3::from_array(k.position));
            assert!(over.length() < 1.5, "{what}, tick {i}: {} m/s", over.length());
        }
        let rose = rig.fixed(v).length() - before;
        assert!((rose - up).abs() < 0.3 + 0.02 * up, "{what}: it rose {rose} m");
        assert!(rig.core.world().vessels[&v].landed(), "{what}");
        assert!(rig.clearance(v).abs() < 0.1, "{what}: {} m above the ground", rig.clearance(v));
    }
}

/// Ground raised into a vessel in the air is under it, not round it; and
/// one well above is not touched.
#[test]
fn a_vessel_in_the_air_is_over_the_ground_that_rises() {
    let mut rig = Rig::new("edit-flying", 0);
    let (v, mun, at) = standing(&mut rig, "dart");
    let whole = rig.parts(v);
    for (up, moved) in [(4.0, true), (200.0, false)] {
        rig.command(edit(mun, at, mound(60.0, 25.0)));
        let due = due(&rig);
        while rig.core.tick() + 1 < due {
            rig.tick();
        }
        rig.set_flying(v, at.0, at.1, up, [0.0, 0.0, 1.0]);
        let from = rig.fixed(v).length();
        rig.tick();
        let rose = rig.fixed(v).length() - from;
        assert!(height(&rig, v) > 0.0, "{} m over the ground", height(&rig, v));
        assert_eq!(rose > 20.0, moved, "{up} m up: it rose {rose} m");
        ticks(&mut rig, 40);
        assert_eq!(rig.parts(v), whole);
    }
}

/// A vessel standing out of the physics' sight rises too, and stands on the
/// new ground when it is next seen: there, after a load, on another server.
/// One whose ground was dug away falls then.
#[test]
fn a_vessel_standing_on_rails_rises_with_the_ground() {
    let dir = data_dir("edit-rails");
    let mut rig = Rig::open(dir.clone(), 0);
    let (v, mun, at) = standing(&mut rig, "probe");
    let whole = rig.parts(v);
    let before = rig.fixed(v).length();
    scene(&mut rig, cp::Scene::SpaceCenter);
    rig.tick();
    assert!(rig.core.world().vessels[&v].on_rails());
    rig.command(edit(mun, at, mound(60.0, 25.0)));
    arrive(&mut rig);
    rig.command(Op::Quicksave(cp::Quicksave::default()));
    let mut other = Rig::open(dir, 0);
    other.command(Op::Quickload(cp::Quickload::default()));
    for (who, rig) in [("the same server", &mut rig), ("a new server", &mut other)] {
        scene(rig, cp::Scene::Flight);
        ticks(rig, 500);
        assert_eq!(rig.parts(v), whole, "{who}");
        let rose = rig.fixed(v).length() - before;
        assert!((rose - 25.0).abs() < 0.8, "{who}: it rose {rose} m");
        assert!(rig.clearance(v).abs() < 0.1 && rig.core.world().vessels[&v].landed(), "{who}");
    }
    scene(&mut rig, cp::Scene::SpaceCenter);
    rig.command(edit(mun, at, crater(60.0, 6.0)));
    arrive(&mut rig);
    scene(&mut rig, cp::Scene::Flight);
    ticks(&mut rig, 3000);
    assert_eq!(rig.parts(v), whole);
    let rose = rig.fixed(v).length() - before;
    assert!((rose - 19.0).abs() < 1.5, "it stands {rose} m from where it did");
    assert!(rig.clearance(v).abs() < 0.1 && rig.core.world().vessels[&v].landed());
}

/// How far a vessel in the physics is above the ground's colliders, which
/// between their vertices are not quite at the ground's height.
fn on_mesh(rig: &Rig, v: u32) -> f64 {
    rig.core.physics().ground_clearance(rig.core.world(), rig.core.bodies(), v).expect("it is over ground").0
}

/// A place `north` and `east` metres from another on the Mun or Kerbin.
fn beside((lat, lon): (f64, f64), radius: f64, north: f64, east: f64) -> (f64, f64) {
    (lat + north / radius, lon + east / (radius * lat.cos()))
}

/// A craft on a launch pad stands on the pad, above the ground: ground
/// raised round the pad does nothing to it until it is higher than the pad,
/// at once or in steps, and then lifts it by what it is higher.
#[test]
fn ground_raised_at_a_launch_pad_lifts_a_craft_only_when_it_reaches_it() {
    for (what, mounds) in [("under the pad's top", vec![8.0]), ("over it", vec![20.0]), ("in steps", vec![3.0, 3.0, 3.0, 3.0, 3.0])] {
        let mut rig = Rig::new(&format!("edit-pad-{}", mounds.len() as f64 * mounds[0]), 0);
        let v = rig.command(Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
        ticks(&mut rig, 100);
        let whole = rig.parts(v);
        let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
        let at = (site.latitude, site.longitude);
        let ground = |rig: &Rig| surface_height(&rig.terrain(site.body), direction(at));
        assert!((site.altitude - ground(&rig) - 10.0).abs() < 1.0, "the pad stands 10 m above the ground");
        let stood = rig.fixed(v).length();
        for up in mounds {
            rig.command(edit(site.body, at, mound(300.0, up)));
            arrive(&mut rig);
            let over = (ground(&rig) - site.altitude).max(0.0);
            for i in 0..100 {
                let rose = rig.fixed(v).length() - stood;
                assert!((rose - over).abs() < 0.05, "{what}, tick {i} with the ground {over} m over the pad: it rose {rose} m");
                assert_eq!(rig.parts(v), whole, "{what}");
                rig.tick();
            }
        }
        assert!(rig.core.world().vessels[&v].landed(), "{what}");
    }
}

/// A vessel resting on another goes on resting on it when the ground rises
/// under them, in sight or on rails, reaching the upper one or not.
#[test]
fn a_vessel_resting_on_another_goes_on_resting_on_it() {
    for (what, up, off, on_rails) in [("a little", 0.3, 0.0, false), ("much", 20.0, 0.0, false), ("beside", 20.0, 60.0, false), ("on rails", 20.0, 0.0, true), ("a little, on rails", 0.3, 0.0, true)] {
        let mut rig = Rig::new(&format!("edit-stacked-{up}-{off}-{on_rails}"), 0);
        let mun = rig.body("Mun");
        let (mun, radius) = (mun.id.0, mun.radius);
        let planet = Planet { max_relief_m: 600.0, surface: LEVEL, ..rig.terrain(mun).planet().clone() };
        rig.core.set_terrain(mun, Arc::new(Terrain::new(planet, Vec::new())), None);
        let at = (0.0, 0.3);
        let v = rig.landed("probe", mun, at.0, at.1);
        let other = rig.landed("probe", mun, at.0, at.1 + 1e-4);
        rig.tick();
        rig.set_flying(v, at.0, at.1, 0.3, [0.0; 3]);
        set_beside(&mut rig, other, v, 0.42, true);
        ticks(&mut rig, 500);
        let apart = |rig: &Rig| rig.fixed(other) - rig.fixed(v);
        let (stood, rested) = (rig.fixed(v).length(), apart(&rig));
        let upper = rested.dot(rig.fixed(v).normalize());
        assert!(upper > 0.35, "{what}: one is on the other, {upper} m up");
        if on_rails {
            scene(&mut rig, cp::Scene::SpaceCenter);
            rig.tick();
        }
        rig.command(edit(mun, beside(at, radius, off, 0.0), mound(300.0, up)));
        arrive(&mut rig);
        let rose = rig.fixed(v).length() - stood;
        assert!(rose > 0.2 && rose < up + 0.1, "{what}: it rose {rose} m");
        assert!((apart(&rig) - rested).length() < 0.01, "{what}: {:?} apart, not {rested:?}", apart(&rig));
        if on_rails {
            scene(&mut rig, cp::Scene::Flight);
        }
        for i in 0..200 {
            rig.tick();
            assert_eq!((rig.parts(v), rig.parts(other)), (1, 1), "{what}, tick {i}");
            let now = apart(&rig).dot(rig.fixed(v).normalize());
            assert!((now - upper).abs() < 0.03, "{what}, tick {i}: {now} m up, not {upper}");
        }
    }
}

/// A save made while a change is on its way has the vessel on the new
/// ground, not in it: under the middle of a mound and off it.
#[test]
fn a_save_that_brings_a_change_in_has_its_vessels_on_the_ground() {
    for (north, east) in [(0.0, 0.0), (20.0, 0.0), (0.0, 35.0), (-30.0, -30.0)] {
        let mut rig = Rig::new(&format!("edit-saved-early-{north}-{east}"), 0);
        let (v, mun, at) = standing(&mut rig, "dart");
        let whole = rig.parts(v);
        let radius = rig.body("Mun").radius;
        rig.command(edit(mun, beside(at, radius, north, east), mound(60.0, 50.0)));
        rig.command(Op::Quicksave(cp::Quicksave::default()));
        assert_eq!(changes(&rig), 1);
        let saved = rig.fixed(v);
        rig.command(Op::Quickload(cp::Quickload::default()));
        assert!((rig.fixed(v) - saved).length() < 1e-6 && changes(&rig) == 1);
        for i in 0..20 {
            rig.tick();
            let clear = on_mesh(&rig, v);
            assert!(clear > -0.01 && clear < 0.05, "{north}, {east}, tick {i}: {clear} m above the ground");
        }
        assert_eq!(rig.parts(v), whole);
    }
}

/// So have the worlds a launch is reverted to, for another vessel that
/// stood where the ground was changed as the craft was launched.
#[test]
fn a_revert_has_other_vessels_on_the_ground_of_the_launch() {
    for on_rails in [false, true] {
        let mut rig = Rig::new(&format!("edit-reverted-{on_rails}"), 0);
        let (v, mun, at) = standing(&mut rig, "dart");
        let whole = rig.parts(v);
        let radius = rig.body("Mun").radius;
        if on_rails {
            scene(&mut rig, cp::Scene::SpaceCenter);
            rig.tick();
        }
        rig.command(edit(mun, beside(at, radius, 0.0, 30.0), mound(60.0, 50.0)));
        rig.command(Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
        ticks(&mut rig, 5);
        for (what, op) in [("launch", Op::RevertToLaunch(cp::RevertToLaunch::default())), ("editor", Op::RevertToEditor(cp::RevertToEditor::default()))] {
            rig.command(op);
            assert_eq!(changes(&rig), 1, "{what}");
            rig.command(Op::SwitchTo(cp::SwitchTo { vessel: v }));
            scene(&mut rig, cp::Scene::Flight);
            for i in 0..20 {
                rig.tick();
                let clear = on_mesh(&rig, v);
                assert!(clear > -0.01 && clear < 0.05, "{what}, tick {i}: {clear} m above the ground");
            }
            assert_eq!(rig.parts(v), whole, "{what}");
        }
    }
}

/// A vessel low in the air, upright or tipping over, is clear of ground that
/// rises into it, wherever the middle of the mound is.
#[test]
fn a_vessel_low_in_the_air_is_clear_of_the_ground_that_rises() {
    let mut rig = Rig::new("edit-low", 0);
    let radius = rig.body("Mun").radius;
    let mun = rig.body("Mun").id.0;
    let mut n = 0;
    for tipped in [0.0f64, 0.7, 1.4] {
        for (up, east) in [(0.2, 0.0), (0.2, 30.0), (0.6, -40.0), (1.2, 20.0)] {
            // Each on ground of its own.
            n += 1;
            let at = level(&rig.terrain(mun), 0.3 + 0.01 * n as f64, 0.7);
            let v = rig.landed("dart", mun, at.0, at.1);
            ticks(&mut rig, 20);
            rig.command(edit(mun, beside(at, radius, 0.0, east), mound(60.0, 50.0)));
            let due = due(&rig);
            while rig.core.tick() + 1 < due {
                rig.tick();
            }
            // As near the ground as is asked, however it lies.
            for _ in 0..3 {
                let height = height(&rig, v) - rig.clearance(v) + up;
                rig.set_flying(v, at.0, at.1, height, [0.0; 3]);
                let k = rig.kinematics(v);
                let q = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]) * Q::from_rotation_x(tipped);
                rig.core.set_motion_for_test(v, Kinematics { rotation: [q.x, q.y, q.z, q.w], ..k });
            }
            assert!((rig.clearance(v) - up).abs() < 0.3, "it is {} m up", rig.clearance(v));
            for i in 0..10 {
                rig.tick();
                assert!(on_mesh(&rig, v) > -0.02, "{up} m up, {east} m off, tipped {tipped}, tick {i}: {} m above the ground", on_mesh(&rig, v));
            }
        }
    }
}

/// A change is judged by the ground there will be with those before it, not
/// the ground they have not come to yet.
#[test]
fn a_change_is_judged_with_those_on_their_way() {
    let mut rig = Rig::new("edit-in-a-row", 0);
    let mun = rig.body("Mun").id.0;
    let at = level(&rig.terrain(mun), 0.12, 0.56);
    let was = surface_height(&rig.terrain(mun), direction(at));
    rig.command(edit(mun, at, mound(1_000.0, 1_200.0)));
    let level_it = || edit(mun, at, flatten(50.0, was));
    let r = rig.ask(level_it());
    assert_eq!(r.status, cp::Status::Refused as i32, "a pit 1200 m deep and 50 wide: {}", r.message);
    arrive(&mut rig);
    assert_eq!(rig.ask(level_it()).status, cp::Status::Refused as i32, "and when it has come");
    // And one that is only good on what is coming.
    rig.command(Op::NewGame(cp::NewGame::default()));
    rig.command(edit(mun, at, mound(1_000.0, 1_200.0)));
    rig.command(edit(mun, at, flatten(50.0, was + 1_195.0)));
    arrive(&mut rig);
    assert_eq!(changes(&rig), 2);
}

/// A change whose ground cannot be made is left out, for the world and the
/// client alike, at its tick: the vessel there stands as it stood, and the
/// changes before and after it come.
#[test]
fn a_change_whose_ground_fails_is_left_out() {
    let mut worlds = Vec::new();
    for workers in [1, 4] {
        let mut rig = Rig::new(&format!("edit-fails-{workers}"), workers);
        let (v, mun, at) = standing(&mut rig, "probe");
        let stood = rig.fixed(v);
        let far = (at.0 + 0.1, at.1);
        rig.command(edit(mun, far, crater(40.0, 3.0)));
        rig.command(edit(mun, at, crater(40.0, 6.0)));
        rig.core.spoil_ground_change_for_test();
        rig.command(edit(mun, far, mound(30.0, 2.0)));
        arrive(&mut rig);
        ticks(&mut rig, 100);
        let ids: Vec<u64> = there(&rig).iter().map(|(_, e)| e.id).collect();
        assert_eq!(ids, [1, 3]);
        assert_eq!(told(rig.lists.last().unwrap()), there(&rig), "the client is told");
        assert_eq!(rig.terrain(mun).edits().iter().map(|e| e.id).collect::<Vec<_>>(), ids, "and stands on that ground");
        assert!((rig.fixed(v) - stood).length() < 0.005);
        // The place can be changed after all.
        rig.command(edit(mun, at, crater(40.0, 3.0)));
        arrive(&mut rig);
        assert_eq!(changes(&rig), 3);
        worlds.push(nova_server::save::encode(rig.core.world()));
    }
    assert!(worlds[0] == worlds[1], "the same on any number of workers");
}

/// Each change in the list has its own tick, the newest list's being right:
/// ahead while it is on its way, sooner if something brought it in, and none
/// once it is there.
#[test]
fn each_change_has_the_tick_it_comes_at() {
    let mut rig = Rig::new("edit-ticks", 0);
    let (_, mun, at) = standing(&mut rig, "probe");
    let own = |rig: &Rig| rig.lists.last().unwrap().edits.iter().map(|e| e.tick).collect::<Vec<_>>();
    rig.command(edit(mun, at, crater(40.0, 3.0)));
    rig.command(edit(mun, (at.0 + 0.1, at.1), crater(40.0, 3.0)));
    let two = own(&rig);
    assert!(rig.core.tick() < two[0] && two[0] < two[1], "{two:?}");
    let lists = rig.lists.len();
    while rig.core.tick() < two[1] {
        rig.tick();
        assert_eq!(changes(&rig), two.iter().filter(|t| **t <= rig.core.tick()).count(), "each comes at its tick");
    }
    assert_eq!(rig.lists.len(), lists, "nothing more to tell");
    rig.command(edit(mun, at, mound(40.0, 3.0)));
    let three = own(&rig);
    assert!(three[..2] == [0, 0] && three[2] > rig.core.tick() + 1, "{three:?}");
    rig.command(Op::Quicksave(cp::Quicksave::default()));
    let sooner = own(&rig);
    assert_eq!(sooner, [0, 0, rig.core.tick() + 1], "it was {three:?}");
    rig.command(Op::Quickload(cp::Quickload::default()));
    assert_eq!(own(&rig), [0, 0, 0]);
}

/// What is done to the plain does nothing to a vessel in the cave under it,
/// and the cave is there without a break, changed or not.
#[test]
fn a_vessel_in_the_cave_stays_when_the_plain_changes() {
    let mut rig = Rig::new("edit-cave", 0);
    let mun = rig.body("Mun").id.0;
    let t = rig.terrain(mun);
    let near = level(&t, 0.0950, 0.5497);
    let v = rig.landed("probe", mun, near.0, near.1);
    rig.tick();
    let whole = rig.parts(v);
    let at = in_cave(&t, 100.0, 0.0);
    rig.set_in_cave(v, &at, 3.0, [0.0; 3]);
    ticks(&mut rig, 3000);
    assert!(rig.core.world().vessels[&v].landed());
    let stood = rig.fixed(v);
    let over = (at.dir.z.asin(), at.dir.y.atan2(at.dir.x));
    for shape in [mound(60.0, 20.0), crater(30.0, 5.0)] {
        rig.command(edit(mun, over, shape));
        let took = arrive(&mut rig);
        assert!(took >= 100, "its mesh takes seconds, and is given {took} ticks");
        for _ in 0..300 {
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{shape:?}");
        }
        assert!((rig.fixed(v) - stood).length() < 0.02, "{shape:?}: it moved {} m", (rig.fixed(v) - stood).length());
        assert!(rig.core.physics().holds(v) && rig.core.world().vessels[&v].landed());
    }
    // And what comes down on the changed plain meets it.
    let top = surface_height(&rig.terrain(mun), at.dir) - at.floor_m;
    rig.set_in_cave(v, &at, top + 3.0, [0.0; 3]);
    ticks(&mut rig, 500);
    assert!(height(&rig, v) > 0.0, "it is on the plain: {} m", height(&rig, v));
}

/// What cannot be done is refused with a reason, and nothing changes.
#[test]
fn what_cannot_be_changed_is_refused() {
    let mut rig = Rig::new("edit-refused", 0);
    let mun = rig.body("Mun").id.0;
    let at = (0.3, 0.7);
    let lists = rig.lists.len();
    let refuse = |rig: &mut Rig, op: Op, status: cp::Status| {
        let r = rig.ask(op);
        assert_eq!(r.status, status as i32, "{}", r.message);
        assert!(!r.message.is_empty());
        r.message
    };
    use cp::Status::{InvalidArgument, Refused, UnknownTarget};
    refuse(&mut rig, edit(mun, at, mound(3.0, 20_000.0)), InvalidArgument);
    let small = refuse(&mut rig, edit(mun, at, mound(1.0, 1.0)), InvalidArgument);
    assert!(small.contains("too small"), "nova-terrain's own reason: {small}");
    refuse(&mut rig, edit(mun, at, mound(50.0, 20_000.0)), Refused);
    refuse(&mut rig, edit(mun, at, flatten(50.0, 7_000.0)), Refused);
    refuse(&mut rig, edit(mun, (f64::NAN, 0.0), mound(50.0, 5.0)), InvalidArgument);
    refuse(&mut rig, edit(mun, at, crater(f64::INFINITY, 5.0)), InvalidArgument);
    refuse(&mut rig, edit(mun, at, crater(50.0, -5.0)), InvalidArgument);
    refuse(&mut rig, Op::DevTerrainEdit(cp::DevTerrainEdit { body: mun, latitude: 0.3, longitude: 0.7, shape: None }), InvalidArgument);
    refuse(&mut rig, edit(9_999, at, mound(50.0, 5.0)), UnknownTarget);
    // The Sun has no ground.
    let sun = rig.body("Kerbol").id.0;
    refuse(&mut rig, edit(sun, at, mound(50.0, 5.0)), UnknownTarget);
    assert_eq!(rig.lists.len(), lists, "nothing to tell");
    // One place, again and again.
    let mut n = 0;
    let why = loop {
        let r = rig.ask(edit(mun, at, mound(50.0, 0.5)));
        if r.status != cp::Status::Ok as i32 {
            break r;
        }
        n += 1;
        assert!(n < 100);
        arrive(&mut rig);
    };
    assert_eq!(why.status, Refused as i32);
    assert_eq!(changes(&rig), n);
    // Too many at once.
    let mut asked = 0;
    while rig.ask(edit(mun, (0.1 * asked as f64, 2.0), mound(50.0, 0.5))).status == cp::Status::Ok as i32 {
        asked += 1;
        assert!(asked < 100);
    }
    assert!(asked > 1);
    // That is said before the change is judged, which is costly over a cave:
    // even of one that could not be made.
    let full = refuse(&mut rig, edit(mun, at, mound(50.0, 20_000.0)), Refused);
    assert!(full.contains("still being changed"), "{full}");
    arrive(&mut rig);
    rig.tick();
    rig.command(edit(mun, (-0.5, 2.0), mound(50.0, 0.5)));

    // Without development commands, without Nova's ground, without a game.
    let game = |rig: &mut Rig| rig.command(Op::NewGame(cp::NewGame::default()));
    let mut plain = Rig::bare(data_dir("edit-refused-plain"), 0, false, true);
    game(&mut plain);
    refuse(&mut plain, edit(mun, at, mound(50.0, 5.0)), Refused);
    let mut ksp = Rig::bare(data_dir("edit-refused-ksp"), 0, true, false);
    game(&mut ksp);
    let why = refuse(&mut ksp, edit(mun, at, mound(50.0, 5.0)), Refused);
    assert!(why.contains("without --terrain ksp"), "{why}");
    ticks(&mut ksp, 30);
    assert!(ksp.lists.is_empty(), "a server that makes no ground tells of none");
    let mut none = Rig::bare(data_dir("edit-refused-none"), 0, true, true);
    refuse(&mut none, edit(mun, at, mound(50.0, 5.0)), Refused);
    for r in [&plain, &ksp, &none] {
        assert_eq!(changes(r), 0);
    }
}

/// The client has the whole list whenever it may have changed, before the
/// world that stands on it: as it connects, for each change, and for every
/// world put in place of another.
#[test]
fn the_client_is_told_of_every_change() {
    use cp::server_to_client::Kind;
    let mut rig = Rig::new("edit-told", 0);
    let (_, mun, at) = standing(&mut rig, "probe");
    assert!(rig.lists.iter().all(|l| l.edits.is_empty()) && rig.lists.len() >= 2, "one as it connects and one for the new game");
    rig.command(edit(mun, at, crater(40.0, 3.0)));
    let first = told(rig.lists.last().unwrap());
    assert_eq!(first.len(), 1);
    assert!(due(&rig) > rig.core.tick() && changes(&rig) == 0, "it is told before it is there");
    arrive(&mut rig);
    assert_eq!(there(&rig), first);
    rig.command(Op::Quicksave(cp::Quicksave::default()));
    let before = rig.terrain(mun);
    let kerbin = rig.body("Kerbin").id.0;
    rig.command(edit(mun, at, mound(40.0, 9.0)));
    rig.command(edit(kerbin, at, mound(300.0, 9.0)));
    arrive(&mut rig);
    assert_eq!(told(rig.lists.last().unwrap()), there(&rig));
    assert_eq!(changes(&rig), 3);
    // A client that comes late.
    let hello = |rig: &mut Rig| {
        rig.feed(nova_server::core::Input::ControlClosed(common::made::KSP));
        rig.feed(nova_server::core::Input::ControlOpened(common::made::KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }))
    };
    let order = |out: &nova_server::core::Output| {
        let at = |is: fn(&Kind) -> bool| out.control.iter().position(|(_, m)| m.kind.as_ref().is_some_and(is));
        let list = at(|k| matches!(k, Kind::TerrainEdits(_))).expect("the list");
        assert!(at(|k| matches!(k, Kind::EnterScene(_))).is_none_or(|i| list < i) && at(|k| matches!(k, Kind::Reconcile(_))).is_none_or(|i| list < i), "before the world");
    };
    let out = hello(&mut rig);
    order(&out);
    assert_eq!(told(rig.lists.last().unwrap()), there(&rig));
    // Back to before two of them.
    let out = rig.control(cp::client_to_server::Kind::Command(cp::Command { id: 9_000, op: Some(Op::Quickload(cp::Quickload::default())) }));
    order(&out);
    assert_eq!(told(rig.lists.last().unwrap()), first);
    assert_eq!(there(&rig), first);
    let dir = direction(at).to_array();
    assert_eq!(rig.terrain(mun).height(dir), before.height(dir), "and the ground is what it was");
    // A load while one is on its way: it never comes.
    rig.command(edit(mun, at, mound(40.0, 9.0)));
    rig.command(Op::Quickload(cp::Quickload::default()));
    assert_eq!(told(rig.lists.last().unwrap()), first);
    ticks(&mut rig, 60);
    assert_eq!(there(&rig), first);
    // A new game has none.
    rig.command(Op::NewGame(cp::NewGame::default()));
    assert!(rig.lists.last().unwrap().edits.is_empty() && changes(&rig) == 0);
    assert!(rig.lists.windows(2).all(|w| w[0].revision < w[1].revision));
}

/// A revert to a launch goes back to the ground of the launch.
#[test]
fn a_revert_takes_back_what_was_changed_since() {
    let mut rig = Rig::new("edit-revert", 0);
    let mun = rig.body("Mun").id.0;
    rig.command(edit(mun, (0.3, 0.7), mound(40.0, 9.0)));
    // On its way as the craft is launched, it is of the world launched into.
    let v = rig.command(Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    let first = there(&rig);
    assert_eq!(first.len(), 1);
    ticks(&mut rig, 20);
    rig.command(edit(mun, (0.4, 0.7), mound(40.0, 9.0)));
    arrive(&mut rig);
    assert_eq!(changes(&rig), 2);
    rig.command(Op::RevertToLaunch(cp::RevertToLaunch::default()));
    assert!(rig.core.world().vessels.contains_key(&v));
    assert_eq!(there(&rig), first);
    assert_eq!(told(rig.lists.last().unwrap()), first);
    assert_eq!(rig.terrain(mun).edits(), &[first[0].1]);
}

/// A save holds every change accepted, those still being made too, and
/// another server that loads it has the same ground, and its vessels stand
/// where they stood.
#[test]
fn a_save_has_its_ground() {
    let dir = data_dir("edit-saved");
    let mut rig = Rig::open(dir.clone(), 0);
    let (v, mun, at) = standing(&mut rig, "probe");
    rig.command(edit(mun, at, crater(60.0, 8.0)));
    arrive(&mut rig);
    ticks(&mut rig, 3000);
    let stood = rig.fixed(v);
    rig.command(edit(mun, (at.0 + 0.01, at.1), mound(60.0, 8.0)));
    assert_eq!(changes(&rig), 1);
    rig.command(Op::Quicksave(cp::Quicksave::default()));
    assert_eq!(changes(&rig), 2);
    assert_eq!(told(rig.lists.last().unwrap()), there(&rig));
    assert!(due(&rig) <= rig.core.tick() + 1, "the client is told it came sooner");
    let mut other = Rig::open(dir, 0);
    other.command(Op::Quickload(cp::Quickload::default()));
    assert_eq!(there(&other), there(&rig));
    assert_eq!(told(other.lists.last().unwrap()), there(&rig));
    for i in 0..200 {
        let near = (at.0 + (i % 20) as f64 * 1e-3, at.1 + (i / 20) as f64 * 1e-4);
        let d = direction(near).to_array();
        assert_eq!(other.terrain(mun).height(d).to_bits(), rig.terrain(mun).height(d).to_bits());
    }
    for (who, rig) in [("the same server", &mut rig), ("a new server", &mut other)] {
        ticks(rig, 200);
        assert!((rig.fixed(v) - stood).length() < 0.005, "{who}: it moved {} m", (rig.fixed(v) - stood).length());
        assert!(rig.core.world().vessels[&v].landed());
    }
}

/// A save whose changes are not changes is refused.
#[test]
fn a_save_of_no_ground_is_refused() {
    let mut world = nova_server::world::World::new("t");
    let e = |id, radius_m| Edit { id, dir: [1.0, 0.0, 0.0], shape: nova_terrain::EditShape::Mound { radius_m, height_m: 1.0 } };
    world.terrain_edits.insert(2, vec![e(1, 50.0), e(4, 60.0)]);
    world.terrain_edits.insert(3, vec![e(1, 50.0)]);
    let good = nova_server::save::to_proto(&world);
    assert_eq!(nova_server::save::from_proto(&good).unwrap().terrain_edits, world.terrain_edits);
    let spoilt: [fn(&mut Vec<nova_proto::save::TerrainEdit>); 5] =
        [|e| e[0].edit.truncate(20), |e| e[0].edit[0] = 9, |e| e.swap(0, 1), |e| e[1] = e[0].clone(), |e| e[1].edit[1..9].copy_from_slice(&u64::MAX.to_le_bytes())];
    for (i, spoil) in spoilt.iter().enumerate() {
        let mut bad = good.clone();
        spoil(&mut bad.terrain_edits);
        assert!(nova_server::save::from_proto(&bad).is_err(), "case {i}");
    }
}

/// Where vessels on rails end is foretold of the new ground, a few of them
/// a tick; and none passes through it meanwhile.
#[test]
fn a_mountain_raised_in_their_way_is_foretold() {
    let mut rig = Rig::new("edit-foretold", 0);
    let mun = rig.body("Mun");
    // Periapsis low over a place where they all pass, one after another.
    let t = rig.terrain(mun.id.0);
    let height_at = |lon: f64| surface_height(&t, direction((0.0, lon)));
    let lon = (0..400).map(|i| 0.6 + i as f64 * 0.0025).max_by(|a, b| height_at(*a).total_cmp(&height_at(*b))).unwrap();
    let (at, ground) = ((0.0, lon), height_at(lon));
    let (pe, ap) = (mun.radius + ground + 300.0, mun.radius + 60_000.0);
    let a = 0.5 * (pe + ap);
    let mut ids = Vec::new();
    for i in 0..6 {
        // The Mun turns little until they are there.
        let el = nova_sim::OrbitalElements {
            semi_major_axis: a,
            eccentricity: (ap - pe) / (ap + pe),
            inclination: 0.0,
            lan: 0.0,
            arg_periapsis: lon + nova_server::world::meridian(&mun, rig.core.ut()),
            mean_anomaly_at_epoch: -0.05 - 0.01 * i as f64,
            epoch: rig.core.ut(),
        };
        ids.push(rig.in_orbit(mun.id.0, el));
    }
    let ends = |rig: &Rig| ids.iter().filter(|v| rig.core.world().vessels.get(v).is_some_and(|v| v.trajectory.patches[0].end_kind == PatchEnd::Impact)).count();
    ticks(&mut rig, 20);
    assert_eq!(ends(&rig), 0, "they pass over what is there");
    rig.command(edit(mun.id.0, at, mound(5_000.0, 2_000.0)));
    arrive(&mut rig);
    let mut last = ends(&rig);
    for i in 0..10 {
        rig.tick();
        let now = ends(&rig);
        assert!(now <= last + 1, "tick {i}: {now} after {last}: one a tick is searched");
        last = now;
    }
    assert_eq!(last, 6, "each is foretold the mountain");
    let first = ids.iter().map(|v| rig.core.world().vessels[v].trajectory.patches[0].end).fold(f64::INFINITY, f64::min);
    while rig.core.ut() < first + 1.0 {
        rig.tick();
    }
    assert!(rig.core.world().vessels.len() < 6, "and the first has met it");
}

/// The same bytes on any number of workers: when a change comes does not
/// depend on how long its ground took.
#[test]
fn changed_ground_is_the_same_bytes_on_any_workers() {
    let run = |name: &str, workers: usize| {
        let mut rig = Rig::new(name, workers);
        let (v, mun, at) = standing(&mut rig, "dart");
        rig.command(edit(mun, at, mound(60.0, 12.0)));
        rig.command(edit(mun, (at.0 + 1e-4, at.1), crater(40.0, 5.0)));
        for i in 0..400 {
            if i == 100 {
                rig.command(edit(mun, at, crater(30.0, 8.0)));
            }
            let out = rig.tick();
            rig.transcript.push(format!("{:?} {:?} {:?}", out.control, out.realtime, rig.core.world().vessels.values().map(|v| v.kinematics).collect::<Vec<_>>()));
        }
        assert!(rig.core.world().vessels.contains_key(&v));
        assert_eq!(changes(&rig), 3);
        rig.transcript
    };
    let one = run("edit-same-a", 1);
    for (name, workers) in [("edit-same-b", 1), ("edit-same-c", 7)] {
        assert_eq!(one.iter().zip(&run(name, workers)).position(|(a, b)| a != b), None, "{workers} workers");
    }
}

/// The price of a change (`cargo test --release --test terrain_edits --
/// --ignored --nocapture`), ticks paced at 20 ms: the command that asks for
/// it, the tick it comes in, and the ticks after, with a vessel on it; one
/// that reaches the cave; and with twenty vessels on rails to foretell anew.
#[test]
#[ignore = "a measurement, for a release build"]
fn how_long_a_change_takes() {
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let mut rig = Rig::new("edit-time", 8);
    let (v, mun, at) = standing(&mut rig, "probe");
    let measure = |rig: &mut Rig, what: &str, op: Op| {
        let t = std::time::Instant::now();
        rig.command(op);
        let asked = ms(t);
        let due = due(rig);
        let delay = due - rig.core.tick();
        let (mut before, mut then, mut after) = (0.0f64, 0.0, 0.0f64);
        while rig.core.tick() < due + 40 {
            let t = std::time::Instant::now();
            rig.tick();
            let took = ms(t);
            match rig.core.tick().cmp(&due) {
                std::cmp::Ordering::Less => before = before.max(took),
                std::cmp::Ordering::Equal => then = took,
                std::cmp::Ordering::Greater => after = after.max(took),
            }
            std::thread::sleep(std::time::Duration::from_millis(20).saturating_sub(t.elapsed()));
        }
        println!("{what}: asked in {asked:.2} ms, there {delay} ticks later; ticks: at most {before:.1} ms before, {then:.1} ms as it came, at most {after:.1} ms in the 40 after");
    };
    measure(&mut rig, "a crater 40 m wide under a vessel", edit(mun, at, crater(20.0, 4.0)));
    measure(&mut rig, "a mound 600 m wide under a vessel", edit(mun, at, mound(300.0, 30.0)));
    measure(&mut rig, "a mound where no vessel is", edit(mun, (at.0 + 1.0, at.1), mound(300.0, 30.0)));
    let b = rig.body("Mun");
    for i in 0..20 {
        let el = nova_sim::OrbitalElements { semi_major_axis: b.radius + 10_000.0, eccentricity: 0.03, inclination: 0.1 * i as f64, lan: 0.3 * i as f64, arg_periapsis: 0.0, mean_anomaly_at_epoch: 0.2 * i as f64, epoch: rig.core.ut() };
        rig.in_orbit(mun, el);
    }
    ticks(&mut rig, 50);
    measure(&mut rig, "the same, twenty vessels in low orbits", edit(mun, (at.0 + 1.0, at.1), mound(300.0, 30.0)));
    let cave = in_cave(&rig.terrain(mun), 100.0, 0.0);
    rig.set_in_cave(v, &cave, 3.0, [0.0; 3]);
    ticks(&mut rig, 500);
    measure(&mut rig, "a mound over the cave a vessel is in", edit(mun, (cave.dir.z.asin(), cave.dir.y.atan2(cave.dir.x)), mound(60.0, 10.0)));
}
