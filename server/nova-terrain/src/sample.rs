//! What the ground is at a place.

use std::sync::Arc;

use crate::edit::{self, Edit, EditError, Edits};
use crate::lava::{self, Lava};
use crate::math::{length, normalize, scale, sub, Detail, V};
use crate::relief::Grid;
use crate::sphere::{PatchKey, CELLS};
use crate::volume::{self, Volume};

/// How many ground materials there are. What each is, is the recipe's.
pub const MATERIALS: usize = 8;

/// The material steep ground shows, on every planet.
pub const ROCK: usize = 4;
/// The material that is a second rock where [`Planet::dark_rock`] says so.
pub const DARK_ROCK: usize = 7;

/// What a recipe says of a place.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub height_m: f64,
    /// Weights of each material, of any sum above zero.
    pub material: [f32; MATERIALS],
    /// The geological zone: an index into [`Planet::zones`].
    pub zone: u16,
}

#[derive(Clone, Debug)]
pub struct Planet {
    pub name: &'static str,
    pub radius_m: f64,
    /// The level of the finest patches.
    pub max_level: u8,
    /// What there is at the radius, if there is a sea.
    pub sea: Option<Sea>,
    /// None where there is no air.
    pub air: Option<Air>,
    pub seed: u64,
    /// No ground is farther from the radius than this.
    pub max_relief_m: f64,
    pub zones: &'static [&'static str],
    /// Each material's colour, linear.
    pub palette: [[f32; 3]; MATERIALS],
    /// Whether material [`DARK_ROCK`] is a second rock, which steep ground
    /// keeps its share of. If not, all of it turns to [`ROCK`].
    pub dark_rock: bool,
    pub surface: fn(&Planet, V, &mut Detail) -> Surface,
    /// The same over a grid, and what each leaves out, m: for less, and not to
    /// the bit. For drawing only.
    pub surfaces: fn(&Planet, &Grid) -> Vec<(Surface, f64)>,
    /// The file of its recipe: a globe kept on disk is made again when it
    /// changes ([`Planet::fingerprint`]).
    pub source: &'static [u8],
}

/// A sea as the globe has it, linear. The game's shader wants the same colours
/// (`Look.Sea`, plugins/Nova.Client/Planet/Looks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sea {
    pub deep: [f32; 3],
    pub shallows: [f32; 3],
}

/// The air in the pictures made without KSP (`examples/`), and nothing else:
/// in KSP the haze follows stock's own sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// Of what is far off, linear.
    pub colour: [f64; 3],
    /// Kerbin's is 0.9, Duna's 0.35.
    pub much: f64,
    /// Of the rim round the globe, as seen.
    pub rim: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub height_m: f64,
    pub material: [f32; MATERIALS],
    pub zone: u16,
    /// The most the finest ground can differ from this height by.
    pub omitted_m: f64,
}

/// A planet's ground.
#[derive(Clone, Debug)]
pub struct Terrain {
    planet: Planet,
    pub(crate) edits: Arc<Edits>,
    pub(crate) volumes: Arc<[Volume]>,
    pub(crate) openings: Arc<[PatchKey]>,
    pub(crate) lava: Option<Arc<Lava>>,
}

