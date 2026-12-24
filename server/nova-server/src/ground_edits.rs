//! Changes to the ground the server makes (`crate::made_ground`): craters,
//! levelled places and mounds (`nova_terrain::Edit`), kept in the world
//! (`World::terrain_edits`) and so in every save.
//!
//! A change accepted is not there at once: its ground is made behind the
//! ticks ([`Pending`]) and enters the world at a tick fixed when it is
//! accepted, by how much there is to make and never by how long that took.
//! What needs the whole world before then (a save, a launch) brings it in
//! at once and waits for it.

use nova_physics::{DEEPEST_M, V3};
use nova_terrain::{Edit, EditError, EditShape, Terrain};

use crate::made_ground::{surface_height, Prepared, DELIVERY_TICKS};
use crate::pool::Started;

/// The steepest a change may make ground that was level: 63 degrees.
pub const MAX_STEEPNESS: f64 = 2.0;
/// The most that the changes at one place may come to.
pub const MAX_STEEPNESS_HERE: f64 = 8.0;
/// The most changes that may reach one place: the ground there costs all of
/// them, each time it is asked for.
pub const MAX_HERE: usize = 24;
/// The most changes a body may have.
pub const MAX_CHANGES: usize = 1000;
/// The least rock a change may leave over a cave, m. The physics takes what
/// is within [`DEEPEST_M`] of the roof's underside to be the roof's, which
/// pushes it down, and what is in the upper half of the rock to be the
/// ground's, which pushes it up: half of it is as much as the first comes to
/// straight up behind an underside as steep as 60 degrees, and as much as the
/// mesh may be off the rock it stands for. Nothing is then ever in both.
pub const LEAST_ROOF_M: f64 = 2.0 * (nova_terrain::Volume::MARGIN_M + 2.0 * DEEPEST_M);
/// The most that may be waiting for their ground.
pub const MAX_PENDING: usize = 8;
/// Ticks a change takes for each patch of ground it makes again.
const PATCH_TICKS: u64 = 2;
/// Ticks a change takes that reaches a cave, whose mesh takes seconds.
const CAVE_TICKS: u64 = 400;

/// A change accepted, its ground being made.
pub struct Pending {
    /// The tick it enters the world at.
    pub due: u64,
    pub body: u32,
    pub edit: Edit,
    pub ground: Started<Prepared>,
}

/// How many ticks a change takes that makes `patches` again, and a cave.
pub fn delay(patches: usize, cave: bool) -> u64 {
    if cave {
        CAVE_TICKS
    } else {
        DELIVERY_TICKS + PATCH_TICKS * patches as u64
    }
}

/// The steepest an edit accepted can make ground that was level.
pub fn steepness(e: &Edit) -> f64 {
    match e.shape {
        // The slope of a bowl of (1.2 depth) x² at its crest.
        EditShape::Crater { radius_m, depth_m } => 2.4 * depth_m / radius_m,
        // Of (1 - x²)² where it is steepest, x² = 1/3.
        EditShape::Mound { radius_m, height_m } => 1.54 * height_m / radius_m,
        // It is known only on the ground it was made on ([`check`]).
        EditShape::Flatten { .. } => MAX_STEEPNESS,
    }
}

/// Why a change is refused, as the player is told.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// It is not ground, or not to be seen.
    Invalid(String),
    /// It is, but the ground cannot be changed so, or not there.
    TooMuch(String),
}