impl Terrain {
    /// The planet's ground with `edits` applied in id order. One that is not
    /// valid is left out; of two with one id the later stands.
    pub fn new(planet: Planet, edits: Vec<Edit>) -> Terrain {
        let mut t = Terrain { edits: Arc::default(), planet, volumes: Arc::new([]), openings: Arc::new([]), lava: None };
        t.lava = lava::of(&t.planet);
        t.volumes = volume::of(t.planet.name, t.planet.radius_m, t.planet.max_level, |dir| t.surface(dir, 0.0).height_m).into();
        t.edits = Arc::new(Edits::new(edits, t.planet.radius_m));
        t.openings = t.find_openings().into();
        t
    }
    /// In id order.
    pub fn edits(&self) -> &[Edit] {
        self.edits.list()
    }
    /// This ground with one more edit, or with the edit of its id replaced,
    /// and the finest patches that changed. An edit that is not valid changes
    /// nothing.
    ///
    /// The list can be very long, hundreds of thousands for the widest
    /// craters: a caller that holds the patches it has loaded should ask
    /// [`Terrain::edit_touches`] of those instead.
    pub fn with_edit(&self, edit: Edit) -> (Terrain, Vec<PatchKey>) {
        if !edit.is_valid() {
            return (self.clone(), Vec::new());
        }
        let level = self.planet.max_level;
        let was = self.edits().iter().find(|e| e.id == edit.id);
        let mut changed: Vec<PatchKey> = Vec::new();
        for e in was.into_iter().chain([&edit]).filter(|e| e.shown(self.spacing(level)) > 0.0) {
            changed.extend(edit::touching(e, level, self.planet.radius_m));
        }
        changed.sort_unstable();
        changed.dedup();
        let edits = self.edits().iter().copied().chain([edit]).collect();
        (Terrain::new(self.planet.clone(), edits), changed)
    }
    /// The least radius an edit is wholly drawn at, m: twice the distance
    /// between the finest vertices. A smaller one is there in part, and of
    /// half this or less nothing is.
    pub fn least_edit_radius_m(&self) -> f64 {
        2.0 * self.spacing(self.planet.max_level)
    }
    /// Whether an edit is one to accept, or why not. A terrain takes a valid
    /// one that is too small, though it may show nothing of it.
    pub fn check_edit(&self, edit: &Edit) -> Result<(), EditError> {
        let least_m = self.least_edit_radius_m();
        if !edit.is_valid() {
            Err(EditError::Malformed)
        } else if edit.radius_m() < least_m {
            Err(EditError::TooSmall { least_m })
        } else {
            Ok(())
        }
    }
    /// Whether an edit changes what is drawn of a patch, of any level: not
    /// if it is too small to show there. (Its patch's `error_m` then grows
    /// all the same.) To replace an edit, ask of the old and the new.
    pub fn edit_touches(&self, edit: &Edit, key: PatchKey) -> bool {
        edit.is_valid() && edit.shown(self.spacing(key.level.min(self.planet.max_level))) > 0.0 && edit::reaches(edit, key, self.planet.radius_m)
    }
    /// Whether an edit changes anything of a patch's mesh: what
    /// [`Terrain::edit_touches`] says, and what the mesh holds of its
    /// parent's, whose normals are made from two of its cells beyond it; and
    /// its skirts ([`Terrain::drops`]), which hang below what finer patches
    /// show at its sides of an edit too small for it.
    /// `error_m` alone changes wherever it [may lie under the
    /// patch](Terrain::edit_is_under).
    pub fn edit_redraws(&self, edit: &Edit, key: PatchKey) -> bool {
        let shown = |level: u8| edit.shown(self.spacing(level.min(self.planet.max_level))) > 0.0;
        self.edit_is_under(edit, key) && (shown(key.level) || shown(key.level + 2) && edit::reaches_a_side(edit, key, self.planet.radius_m))
    }
    /// Whether an edit reaches a patch or the two cells round it, shown there
    /// or not. If not, it reaches none of the patches within it either.
    pub fn edit_is_under(&self, edit: &Edit, key: PatchKey) -> bool {
        edit.is_valid() && edit::reaches_within(edit, key, self.planet.radius_m, 2)
    }
    /// The planet's lava, if it has any: where it flows, and how.
    pub fn lava(&self) -> Option<&Lava> {
        self.lava.as_deref()
    }
    /// How far the edits take ground `h` high from there, m.
    pub fn moved_m(&self, dir: V, h: f64, spacing_m: f64) -> f64 {
        if self.edits.list().is_empty() {
            return 0.0;
        }
        let mut detail = Detail::new(spacing_m.max(self.spacing(self.planet.max_level)));
        (self.edits.apply(dir, self.planet.radius_m, self.planet.max_relief_m, h, &mut [0.0; MATERIALS], &mut detail) - h).abs()
    }
    /// How far a place is from where the edits took lava `surface_m` high
    /// away, m, less than 0 where it is gone: inside a crater, and wherever
    /// the ground was moved by over [`crate::lava::MOVED_M`]. Infinite where
    /// no edit reaches.
    pub fn lava_left(&self, dir: V, surface_m: f64, spacing_m: f64) -> f64 {
        if self.edits.list().is_empty() {
            return f64::INFINITY;
        }
        let spacing_m = spacing_m.max(self.spacing(self.planet.max_level));
        let off = self.edits.off_holes(dir, self.planet.radius_m, surface_m, spacing_m, crate::lava::MOVED_M);
        if off <= 0.0 {
            return off;
        }
        // Edits that each move it by less may do so together.
        let moved = self.moved_m(dir, surface_m, spacing_m);
        if moved > 0.0 { off.min(edit::off_moved(moved, crate::lava::MOVED_M)) } else { off }
    }
    /// How far places are from where the edits took the lava lake's lava
    /// away, m, as [`Terrain::lava_left`] but known at any distance: `side`
    /// rows of `side` over a square about its middle, `half_m` each way, along
    /// `east` in a row and `north` from row to row. None if it is whole.
    pub fn lake_left(&self, middle: V, east: V, north: V, half_m: f64, side: usize) -> Option<Vec<f32>> {
        let r = self.planet.radius_m;
        let wide = 1.5 * half_m;
        let within = |more_m: f64| self.edits.list().iter().filter(move |e| length(sub(e.dir, middle)) * r < e.reach_m() + wide + more_m);
        within(0.0).next()?;
        let level = self.lava()?.at(middle, 0.0)?.surface_m;
        let near = self.edits.holes(within(LAKE_FAR_M), level, self.spacing(self.planet.max_level), crate::lava::MOVED_M);
        let at = |i: usize| (2.0 * i as f64 / (side - 1) as f64 - 1.0) * half_m / r;
        let left = |k: usize| {
            let (e, n) = (at(k % side), at(k / side));
            let dir = normalize(std::array::from_fn(|c| middle[c] + east[c] * e + north[c] * n));
            near.off(dir, r, self.planet.max_relief_m, LAKE_FAR_M) as f32
        };
        let all: Vec<f32> = (0..side * side).map(left).collect();
        all.iter().any(|m| *m < 0.0).then_some(all)
    }
    pub fn planet(&self) -> &Planet {
        &self.planet
    }
    /// The widest distance between a patch's vertices at `level`, m.
    pub fn spacing(&self, level: u8) -> f64 {
        PatchKey::side(level) * self.planet.radius_m / CELLS as f64
    }
    /// The ground in direction `dir` (unit), leaving out what is too small
    /// to show at `spacing_m`; never finer than the finest patches. Where a
    /// volume is open to the sky it is the floor the sky sees.
    pub fn sample(&self, dir: V, spacing_m: f64) -> Sample {
        self.pit(dir, spacing_m, self.surface(dir, spacing_m))
    }
    /// The surface's sample `s` with the volumes that are open there.
    pub(crate) fn pit(&self, dir: V, spacing_m: f64, mut s: Sample) -> Sample {
        for v in self.volumes.iter() {
            let p = scale(dir, self.planet.radius_m + s.height_m);
            if !v.near(p) {
                continue;
            }
            let rock = v.rock(p);
            let depth = v.depth(s.height_m + s.omitted_m);
            let floor = if rock < 0.0 { v.floor(dir, s.height_m) } else { s.height_m };
            let deep = s.height_m - floor;
            let w = Detail::new(spacing_m.max(self.spacing(self.planet.max_level))).shown(v.opening_m);
            // The finest ground may be across the opening's edge from this.
            let edge = if rock.abs() < 2.0 * s.omitted_m { depth } else { 0.0 };
            s.height_m -= w * deep;
            s.omitted_m += (1.0 - w) * deep + edge;
        }
        s
    }
    /// The ground as if every volume were closed.
    pub(crate) fn surface(&self, dir: V, spacing_m: f64) -> Sample {
        self.surface_and_recipe(dir, spacing_m).0
    }
    /// The same, and what the recipe alone left out.
    pub(crate) fn surface_and_recipe(&self, dir: V, spacing_m: f64) -> (Sample, f64) {
        let mut detail = Detail::new(spacing_m.max(self.spacing(self.planet.max_level)));
        let s = (self.planet.surface)(&self.planet, dir, &mut detail);
        self.finish(dir, s, detail)
    }
    /// The recipe's ground with the lava and the edits on it.
    pub(crate) fn finish(&self, dir: V, s: Surface, mut detail: Detail) -> (Sample, f64) {
        let sum: f32 = s.material.iter().sum();
        let mut material = if sum > 0.0 { s.material.map(|w| w / sum) } else { std::array::from_fn(|i| if i == 0 { 1.0 } else { 0.0 }) };
        let (made_m, on_lava) = self.lava.as_ref().map_or((s.height_m, false), |l| l.shape(dir, s.height_m, &mut material, &mut detail));
        let zone = if on_lava { lava::ZONE } else { s.zone };
        let recipe_m = detail.omitted_m;
        let height_m = self.edits.apply(dir, self.planet.radius_m, self.planet.max_relief_m, made_m, &mut material, &mut detail);
        (Sample { height_m, material, zone, omitted_m: detail.omitted_m }, recipe_m)
    }
    /// The finest ground's height above the radius, m.
    pub fn height(&self, dir: V) -> f64 {
        self.sample(dir, 0.0).height_m
    }
}

/// [`Terrain::lake_left`] counts no farther than this, m: what the client
/// keeps of it goes no farther.
const LAKE_FAR_M: f64 = 1000.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{EditShape, HOLES};
    use crate::math::{hash, unit};
    use crate::recipe;

    const SIDE: usize = 65;
    const HALF_M: f64 = 363.0;

    /// The lake's middle, east and north.
    fn axes(t: &Terrain) -> [V; 3] {
        let l = t.lava().unwrap();
        let up = l.direction(l.streams().iter().filter(|s| s.age == lava::Age::Live).map(|s| s.nodes[0]).max_by(|a, b| a.wide_m.total_cmp(&b.wide_m)).unwrap().at);
        let east = normalize([-up[1], up[0], 0.0]);
        let north = [up[1] * east[2] - up[2] * east[1], up[2] * east[0] - up[0] * east[2], up[0] * east[1] - up[1] * east[0]];
        [up, east, north]
    }
    fn place([up, east, north]: [V; 3], e: f64, n: f64) -> V {
        normalize(std::array::from_fn(|c| up[c] + (east[c] * e + north[c] * n) / 600_000.0))
    }
    /// `n` edits of every shape, their middles within `within_m` of the lake's.
    fn some(at: [V; 3], n: u64, seed: u64, within_m: f64) -> Vec<Edit> {
        (0..n)
            .map(|i| {
                let h = hash(seed, i as i64, 0, 0);
                let r = |k: u64| unit(h, k);
                let (radius_m, tall) = (15.0 + 90.0 * r(0), 0.2 + 15.0 * r(1) * r(1));
                let shape = match i % 4 {
                    0 | 1 => EditShape::Crater { radius_m, depth_m: tall },
                    2 => EditShape::Mound { radius_m, height_m: tall },
                    _ => EditShape::Flatten { radius_m, height_m: 700.0 * r(4) },
                };
                Edit { id: i + 1, dir: place(at, (2.0 * r(2) - 1.0) * within_m, (2.0 * r(3) - 1.0) * within_m), shape }
            })
            .collect()
    }

    /// What is left of the lake is what every edit's hole, and the ground they
    /// move together, leave at each place: as asked of one place at a time.
    #[test]
    fn what_is_left_of_the_lake_is_what_each_edit_leaves() {
        let bare = Terrain::new(recipe::kerbin(), Vec::new());
        let at = axes(&bare);
        let level = bare.lava().unwrap().at(at[0], 0.0).unwrap().surface_m;
        for (n, within_m) in [(1, 100.0), (2, 200.0), (9, 500.0), (40, 400.0), (60, 5000.0)] {
            let edits = some(at, n, n, within_m);
            let t = Terrain::new(recipe::kerbin(), edits.clone());
            let spacing = t.spacing(t.planet.max_level);
            let Some(left) = t.lake_left(at[0], at[1], at[2], HALF_M, SIDE) else { panic!("{n} edits took nothing") };
            for (k, left) in left.into_iter().enumerate() {
                let to = |i: usize| (2.0 * i as f64 / (SIDE - 1) as f64 - 1.0) * HALF_M;
                let dir = place(at, to(k % SIDE), to(k / SIDE));
                let holes = edits.iter().map(|e| (e, e.hole_m(level, spacing, lava::MOVED_M))).filter(|(_, m)| *m > 0.0);
                let off = holes.map(|(e, m)| length(sub(dir, e.dir)) * t.planet.radius_m - m).fold(f64::INFINITY, f64::min);
                let want = off.min(t.lava_left(dir, level, 0.0)).min(LAKE_FAR_M);
                assert!((f64::from(left) - want).abs() < 1e-3, "{n} edits, place {k}: {left} m for {want}");
            }
        }
    }

    /// Edits that cannot reach the lake cost it nothing but being passed
    /// over, and each of the others is worked out once.
    #[test]
    fn an_edits_hole_in_the_lake_is_worked_out_once() {
        let bare = Terrain::new(recipe::kerbin(), Vec::new());
        let at = axes(&bare);
        let near = some(at, 4, 1, 100.0);
        let far = (0..200).map(|i| Edit { id: 100 + i, dir: place(at, 4000.0 + 900.0 * i as f64, 50.0), shape: near[0].shape });
        let t = Terrain::new(recipe::kerbin(), near.iter().copied().chain(far).collect());
        let before = HOLES.with(|n| n.get());
        assert!(t.lake_left(at[0], at[1], at[2], HALF_M, SIDE).is_some());
        let worked = HOLES.with(|n| n.get()) - before;
        assert!(worked <= near.len(), "{worked} holes were worked out for {} edits on the lake", near.len());
    }

    /// Not a check: what [`Terrain::lake_left`] costs.
    #[test]
    #[ignore]
    fn how_long_the_lake_takes() {
        let at = axes(&Terrain::new(recipe::kerbin(), Vec::new()));
        for (n, within_m) in [(1, 100.0), (10, 300.0), (100, 300.0), (1000, 300.0), (10, 100_000.0), (100, 100_000.0), (1000, 100_000.0)] {
            let mut edits = some(at, n, 5, within_m);
            edits[0].dir = at[0];
            let t = Terrain::new(recipe::kerbin(), edits);
            let took = (0..9).map(|_| {
                let start = std::time::Instant::now();
                assert!(t.lake_left(at[0], at[1], at[2], HALF_M, SIDE).is_some());
                start.elapsed().as_secs_f64() * 1e3
            });
            println!("{n} edits within {within_m} m: {:.2} ms", took.fold(f64::MAX, f64::min));
        }
    }
}