/// Whether `edit` may be made on `terrain`, whose changes with those still
/// to enter the world are `others`.
pub fn check(terrain: &Terrain, others: &[Edit], edit: &Edit) -> Result<(), Refusal> {
    terrain.check_edit(edit).map_err(|e: EditError| Refusal::Invalid(e.to_string()))?;
    let too_much = |why: String| Err(Refusal::TooMuch(why));
    if others.len() >= MAX_CHANGES {
        return too_much(format!("The ground of {} has been changed {MAX_CHANGES} times: it takes no more", terrain.planet().name));
    }
    // On the ground there will be: those on their way change it too.
    let over_cave = (0..terrain.volumes().len()).any(|i| terrain.edit_touches_volume(edit, i));
    let asked = over_cave || matches!(edit.shape, EditShape::Flatten { .. });
    let coming = (asked && terrain.edits() != others).then(|| Terrain::new(terrain.planet().clone(), others.to_vec()));
    let terrain = coming.as_ref().unwrap_or(terrain);
    let steep = match edit.shape {
        EditShape::Flatten { radius_m, height_m } => {
            // By the most it moves the ground, over the last four tenths of
            // its radius.
            let up = V3::from_array(edit.dir);
            let east = V3::Z.cross(up).try_normalize().unwrap_or(V3::X);
            let north = up.cross(east);
            let places = (0..32).map(|i| {
                let (s, c) = (i as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
                let d = [0.0, 0.6, 0.8, 1.0][i / 8] * radius_m / terrain.planet().radius_m;
                (up + (east * c + north * s) * d).normalize()
            });
            3.75 * places.map(|p| (surface_height(terrain, p) - height_m).abs()).fold(0.0, f64::max) / radius_m
        }
        _ => steepness(edit),
    };
    if steep > MAX_STEEPNESS {
        return too_much("The change to the ground is too steep: make it wider, or change the height by less".into());
    }
    let r = terrain.planet().radius_m;
    let here = others.iter().filter(|o| (V3::from_array(o.dir) - V3::from_array(edit.dir)).length() * r <= o.reach_m() + edit.reach_m());
    let (n, sum) = here.fold((0, 0.0), |(n, sum), o| (n + 1, sum + steepness(o)));
    if n >= MAX_HERE || sum + steep > MAX_STEEPNESS_HERE {
        return too_much("The ground here has been changed too often: change it somewhere else".into());
    }
    if over_cave && terrain.with_edit(*edit).0.thins_roof(terrain, edit, LEAST_ROOF_M) {
        return too_much("There is a cave under the ground here, and the change would leave too thin a roof over it: change the ground by less, or somewhere else".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mun() -> Terrain {
        Terrain::new(nova_terrain::recipe::by_name("Mun").unwrap(), Vec::new())
    }

    /// No change accepted makes the ground steeper than it is allowed to,
    /// whatever its shape and size.
    #[test]
    fn a_change_is_no_steeper_than_it_is_reckoned() {
        let t = mun();
        let r = t.planet().radius_m;
        let dir = V3::new(0.6, 0.5, 0.3).normalize();
        let along = dir.cross(V3::Z).normalize();
        let ground = t.height(dir.to_array());
        for radius_m in [30.0, 200.0, 2_000.0] {
            for of in [0.1, 0.5, 0.8, 1.2, 1.5, 6.0] {
                let size = of * radius_m;
                for shape in [
                    EditShape::Crater { radius_m, depth_m: size },
                    EditShape::Mound { radius_m, height_m: size },
                    EditShape::Flatten { radius_m, height_m: ground + 0.3 * size },
                    EditShape::Flatten { radius_m, height_m: ground - 0.3 * size },
                ] {
                    let edit = Edit { id: 1, dir: dir.to_array(), shape };
                    if let Err(Refusal::TooMuch(_)) = check(&t, &[], &edit) {
                        continue;
                    }
                    let with = t.with_edit(edit).0;
                    // How much it adds to the ground, along a line out.
                    let step = edit.reach_m() / 400.0;
                    let adds: Vec<f64> = (0..=400)
                        .map(|i| (dir + along * (i as f64 * step / r)).normalize().to_array())
                        .map(|p| with.height(p) - t.height(p))
                        .collect();
                    let steepest = adds.windows(2).map(|w| (w[1] - w[0]).abs() / step).fold(0.0, f64::max);
                    // Beyond the slope that was there, which is part of what
                    // is added where it is levelled.
                    let heights = |t: &Terrain| (0..=400).map(|i| t.height((dir + along * (i as f64 * step / r)).normalize().to_array())).collect::<Vec<_>>();
                    let beyond = heights(&with)
                        .windows(2)
                        .zip(heights(&t).windows(2))
                        .map(|(new, old)| ((new[1] - new[0]).abs() - (old[1] - old[0]).abs()) / step)
                        .fold(0.0, f64::max);
                    assert!(beyond <= MAX_STEEPNESS * 1.02, "{shape:?}: {beyond}");
                    if !matches!(shape, EditShape::Flatten { .. }) {
                        assert!(steepest <= steepness(&edit) * 1.02 + 0.01, "{shape:?}: {steepest}, not {}", steepness(&edit));
                    }
                }
            }
        }
    }

    /// The Mun with these changes, one after another, each of them accepted
    /// but the last, which is asked for while the others are on their way.
    fn one_by_one(shapes: &[(f64, EditShape)]) -> Result<(), Refusal> {
        let t = mun();
        let v = &t.volumes()[0];
        let up = V3::from_array(v.opening);
        // The way the tube runs from its opening, for the longer of its ends.
        let along = V3::from_array(v.centre).normalize() - up;
        let along = (along - up * along.dot(up)).normalize();
        let mut others: Vec<Edit> = Vec::new();
        for (k, (x, shape)) in shapes.iter().enumerate() {
            let dir = (up + along * (x / t.planet().radius_m)).normalize().to_array();
            let edit = Edit { id: k as u64 + 1, dir, shape: *shape };
            let said = check(&t, &others, &edit);
            if k + 1 == shapes.len() {
                return said;
            }
            assert_eq!(said, Ok(()), "{k} of {shapes:?}");
            others.push(edit);
        }
        Ok(())
    }

    /// A change that leaves too thin a roof over a cave is refused, alone or
    /// after others that did not; what raises the ground over it, digs a
    /// little or is beside it is not.
    #[test]
    fn a_cave_keeps_its_roof() {
        let crater = |radius_m, depth_m| EditShape::Crater { radius_m, depth_m };
        let mound = |radius_m, height_m| EditShape::Mound { radius_m, height_m };
        for good in [
            (130.0, crater(40.0, 5.0)),
            (130.0, mound(60.0, 40.0)),
            (400.0, crater(100.0, 60.0)),
            // In the skylight, round its edge, and what buries it.
            (0.0, crater(20.0, 5.0)),
            (35.0, crater(10.0, 3.0)),
            (35.0, mound(20.0, 5.0)),
            (0.0, mound(100.0, 80.0)),
        ] {
            assert_eq!(one_by_one(&[good]), Ok(()), "{good:?}");
        }
        for bad in [
            &[(130.0, crater(40.0, 25.0))][..],
            &[(130.0, crater(100.0, 80.0))],
            // The skylight's edge dug down to where the cave widens, and a
            // lip built over the shaft, which narrows there.
            &[(35.0, crater(40.0, 25.0))],
            &[(0.0, mound(60.0, 40.0))],
            &[(130.0, crater(40.0, 8.0)), (130.0, crater(40.0, 8.0)), (130.0, crater(40.0, 8.0))],
            // Dug where the ground was raised first: no roof is left either.
            &[(130.0, mound(40.0, 5.0)), (130.0, crater(40.0, 30.0))],
        ] {
            let Err(Refusal::TooMuch(why)) = one_by_one(bad) else { panic!("{bad:?} is accepted") };
            assert!(why.contains("cave"), "{bad:?}: {why}");
        }
        // What was raised may be dug away again.
        assert_eq!(one_by_one(&[(130.0, mound(40.0, 25.0)), (130.0, crater(40.0, 25.0))]), Ok(()));
    }

    /// Needles, stacks and what cannot be seen are refused, with a reason.
    #[test]
    fn what_ground_cannot_be_is_refused() {
        let t = mun();
        let edit = |id, shape| Edit { id, dir: [1.0, 0.0, 0.0], shape };
        let mound = |id, radius_m, height_m| edit(id, EditShape::Mound { radius_m, height_m });
        assert_eq!(check(&t, &[], &mound(1, 100.0, 30.0)), Ok(()));
        for bad in [mound(1, f64::NAN, 1.0), mound(1, 100.0, -1.0), mound(1, 0.5, 0.1), Edit { dir: [0.0; 3], ..mound(1, 100.0, 1.0) }] {
            assert!(matches!(check(&t, &[], &bad), Err(Refusal::Invalid(_))), "{bad:?}");
        }
        let ground = t.height([1.0, 0.0, 0.0]);
        for steep in [mound(1, 20.0, 20_000.0), edit(1, EditShape::Crater { radius_m: 20.0, depth_m: 60.0 }), edit(1, EditShape::Flatten { radius_m: 50.0, height_m: ground + 2_000.0 })] {
            assert!(matches!(check(&t, &[], &steep), Err(Refusal::TooMuch(_))), "{steep:?}");
        }
        // One on another until no more are taken: neither many nor steep.
        for height_m in [1.0, 100.0] {
            let mut others = Vec::new();
            while check(&t, &others, &mound(others.len() as u64 + 1, 100.0, height_m)).is_ok() {
                others.push(mound(others.len() as u64 + 1, 100.0, height_m));
            }
            assert!((2..=MAX_HERE).contains(&others.len()));
            assert!(others.iter().map(steepness).sum::<f64>() <= MAX_STEEPNESS_HERE);
            // Elsewhere there is room.
            assert_eq!(check(&t, &others, &Edit { dir: [0.0, 1.0, 0.0], ..mound(99, 100.0, 1.0) }), Ok(()));
        }
    }
}
