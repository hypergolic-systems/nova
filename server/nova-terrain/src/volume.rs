//! Ground that is not a height: a cave, as a bounded volume of rock and
//! air under the surface, open to the sky where its air reaches it.
//!
//! A volume is meshed on a grid that is the finest patches' own: its
//! columns stand on their vertices and its first layer hangs from the
//! ground. Where the air reaches the ground a finest patch leaves out whole
//! cells, and the volume's first layer has air under exactly those cells,
//! so the walls begin at the very vertices the patch's hole ends at. Those
//! vertices leave the lattice, to lie where the air begins, or the
//! edge would be a staircase; one function moves them for both sides
//! (`Terrain::rim`). There is no seam to fit: the join is the grid's.
//!
//! The mesh is a surface net: one quad for each face between a rock and an
//! air cell, its corners moved to the average of the places the rock ends
//! round them. Marching cubes would put its vertices on the grid's edges,
//! none of them a patch's vertex; dual contouring would keep edges sharper
//! for the price of a density gradient and a solve at every vertex, which
//! rough rock does not need.
//!
//! A volume may be hundreds of metres deep, and then it has a second storey:
//! from some level down its cells are twice as wide, a quarter as many to a
//! wall. The storeys meet on that level as patch and volume do at the
//! ground: the upper one's last cells are air or rock as the lower one's first
//! are, its vertices there are the lower one's and the middles between them,
//! and the lower one's faces have those middles in their sides.
//!
//! Its air ends a fixed way above the ground the recipe gave it, narrowing
//! as it goes, so ground raised over an opening narrows it and then buries
//! it, and a mesh is never of more than the volume's own box.
//!
//! Coarser patches have no hole: they show the pit as a height, down to
//! what the sky sees of the floor (`Terrain::sample`).

use std::collections::BTreeMap;

use crate::edit::{self, Edit};
use crate::math::{add, cross, direction, dot, hash, length, noise, normalize, scale, smoothstep, sub, unit, V};
use crate::mesh::{single, PatchMesh};
use crate::planets::mohole;
use crate::sample::{Terrain, MATERIALS, ROCK};
use crate::sphere::{PatchKey, CELLS};

/// Where a planet has a volume. It stands on the height the recipe gives
/// its middle, whatever the edits. All of it must be within one face of the
/// cube, whose lattice its grid is.
struct Site {
    planet: &'static str,
    latitude: f64,
    longitude: f64,
    /// Where its x runs: degrees from north towards east.
    heading: f64,
    /// The box its air is within: x, y, and how far down and up, m. Up is
    /// how high ground must be raised to be sure to bury it.
    x: [f64; 2],
    y: [f64; 2],
    down: f64,
    up: f64,
    opening_m: f64,
    shape: Shape,
}
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// About how far a point is inside rock, m, and never more than twice
    /// that; below zero in air. The point is x, y and the height over the
    /// volume's datum.
    rock: fn(V) -> f64,
    /// Whether there may be air higher than the third within the fourth's
    /// metres of a column.
    column: fn(f64, f64, f64, f64) -> bool,
    /// The height its lower storey begins at, if it has one.
    lower: Option<f64>,
    /// How hot the rock is, 0 to 1, if any of it is.
    heat: Option<fn(V) -> f64>,
    /// The materials of a level place: what sifts in under the opening, and
    /// what lies there without.
    lies: [usize; 2],
}

/// Where the Mun's cave has its skylight.
pub const MUN_CAVE_LATITUDE: f64 = 5.25;
pub const MUN_CAVE_LONGITUDE: f64 = 31.5;

/// How far over the ground an opening's air begins to close, at 45 degrees:
/// raised ground narrows the opening, and buries it once it is over the
/// point.
pub(crate) const NARROWS_M: f64 = 12.0;

const SITES: [Site; 2] = [Site {
    planet: "Mun",
    latitude: MUN_CAVE_LATITUDE,
    longitude: MUN_CAVE_LONGITUDE,
    heading: 86.0,
    x: [-190.0, 240.0],
    y: [-75.0, 75.0],
    down: 78.0,
    up: NARROWS_M + SKYLIGHT + 18.0,
    opening_m: 68.0,
    shape: Shape { rock: lava_tube, column: lava_tube_column, lower: None, heat: None, lies: [0, 1] },
}, Site {
    planet: "Moho",
    latitude: 90.0,
    longitude: 0.0,
    heading: 0.0,
    x: mohole::BOX[0],
    y: mohole::BOX[1],
    down: -mohole::FLOOR + 14.0,
    up: NARROWS_M + mohole::MOUTH_M + 18.0,
    opening_m: 96.0,
    shape: Shape { rock: mohole::rock, column: mohole::column, lower: Some(mohole::DEEP), heat: Some(mohole::heat), lies: [5, 1] },
}];

/// A volume, set down on its planet.
#[derive(Clone, Debug)]
pub struct Volume {
    /// The middle of it, in body-fixed axes, and the radius round that
    /// everything of it is within, m, whatever the edits.
    pub centre: V,
    pub half_m: f64,
    /// The side of a cell of its mesh, about, m.
    pub cell_m: f64,
    /// The direction its opening is in, and how wide that is, m.
    pub opening: V,
    pub opening_m: f64,
    shape: Shape,
    axes: [V; 2],
    radius_m: f64,
    datum_m: f64,
    down_m: f64,
    up_m: f64,
    /// The finest cells it is under: their face, first and number.
    face: u8,
    level: u8,
    first: [i64; 2],
    cells: [usize; 2],
}

/// The volumes of a planet whose recipe's ground is `height`.
pub(crate) fn of(planet: &str, radius_m: f64, level: u8, height: impl Fn(V) -> f64) -> Vec<Volume> {
    SITES.iter().filter(|s| s.planet == planet).map(|s| Volume::new(s, radius_m, level, height(direction(s.latitude, s.longitude)))).collect()
}

impl Volume {
    /// How near a mesh is to the rock at the least, where its cells are the
    /// finest patches', m.
    pub const MARGIN_M: f64 = 1.5;
    fn new(site: &Site, radius_m: f64, level: u8, datum_m: f64) -> Volume {
        let up = direction(site.latitude, site.longitude);
        let east = normalize([-up[1], up[0], 0.0]);
        let north = cross(up, east);
        let (s, c) = (libm::sin(site.heading.to_radians()), libm::cos(site.heading.to_radians()));
        let x = add(scale(north, c), scale(east, s));
        let axes = [x, cross(up, x)];
        let r = radius_m + datum_m;
        let at = |x: f64, y: f64| normalize(add(scale(up, r), add(scale(axes[0], x), scale(axes[1], y))));
        // Straight lines on the ground are straight on a cube's face, so its
        // corners bound the box.
        let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| at(site.x[i], site.y[j]));
        let face = PatchKey::containing(up, 0).face;
        assert!(corners.iter().all(|d| PatchKey::containing(*d, 0).face == face), "a volume on {} is over a cube's edge", site.planet);
        let on = corners.map(|d| PatchKey::on_lattice(face, level, d));
        let low = |a: usize| on.iter().map(|p| p[a]).fold(f64::MAX, f64::min).floor() as i64 - 1;
        let high = |a: usize| on.iter().map(|p| p[a]).fold(f64::MIN, f64::max).ceil() as i64 + 1;
        let first = [low(0), low(1)];
        let middle = at((site.x[0] + site.x[1]) * 0.5, (site.y[0] + site.y[1]) * 0.5);
        let (dx, dy, dz) = (site.x[1] - site.x[0], site.y[1] - site.y[0], site.down + site.up);
        Volume {
            centre: scale(middle, r + (site.up - site.down) * 0.5),
            half_m: (dx * dx + dy * dy + dz * dz).sqrt() * 0.5 + 15.0,
            cell_m: PatchKey::side(level) * radius_m / CELLS as f64,
            opening: up,
            opening_m: site.opening_m,
            shape: site.shape,
            axes,
            radius_m,
            datum_m,
            down_m: site.down,
            up_m: site.up,
            face,
            level,
            first,
            cells: [(high(0) - first[0]) as usize, (high(1) - first[1]) as usize],
        }
    }
    /// Whether it has a lower storey.
    pub fn is_deep(&self) -> bool {
        self.shape.lower.is_some()
    }
    /// The side of the widest cells of its mesh, about, m.
    pub fn widest_cell_m(&self) -> f64 {
        if self.is_deep() { 2.0 * self.cell_m } else { self.cell_m }
    }
    /// Its mesh is this near the rock it stands for, m.
    pub fn margin_m(&self) -> f64 {
        if self.is_deep() { 2.0 * Volume::MARGIN_M } else { Volume::MARGIN_M }
    }
    /// How deep the floor may be under ground this high, m.
    pub(crate) fn depth(&self, height_m: f64) -> f64 {
        (height_m - (self.datum_m - self.down_m)).max(0.0)
    }
    /// A point in the volume's own axes.
    fn local(&self, p: V) -> V {
        [dot(p, self.axes[0]), dot(p, self.axes[1]), length(p) - self.radius_m - self.datum_m]
    }
    /// About how far a point is inside rock, m, taking everything outside
    /// the volume for rock and leaving the ground's surface out of it.
    pub(crate) fn rock(&self, p: V) -> f64 {
        if !self.near(p) {
            return f64::MAX;
        }
        let l = self.local(p);
        (self.shape.rock)(l).max(l[2] - self.up_m)
    }
    /// Whether it may have air above, at or below a point.
    pub(crate) fn near(&self, p: V) -> bool {
        // Cheap, and beyond the volume on any ground.
        let far = sub(p, scale(self.centre, dot(p, self.centre) / dot(self.centre, self.centre)));
        dot(p, self.centre) > 0.0 && dot(far, far) < self.half_m * self.half_m
    }
    /// The height over the radius that a grid of it need not go above: a few
    /// cells over its highest air.
    fn lid(&self) -> f64 {
        self.datum_m + self.up_m + 3.0 * self.cell_m
    }
    /// The highest rock under a point in air, as a height above the radius.
    pub(crate) fn floor(&self, dir: V, from_m: f64) -> f64 {
        let rock = |h: f64| self.rock(scale(dir, self.radius_m + h));
        // Steps of its own, so that it is the same floor from any height.
        let step = 0.75;
        let mut above = from_m;
        let mut k = ((from_m - self.datum_m) / step).ceil() - 1.0;
        while k * step > -self.down_m {
            let below = self.datum_m + k * step;
            let inside = rock(below);
            if inside >= 0.0 {
                let (mut a, mut b) = (above.min(below + step), below);
                for _ in 0..12 {
                    let m = 0.5 * (a + b);
                    if rock(m) >= 0.0 { b = m } else { a = m }
                }
                return b;
            }
            // The steps that no rock can be within reach of are passed over
            // (`Shape::rock`).
            k -= (-0.5 * inside / step).floor().max(1.0);
            above = self.datum_m + (k + 1.0) * step;
        }
        self.datum_m - self.down_m
    }
    /// Whether any of it is under a patch, of any level.
    pub fn is_under(&self, key: PatchKey) -> bool {
        let (first, last) = (self.first, [self.first[0] + self.cells[0] as i64, self.first[1] + self.cells[1] as i64]);
        let size = (CELLS as i64) << (self.level - key.level.min(self.level));
        let k = [key.x as i64 * size, key.y as i64 * size];
        key.face == self.face && (0..2).all(|a| k[a] < last[a] && k[a] + size > first[a])
    }
    fn corner(&self, i: usize, j: usize) -> V {
        PatchKey { face: self.face, level: self.level, x: 0, y: 0 }.direction(self.first[0] + i as i64, self.first[1] + j as i64)
    }
}

/// A finest vertex near a volume's opening.
pub(crate) enum Rim {
    /// The ground's, where the lattice has it.
    Ground,
    /// The ground's, moved to the hole's edge.
    Edge(V),
    /// In the hole: a cell with such a corner is left out.
    Open,
}

/// Of a cell with a corner in the hole, the triangle of ground its other
/// three make, anticlockwise from the sky: only if just the one is, and they
/// are not in line. Corners go along x, then y; places are body-fixed. The
/// patch has it as ground, and the volume, whose walls go round the cell,
/// has the underside of it.
pub(crate) fn corner_kept(places: [V; 4], open: [bool; 4]) -> Option<[usize; 3]> {
    const ROUND: [usize; 4] = [0, 2, 3, 1];
    if open.iter().filter(|o| **o).count() != 1 {
        return None;
    }
    let gone = ROUND.iter().position(|c| open[*c])?;
    let kept: [usize; 3] = std::array::from_fn(|i| ROUND[(gone + 1 + i) % 4]);
    let [a, b, c] = kept.map(|c| places[c]);
    (dot(cross(sub(b, a), sub(c, a)), normalize(a)) > 0.01).then_some(kept)
}

impl Terrain {
    pub fn volumes(&self) -> &[Volume] {
        &self.volumes
    }
    /// The finest patches a volume may be open to the sky within: all that
    /// are, and few that are not.
    pub fn openings(&self) -> &[PatchKey] {
        &self.openings
    }
    /// The volumes that lie under a patch, of any level.
    pub fn volumes_under(&self, key: PatchKey) -> Vec<usize> {
        (0..self.volumes.len()).filter(|i| self.volumes[*i].is_under(key)).collect()
    }
    /// Whether a volume may be open to the sky within a patch: true wherever
    /// one is, and of a patch or two beside. Drawn at the
    /// finest level such a patch has the hole; at a coarser one the pit is
    /// only a height. So these are worth drawing finest from farther away.
    pub fn meets_opening(&self, key: PatchKey) -> bool {
        self.openings.iter().any(|k| {
            let up = self.planet().max_level.saturating_sub(key.level);
            key.face == k.face && key.x == k.x >> up && key.y == k.y >> up
        })
    }
    /// The finest patches a volume may be open to the sky within: all that
    /// are, and few that are not.
    pub(crate) fn find_openings(&self) -> Vec<PatchKey> {
        let mut found = Vec::new();
        for (i, v) in self.volumes.iter().enumerate() {
            let edits: Vec<&Edit> = self.edits().iter().filter(|e| self.edit_touches_volume(e, i)).collect();
            let root = PatchKey { face: v.face, level: v.level, x: 0, y: 0 };
            let cells = CELLS as i64;
            let patches = |a: usize| v.first[a].div_euclid(cells)..=(v.first[a] + v.cells[a] as i64).div_euclid(cells);
            for y in patches(1) {
                for x in patches(0) {
                    let key = PatchKey { x: x as u32, y: y as u32, ..root };
                    let open = if edits.is_empty() {
                        key.distance(v.opening, 1) * v.radius_m < v.opening_m
                    } else {
                        // A small one may dig between the places looked at.
                        edits.iter().any(|e| e.reach_m() < 40.0 && edit::reaches(e, key, v.radius_m)) || self.may_open(v, key)
                    };
                    if open {
                        found.push(key);
                    }
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }
    /// Looks at every fourth vertex, and allows for what the ground and the
    /// rock may do between them.
    fn may_open(&self, v: &Volume, key: PatchKey) -> bool {
        const STEP: usize = 4;
        const M: usize = CELLS / STEP + 1;
        let at = |i: usize| key.direction((i % M * STEP) as i64, (i / M * STEP) as i64);
        let near = |i: usize| {
            let l = v.local(scale(at(i), v.radius_m + v.datum_m));
            (v.shape.column)(l[0], l[1], f64::MIN, 6.0 * v.cell_m)
        };
        if !(0..M * M).any(near) {
            return false;
        }
        let heights: Vec<f64> = (0..M * M).map(|i| self.surface(at(i), 0.0).height_m).collect();
        (0..M * M).any(|i| {
            let (x, y) = (i % M, i / M);
            let steps = [(x > 0, i.wrapping_sub(1)), (x + 1 < M, i + 1), (y > 0, i.wrapping_sub(M)), (y + 1 < M, i + M)];
            let climb = steps.iter().filter(|(is, _)| *is).map(|(_, k)| (heights[*k] - heights[i]).abs()).fold(0.0, f64::max);
            v.rock(scale(at(i), v.radius_m + heights[i])) < STEP as f64 * v.cell_m + climb
        })
    }
    /// Whether an edit may change a volume's mesh.
    pub fn edit_touches_volume(&self, edit: &Edit, i: usize) -> bool {
        let v = &self.volumes[i];
        edit.is_valid() && length(sub(scale(edit.dir, length(v.centre)), v.centre)) < edit.reach_m() + v.half_m
    }
    /// Whether a point, in body-fixed axes, is above the ground or in a
    /// volume's air. Within `margin_m` of the rock counts as open: a mesh is
    /// a little off the rock it stands for.
    pub fn is_open(&self, p: V, margin_m: f64) -> bool {
        let up = length(p);
        if up <= 0.0 {
            return false;
        }
        self.volumes.iter().any(|v| v.rock(p) < margin_m) || up - self.planet().radius_m > self.surface(scale(p, 1.0 / up), 0.0).height_m - margin_m
    }
    /// How thick the rock is under the ground, `height_m` up in `dir`, down
    /// to a volume's air, m: 0 where that is open there, infinite where there
    /// is none within `most_m`.
    pub fn roof_m(&self, dir: V, height_m: f64, most_m: f64) -> f64 {
        self.roof(dir, height_m, most_m, false)
    }
    /// The same, but where there is no air straight under it and a mesh of
    /// some may be beside: down to about where that is, never infinite.
    pub fn roof_beside_m(&self, dir: V, height_m: f64, most_m: f64) -> f64 {
        self.roof(dir, height_m, most_m, true)
    }
    fn roof(&self, dir: V, height_m: f64, most_m: f64, beside: bool) -> f64 {
        let mut down = 0.0;
        let mut near = f64::INFINITY;
        while down < most_m {
            let p = scale(dir, self.planet().radius_m + height_m - down);
            let rock = self.volumes.iter().map(|v| v.rock(p)).fold(f64::MAX, f64::min);
            if rock < 0.0 {
                return down;
            }
            // A mesh is off by its margin, and ground's cells are flat.
            if beside && near.is_infinite() && self.volumes.iter().any(|v| rock < 3.0 * v.widest_cell_m() && v.near(p)) {
                near = down;
            }
            // `rock` is about a distance: never twice one.
            down += STEP_M.max(0.5 * rock);
        }
        return near;
        const STEP_M: f64 = 0.1;
    }
    /// Whether an edit leaves less than `least_m` of rock over a volume's air
    /// where there was more, or where it was open. `before` is this ground
    /// without it. Looked for at the finest patches' vertices, which their
    /// ground is flat between; and not at those beside an opening, whose edge
    /// thins to nothing however steep its walls are.
    pub fn thins_roof(&self, before: &Terrain, edit: &Edit, least_m: f64) -> bool {
        (0..self.volumes.len()).filter(|i| self.edit_touches_volume(edit, *i)).any(|i| {
            let v = &self.volumes[i];
            let [nx, ny] = v.cells.map(|n| n as i64);
            let roof = |t: &Terrain, i: i64, j: i64| {
                let dir = v.corner(i as usize, j as usize);
                t.roof_m(dir, t.surface(dir, 0.0).height_m, least_m)
            };
            (1..ny).flat_map(|j| (1..nx).map(move |i| (i, j))).any(|(i, j)| {
                let dir = v.corner(i as usize, j as usize);
                let l = v.local(scale(dir, v.radius_m + v.datum_m));
                if length(sub(dir, edit.dir)) * v.radius_m > edit.reach_m() || !(v.shape.column)(l[0], l[1], f64::MIN, 0.0) {
                    return false;
                }
                let new = roof(self, i, j);
                if new == 0.0 || new >= least_m {
                    return false;
                }
                let old = roof(before, i, j);
                (old == 0.0 || new < old) && (-1..=1).all(|a| (-1..=1).all(|b| roof(self, i + a, j + b) > 0.0))
            })
        })
    }
    /// Whether a point is in a volume's air (or within `margin_m` of it) and
    /// under where the ground would be if every volume were closed: in the
    /// cave, not above it, also where the cave is open to the sky.
    pub fn is_in_volume(&self, p: V, margin_m: f64) -> bool {
        let up = length(p);
        up > 0.0 && self.volumes.iter().any(|v| v.rock(p) < margin_m) && up - self.planet().radius_m < self.surface(scale(p, 1.0 / up), 0.0).height_m
    }
    /// The same, within what a volume's mesh may be off the rock.
    pub fn is_in_volumes_mesh(&self, p: V) -> bool {
        self.volumes.iter().any(|v| v.near(p) && self.is_in_volume(p, v.margin_m()))
    }
    /// No rock of a volume whose air a point is in is nearer than this, m; 0
    /// where it is in none's.
    pub fn air_m(&self, p: V) -> f64 {
        (-0.5 * self.volumes.iter().map(|v| v.rock(p)).fold(f64::MAX, f64::min)).max(0.0)
    }
    /// How far of the way from `from`, in a volume's air, to `to` is open,
    /// keeping `margin_m` off the rock (less close to `from`, which may
    /// stand on it): 0 to 1, for a camera that looks at `from`. 1 where
    /// `from` is not in a volume: other ground does not count.
    pub fn open_way(&self, from: V, to: V, margin_m: f64) -> f64 {
        let way = sub(to, from);
        let far = length(way);
        if !far.is_finite() || far <= 0.0 || !self.is_in_volume(from, 0.0) {
            return 1.0;
        }
        let mut at = 0.0;
        while at < far {
            let p = add(from, scale(way, at / far));
            let margin = margin_m.min(0.3 * at);
            let air = -self.volumes.iter().map(|v| v.rock(p)).fold(f64::MAX, f64::min);
            if air < margin && !self.is_open(p, -margin) {
                return (at - STEP_M).max(0.0) / far;
            }
            // `rock` is about a distance: never twice one.
            at += STEP_M.max(0.5 * (air - margin));
        }
        return 1.0;
        const STEP_M: f64 = 0.25;
    }
    /// Whether the finest patches have a hole where the ground would be: to
    /// within a fraction of a cell at its edge.
    pub fn is_opening(&self, dir: V) -> bool {
        self.surface_rock(dir, self.surface(dir, 0.0).height_m) < 0.0
    }
    /// About how far inside rock the ground is, `height_m` up in `dir`, m;
    /// below zero where a volume's air is at it.
    pub(crate) fn surface_rock(&self, dir: V, height_m: f64) -> f64 {
        let p = scale(dir, self.planet().radius_m + height_m);
        self.volumes.iter().map(|v| v.rock(p)).fold(f64::MAX, f64::min)
    }
    /// What becomes of a finest vertex near a hole. The hole's edge crosses
    /// some of the lattice's sides; the nearer end of each goes to the
    /// crossing, so no vertex moves more than half a cell and no triangle
    /// folds over. `at` gives the direction and `surface_rock` of the vertex
    /// and of its four neighbours.
    ///
    /// Patches and volumes both ask this, of the same numbers.
    pub(crate) fn rim(&self, at: impl Fn(i64, i64) -> (V, f64)) -> Rim {
        let (here, rock) = at(0, 0);
        let (mut by, mut n) = ([0.0; 3], 0.0);
        for (i, j) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
            let (there, other) = at(i, j);
            if (rock < 0.0) != (other < 0.0) {
                let t = rock / (rock - other);
                if t < 0.5 || (t == 0.5 && rock >= 0.0) {
                    by = add(by, scale(sub(there, here), t));
                    n += 1.0;
                }
            }
        }
        if n == 0.0 {
            return if rock < 0.0 { Rim::Open } else { Rim::Ground };
        }
        let dir = normalize(add(here, scale(by, 1.0 / n)));
        Rim::Edge(scale(dir, self.planet().radius_m + self.surface(dir, 0.0).height_m))
    }

    /// A volume's rock against its air, about the volume's centre: closed
    /// but for the opening, whose edge is the vertices the finest patches'
    /// hole has there. It does not morph.
    pub fn volume_mesh(&self, i: usize) -> PatchMesh {
        Grid::new(self, &self.volumes[i]).mesh()
    }
}

/// Rock a volume's grid does not look at.
const DEEP: f32 = 9.0;

/// Cells of a volume in columns under the finest patches' cells, `layers`
/// deep, x and y as the face's and z down: a right-handed set.
struct Grid<'a> {
    terrain: &'a Terrain,
    volume: &'a Volume,
    /// Corners a side.
    n: [usize; 3],
    /// The ground at each column's corner: its direction and height, where
    /// there may be air near.
    ground: Vec<Option<(V, f64)>>,
    /// The ground's own `surface_rock` there.
    top: Vec<f64>,
    /// Whether the corner is in the hole there.
    open: Vec<bool>,
    /// How far inside rock each cell's middle is.
    rock: Vec<f32>,
    /// The storey under it. This one ends where that begins.
    lower: Option<Lower>,
}

/// The lower storey: level layers of cells twice as wide, x, y and z as the
/// upper's, on every other of the finest patches' vertices.
struct Lower {
    /// Its first corner, in its own cells from the face's.
    first: [i64; 2],
    n: [usize; 3],
    /// How far from the planet's centre it begins and ends, m.
    top_m: f64,
    bottom_m: f64,
    /// The direction of each column's corner.
    dirs: Vec<V>,
    rock: Vec<f32>,
}

/// The direction and `surface_rock` of the corner `a`, `b` from `i`, `j`.
fn lattice(v: &Volume, top: &[f64], nx: usize, i: usize, j: usize, a: i64, b: i64) -> (V, f64) {
    let (i, j) = ((i as i64 + a) as usize, (j as i64 + b) as usize);
    (v.corner(i, j), top[j * nx + i])
}

/// Where the rock ends about a corner that both rock and air meet at: the
/// mean of where it does between the middles `p` of the eight cells round it,
/// each `d` inside rock. None if it does not.
fn crossing(d: [f64; 8], p: [V; 8]) -> Option<V> {
    let (mut sum, mut n) = ([0.0; 3], 0.0);
    for a in 0..8usize {
        for bit in [1, 2, 4] {
            let b = a | bit;
            if b != a && (d[a] < 0.0) != (d[b] < 0.0) {
                sum = add(sum, add(p[a], scale(sub(p[b], p[a]), d[a] / (d[a] - d[b]))));
                n += 1.0;
            }
        }
    }
    (n > 0.0).then(|| scale(sum, 1.0 / n))
}

impl Lower {
    /// From `top_m` over the volume's datum down.
    fn new(volume: &Volume, top_m: f64) -> Lower {
        let first = volume.first.map(|f| f.div_euclid(2));
        let end: [i64; 2] = std::array::from_fn(|a| (volume.first[a] + volume.cells[a] as i64 + 1).div_euclid(2) + 1);
        let (nx, ny) = ((end[0] - first[0]) as usize + 1, (end[1] - first[1]) as usize + 1);
        let layers = ((top_m + volume.down_m) / (2.0 * volume.cell_m)).ceil().max(4.0) as usize;
        let root = PatchKey { face: volume.face, level: volume.level, x: 0, y: 0 };
        let dirs = (0..nx * ny).map(|c| root.direction(2 * (first[0] + (c % nx) as i64), 2 * (first[1] + (c / nx) as i64))).collect();
        let base = volume.radius_m + volume.datum_m;
        let mut l = Lower { first, n: [nx, ny, layers + 1], top_m: base + top_m, bottom_m: base - volume.down_m, dirs, rock: vec![DEEP; (nx - 1) * (ny - 1) * layers] };
        // The border is rock.
        l.fill(volume, [1, 1, 0], [nx - 2, ny - 2, layers - 1]);
        l
    }
    /// Works out the cells from `a` up to `b`: a block that no rock's edge
    /// can be in is all as its middle is (`Shape::rock`).
    fn fill(&mut self, volume: &Volume, a: [usize; 3], b: [usize; 3]) {
        let size: [usize; 3] = std::array::from_fn(|i| b[i].saturating_sub(a[i]));
        if size.contains(&0) {
            return;
        }
        let widest = if size[0] >= size[1] && size[0] >= size[2] { 0 } else if size[1] >= size[2] { 1 } else { 2 };
        let rock = |p: V| {
            let l = volume.local(p);
            (volume.shape.rock)(l).max(l[2] - volume.up_m)
        };
        if size[widest] > 3 {
            let (low, high) = (self.middle(a[0], a[1], a[2]), self.middle(b[0] - 1, b[1] - 1, b[2] - 1));
            // And a cell more each way, so that no cell beside it differs.
            let reach = 0.5 * length(sub(high, low)) + 4.0 * volume.cell_m;
            let d = rock(scale(add(low, high), 0.5));
            if 0.5 * d.abs() > reach {
                for k in a[2]..b[2] {
                    for j in a[1]..b[1] {
                        let row = (k * (self.n[1] - 1) + j) * (self.n[0] - 1);
                        self.rock[row + a[0]..row + b[0]].fill(d as f32);
                    }
                }
                return;
            }
            let half = a[widest] + size[widest] / 2;
            let (mut upto, mut from) = (b, a);
            (upto[widest], from[widest]) = (half, half);
            self.fill(volume, a, upto);
            self.fill(volume, from, b);
            return;
        }
        for k in a[2]..b[2] {
            for j in a[1]..b[1] {
                for i in a[0]..b[0] {
                    let d = rock(self.middle(i, j, k)) as f32;
                    self.rock[(k * (self.n[1] - 1) + j) * (self.n[0] - 1) + i] = d;
                }
            }
        }
    }
    fn rock(&self, i: usize, j: usize, k: usize) -> f32 {
        self.rock[(k * (self.n[1] - 1) + j) * (self.n[0] - 1) + i]
    }
    /// How far from the planet's centre a layer's top is.
    fn up(&self, down: f64) -> f64 {
        self.top_m + (self.bottom_m - self.top_m) * (down / (self.n[2] - 1) as f64)
    }
    fn middle(&self, i: usize, j: usize, k: usize) -> V {
        let dir = |i: usize, j: usize| self.dirs[j * self.n[0] + i];
        scale(add(add(dir(i, j), dir(i + 1, j)), add(dir(i, j + 1), dir(i + 1, j + 1))), 0.25 * self.up(k as f64 + 0.5))
    }
    fn vertex(&self, i: usize, j: usize, k: usize) -> V {
        // At its top the cells above are as those below: the edge is upright
        // there, and the vertex on the level the storeys meet at.
        let cell = |c: usize| (i - 1 + (c & 1), j - 1 + (c >> 1 & 1), if k == 0 { 0 } else { k - 1 + (c >> 2) });
        let at = crossing(
            std::array::from_fn(|c| { let (i, j, k) = cell(c); self.rock(i, j, k) as f64 }),
            std::array::from_fn(|c| { let (i, j, k) = cell(c); self.middle(i, j, k) }),
        );
        let at = at.unwrap_or_else(|| scale(self.dirs[j * self.n[0] + i], self.up(k as f64)));
        if k == 0 { scale(normalize(at), self.top_m) } else { at }
    }
}

/// How many layers of cells the upper storey has at least, under the lowest
/// ground there may be air under.
const LEAST_UPPER: f64 = 8.0;

impl Grid<'_> {
    fn new<'a>(terrain: &'a Terrain, volume: &'a Volume) -> Grid<'a> {
        let [cx, cy] = volume.cells;
        let mut n = [cx + 1, cy + 1, 0];
        let mut lower = volume.shape.lower;
        let (mut ground, mut top, mut highest);
        loop {
            ground = vec![None; n[0] * n[1]];
            top = vec![f64::MAX; n[0] * n[1]];
            highest = f64::MIN;
            let mut lowest = f64::MAX;
            for j in 0..n[1] {
                for i in 0..n[0] {
                    let dir = volume.corner(i, j);
                    let l = volume.local(scale(dir, volume.radius_m + volume.datum_m));
                    if (volume.shape.column)(l[0], l[1], lower.unwrap_or(f64::MIN), 6.0 * volume.cell_m) {
                        let h = terrain.surface(dir, 0.0).height_m;
                        ground[j * n[0] + i] = Some((dir, h));
                        highest = highest.max(h);
                        lowest = lowest.min(h - volume.datum_m);
                        top[j * n[0] + i] = terrain.surface_rock(dir, h);
                    }
                }
            }
            // Ground dug down to the lower storey sends that deeper.
            match lower {
                Some(z) if lowest < z + LEAST_UPPER * volume.cell_m => lower = Some(lowest - 2.0 * LEAST_UPPER * volume.cell_m).filter(|z| *z > LEAST_UPPER * volume.cell_m - volume.down_m),
                _ => break,
            }
        }
        let lower = lower.map(|z| Lower::new(volume, z));
        let down = lower.as_ref().map_or(volume.datum_m - volume.down_m, |l| l.top_m - volume.radius_m);
        // The tallest column's layers are a cell thick.
        let layers = ((highest.min(volume.lid()) - down) / volume.cell_m).ceil().max(4.0) as usize;
        n[2] = layers + 1;
        let open: Vec<bool> = (0..n[0] * n[1])
            .map(|c| {
                let (i, j) = (c % n[0], c / n[0]);
                // Nothing is open at the border.
                i > 0 && j > 0 && i < n[0] - 1 && j < n[1] - 1 && matches!(terrain.rim(|a, b| lattice(volume, &top, n[0], i, j, a, b)), Rim::Open)
            })
            .collect();
        let mut grid = Grid { terrain, volume, n, ground, top, open, rock: vec![DEEP; cx * cy * layers], lower };
        for j in 1..cy - 1 {
            for i in 1..cx - 1 {
                let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (j + b) * n[0] + i + a);
                if corners.iter().any(|c| grid.ground[*c].is_none()) {
                    continue;
                }
                // The rule a finest patch leaves out cells by.
                let hole = corners.iter().any(|c| grid.open[*c]);
                for k in 0..layers - 1 {
                    let l = volume.local(grid.middle(i, j, k));
                    let mut d = (volume.shape.rock)(l).max(l[2] - volume.up_m) as f32;
                    if k == 0 {
                        // Where the rule and the rock differ the edge is
                        // as near this cell's middle as may be.
                        d = if hole { d.min(-0.05) } else { d.max(0.05) };
                    }
                    grid.rock[(k * cy + j) * cx + i] = d;
                }
            }
        }
        grid.meet();
        grid
    }
    /// Makes the last layer of the upper storey as the first of the lower
    /// is; where only one of them was looked at both are rock.
    fn meet(&mut self) {
        let Some(l) = &mut self.lower else { return };
        let ([cx, cy], k) = ([self.n[0] - 1, self.n[1] - 1], self.n[2] - 2);
        for j in 0..l.n[1] - 1 {
            for i in 0..l.n[0] - 1 {
                let slot = j * (l.n[0] - 1) + i;
                let four: [Option<(usize, usize)>; 4] = std::array::from_fn(|c| {
                    let at = |a: usize, i: usize, c: usize| usize::try_from(2 * (l.first[a] + i as i64) + c as i64 - self.volume.first[a]).ok();
                    let (i, j) = (at(0, i, c & 1)?, at(1, j, c >> 1)?);
                    let seen = i > 0 && j > 0 && i < cx - 1 && j < cy - 1 && [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|(a, b)| self.ground[(j + b) * (cx + 1) + i + a].is_some());
                    seen.then_some((i, j))
                });
                if four.contains(&None) {
                    l.rock[slot] = l.rock[slot].max(0.05);
                }
                for (i, j) in four.into_iter().flatten() {
                    self.rock[(k * cy + j) * cx + i] = l.rock[slot];
                }
            }
        }
    }
    fn rock(&self, i: usize, j: usize, k: usize) -> f32 {
        self.rock[(k * (self.n[1] - 1) + j) * (self.n[0] - 1) + i]
    }
    /// The direction and height of a column's corner, `down` layers down.
    /// The first layer hangs from the ground and the last is level.
    fn corner(&self, i: usize, j: usize, down: f64) -> V {
        let (dir, ground) = self.ground[j * self.n[0] + i].unwrap_or_else(|| (self.volume.corner(i, j), self.volume.datum_m));
        let v = self.volume;
        // Only as high as there may be air, and ground dug below the volume
        // still has rock under it.
        let ground = ground.min(v.lid());
        let bottom = self.lower.as_ref().map_or((v.datum_m - v.down_m).min(ground - 20.0), |l| l.top_m - v.radius_m);
        scale(dir, v.radius_m + ground + (bottom - ground) * (down / (self.n[2] - 1) as f64))
    }
    fn middle(&self, i: usize, j: usize, k: usize) -> V {
        let down = k as f64 + 0.5;
        let sum = add(add(self.corner(i, j, down), self.corner(i + 1, j, down)), add(self.corner(i, j + 1, down), self.corner(i + 1, j + 1, down)));
        scale(sum, 0.25)
    }
    /// The lower storey's corner that the upper one's `i`, `j` is on or
    /// between, and how much farther the next is that it is between.
    fn below(&self, l: &Lower, i: usize, j: usize) -> ([usize; 2], [usize; 2]) {
        let at = [i, j].map(|c| c as i64);
        let on: [i64; 2] = std::array::from_fn(|a| self.volume.first[a] + at[a] - 2 * l.first[a]);
        (on.map(|c| (c / 2) as usize), on.map(|c| (c % 2) as usize))
    }
    /// Where the rock ends about a corner that both rock and air meet at.
    fn vertex(&self, i: usize, j: usize, k: usize) -> V {
        if k == 0 {
            // The finest patches' own vertex.
            return match self.terrain.rim(|a, b| lattice(self.volume, &self.top, self.n[0], i, j, a, b)) {
                Rim::Edge(p) => p,
                // Where the ground is, however high.
                _ => self.ground[j * self.n[0] + i].map_or_else(|| self.corner(i, j, 0.0), |(dir, h)| scale(dir, self.volume.radius_m + h)),
            };
        }
        if let Some(l) = self.lower.as_ref().filter(|_| k == self.n[2] - 1) {
            let ([i, j], [a, b]) = self.below(l, i, j);
            let p = l.vertex(i, j, 0);
            return if a + b == 0 { p } else { scale(add(p, l.vertex(i + a, j + b, 0)), 0.5) };
        }
        let cell = |c: usize| (i - 1 + (c & 1), j - 1 + (c >> 1 & 1), k - 1 + (c >> 2));
        let (d, p): ([f64; 8], [V; 8]) = (std::array::from_fn(|c| { let (i, j, k) = cell(c); self.rock(i, j, k) as f64 }), std::array::from_fn(|c| { let (i, j, k) = cell(c); self.middle(i, j, k) }));
        crossing(d, p).unwrap_or_else(|| self.corner(i, j, k as f64))
    }

    fn mesh(&self) -> PatchMesh {
        let [nx, ny, nz] = self.n;
        let centre = self.volume.centre;
        let mut index = vec![u32::MAX; nx * ny * nz];
        // Each vertex's column and how many layers it is down: as many as
        // there can be in the lower storey.
        let mut corners: Vec<[usize; 3]> = Vec::new();
        let mut places: Vec<V> = Vec::new();
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        let last = if self.lower.is_some() { nz - 1 } else { nz - 2 };
        for k in 0..last {
            for j in 1..ny - 2 {
                for i in 1..nx - 2 {
                    if self.rock(i, j, k) >= 0.0 {
                        continue;
                    }
                    faces([i, j, k], |to| {
                        // The sky, and the lower storey, which is air there too.
                        to[2].checked_sub(1).is_some_and(|k| k < nz - 1 && self.rock(to[0], to[1], k) >= 0.0)
                    }, |round, turned| {
                        let mut round = round.map(|c| {
                            let slot = &mut index[(c[2] * ny + c[1]) * nx + c[0]];
                            if *slot == u32::MAX {
                                *slot = places.len() as u32;
                                places.push(sub(self.vertex(c[0], c[1], c[2]), centre));
                                corners.push(c);
                            }
                            *slot
                        });
                        if turned {
                            round.reverse();
                        }
                        quad(round, &places, &mut triangles);
                    });
                }
            }
        }
        if let Some(l) = &self.lower {
            self.lower_mesh(l, &index, &mut corners, &mut places, &mut triangles);
        }
        let mut normals = vec![[0.0; 3]; places.len()];
        for t in &triangles {
            let [a, b, c] = t.map(|i| places[i as usize]);
            let n = cross(sub(b, a), sub(c, a));
            for i in t {
                normals[*i as usize] = add(normals[*i as usize], n);
            }
        }
        let mut normals: Vec<V> = normals.into_iter().map(normalize).collect();
        // The undersides of the ground's corners in the hole's edge, which
        // are not part of the walls' roundness.
        for j in 1..ny - 2 {
            for i in 1..nx - 2 {
                let four = [[i, j, 0], [i + 1, j, 0], [i, j + 1, 0], [i + 1, j + 1, 0]];
                let open = four.map(|c| self.open[c[1] * nx + c[0]]);
                if !open.contains(&true) {
                    continue;
                }
                if let Some(kept) = corner_kept(four.map(|c| self.vertex(c[0], c[1], 0)), open) {
                    let [a, b, c] = kept.map(|k| {
                        let c = four[k];
                        let slot = &mut index[c[1] * nx + c[0]];
                        if *slot == u32::MAX {
                            *slot = places.len() as u32;
                            places.push(sub(self.vertex(c[0], c[1], c[2]), centre));
                            corners.push(c);
                            normals.push(scale(self.volume.opening, -1.0));
                        }
                        *slot
                    });
                    triangles.push([a, c, b]);
                }
            }
        }
        let material = corners.iter().zip(&places).zip(&normals).map(|((c, p), n)| self.material(*c, add(*p, centre), *n)).collect();
        let positions: Vec<[f32; 3]> = places.iter().map(|p| single(*p)).collect();
        PatchMesh {
            centre,
            morph: positions.clone(),
            positions,
            morph_normals: normals.iter().map(|n| single(*n)).collect(),
            glow: self.glow(&places, &normals, &triangles),
            normals: normals.into_iter().map(single).collect(),
            material,
            triangles,
            bounds_m: places.iter().map(|p| length(*p)).fold(0.0, f64::max) as f32,
            error_m: 0.0,
        }
    }
    /// The lower storey's walls, joined to the upper's, whose vertices are at
    /// `above`.
    fn lower_mesh(&self, l: &Lower, above: &[u32], corners: &mut Vec<[usize; 3]>, places: &mut Vec<V>, triangles: &mut Vec<[u32; 3]>) {
        let ([ux, uy, uz], [nx, ny, nz]) = (self.n, l.n);
        let mut index = vec![u32::MAX; nx * ny * nz];
        // The upper storey's corner over twice this one's.
        let upper = |c: [usize; 2]| -> [usize; 2] { std::array::from_fn(|a| (2 * l.first[a] + c[a] as i64 - self.volume.first[a]).max(0) as usize) };
        let of_upper = |c: [usize; 2]| above[((uz - 1) * uy + c[1]) * ux + c[0]];
        for k in 0..nz - 2 {
            for j in 1..ny - 2 {
                for i in 1..nx - 2 {
                    if l.rock(i, j, k) >= 0.0 {
                        continue;
                    }
                    faces([i, j, k], |to| to[2].checked_sub(1).is_some_and(|k| l.rock(to[0], to[1], k) >= 0.0), |mut round, turned| {
                        if turned {
                            round.reverse();
                        }
                        let four = round.map(|c| {
                            let slot = &mut index[(c[2] * ny + c[1]) * nx + c[0]];
                            if *slot == u32::MAX && c[2] == 0 {
                                *slot = of_upper(upper([2 * c[0], 2 * c[1]]));
                            }
                            if *slot == u32::MAX {
                                *slot = places.len() as u32;
                                places.push(sub(l.vertex(c[0], c[1], c[2]), self.volume.centre));
                                let [i, j] = upper([2 * c[0], 2 * c[1]]);
                                corners.push([i.min(ux - 1), j.min(uy - 1), usize::MAX]);
                            }
                            *slot
                        });
                        // A side on the level the storeys meet at has a vertex
                        // of the upper's in its middle.
                        let side = (0..4).find(|s| round[*s][2] == 0 && round[(s + 1) % 4][2] == 0);
                        let middle = side.map(|s| (s, of_upper(upper(std::array::from_fn(|a| round[s][a] + round[(s + 1) % 4][a])))));
                        match middle.filter(|(_, m)| *m != u32::MAX) {
                            Some((s, m)) => triangles.extend((1..4).map(|t| [m, four[(s + t) % 4], four[(s + t + 1) % 4]])),
                            None => quad(four, places, triangles),
                        }
                    });
                }
            }
        }
    }
    /// Of each vertex how hot it is, and how much of the light of what is hot
    /// comes to it, 0 to 1: nothing where the volume is cold.
    fn glow(&self, places: &[V], normals: &[V], triangles: &[[u32; 3]]) -> Vec<[f32; 2]> {
        let Some(heat) = self.volume.shape.heat else { return Vec::new() };
        let hot: Vec<f64> = places.iter().map(|p| heat(self.volume.local(add(*p, self.volume.centre)))).collect();
        // What is hot, gathered in blocks: where, which way it faces, and how
        // much, m2.
        const BLOCK_M: f64 = 12.0;
        let mut lamps: BTreeMap<[i64; 3], (V, V, f64)> = BTreeMap::new();
        for t in triangles {
            let [a, b, c] = t.map(|i| places[i as usize]);
            let mean = t.iter().map(|i| hot[*i as usize]).sum::<f64>() / 3.0;
            if mean < 0.15 {
                continue;
            }
            let n = scale(cross(sub(b, a), sub(c, a)), 0.5 * mean * mean);
            let (middle, much) = (scale(add(a, add(b, c)), 1.0 / 3.0), length(n));
            let lamp = lamps.entry(middle.map(|m| (m / BLOCK_M).floor() as i64)).or_insert(([0.0; 3], [0.0; 3], 0.0));
            *lamp = (add(lamp.0, scale(middle, much)), add(lamp.1, n), lamp.2 + much);
        }
        let lamps: Vec<(V, V, f64)> = lamps.into_values().filter(|l| l.2 > 0.0).map(|(at, n, much)| (scale(at, 1.0 / much), scale(n, 1.0 / much), much)).collect();
        places
            .iter()
            .zip(normals)
            .zip(&hot)
            .map(|((p, n), hot)| {
                let light: f64 = lamps
                    .iter()
                    .map(|(at, facing, much)| {
                        let to = sub(*at, *p);
                        let d2 = dot(to, to);
                        // Rock is between those far apart, more often than not.
                        if d2 > 160.0 * 160.0 {
                            return 0.0;
                        }
                        let d = d2.sqrt().max(1e-6);
                        let (here, there) = (0.25 + 0.75 * (dot(*n, to) / d).max(0.0), 0.2 + 0.8 * (-dot(*facing, to) / d).max(0.0));
                        much * here * there / (d2 + 30.0) * smoothstep(160.0, 70.0, d)
                    })
                    .sum();
                [*hot as f32, (1.0 - libm::exp(-light)) as f32]
            })
            .collect()
    }
    /// Bare rock on walls and roof, what fell in on what is level, and the
    /// ground's own materials at the rim, fading over a few metres.
    fn material(&self, c: [usize; 3], p: V, n: V) -> [f32; MATERIALS] {
        let up = normalize(p);
        let level = smoothstep(0.75, 0.93, dot(n, up)) as f32;
        let mut m = [0.0; MATERIALS];
        m[ROCK] = 1.0 - level;
        let dir = self.volume.corner(c[0], c[1]);
        // Dust sifts in under the opening and thins out from there.
        let far = length(sub(up, self.volume.opening)) * self.volume.radius_m;
        let dust = smoothstep(2.2, 0.5, far / self.volume.opening_m) as f32;
        let [sifted, bare] = self.volume.shape.lies;
        m[sifted] = level * (0.25 + 0.45 * dust);
        m[bare] = level * (0.75 - 0.45 * dust);
        let rim = smoothstep(5.0, 0.0, c[2] as f64) as f32;
        if rim > 0.0 && self.ground[c[1] * self.n[0] + c[0]].is_some() {
            let top = self.terrain.surface(dir, 0.0).material;
            for (m, t) in m.iter_mut().zip(top) {
                *m += (t - *m) * rim;
            }
        }
        m
    }
}

/// The faces of an air cell that `is_rock` lies behind (asked with one more
/// layer than the cell's, so that what is above the first has a number): the
/// corners round each, anticlockwise from the air, or clockwise if the second
/// says so.
fn faces([i, j, k]: [usize; 3], is_rock: impl Fn([usize; 3]) -> bool, mut face: impl FnMut([[usize; 3]; 4], bool)) {
    for (axis, up) in [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)] {
        let mut to = [i, j, k + 1];
        if up {
            to[axis] += 1;
        } else {
            to[axis] -= 1;
        }
        if !is_rock(to) {
            continue;
        }
        // Round the face, seen from the end its axis points to: the air is at
        // the other where that is up.
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let round = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[a, b]| {
            let mut c = [i, j, k];
            c[axis] += up as usize;
            c[u] += a;
            c[v] += b;
            c
        });
        face(round, up);
    }
}

/// Two triangles of four corners, cut along the shorter diagonal.
fn quad([a, b, c, d]: [u32; 4], places: &[V], triangles: &mut Vec<[u32; 3]>) {
    let long = |p: u32, q: u32| { let e = sub(places[p as usize], places[q as usize]); dot(e, e) };
    if long(a, c) <= long(b, d) {
        triangles.extend([[a, b, c], [a, c, d]]);
    } else {
        triangles.extend([[a, b, d], [b, c, d]]);
    }
}

// ---- A lava tube under a mare, its roof fallen in at one place ----

/// Half the tube's width and height, and its middle under the plain.
const TUBE: [f64; 2] = [35.0, 26.0];
const TUBE_DOWN: f64 = 49.0;
/// Its floor: lava that ponded level.
const TUBE_FLOOR: f64 = -67.0;
/// Where the full tube ends, and the length it closes over.
const TUBE_ENDS: [f64; 2] = [-130.0, 180.0];
const TUBE_CLOSES: f64 = 45.0;
const SKYLIGHT: f64 = 35.0;

/// The tube's middle, which winds, and passes under the skylight's.
fn tube_y(x: f64) -> f64 {
    16.0 * libm::sin(x / 62.0) + 5.0 * libm::sin(x / 21.0)
}

fn lava_tube_column(x: f64, y: f64, _over: f64, margin: f64) -> bool {
    let within = |a: f64| a + margin;
    let past = (TUBE_ENDS[0] - x).max(x - TUBE_ENDS[1]);
    // Its middle is no steeper than one to two, so this is a little wide.
    (past < within(TUBE_CLOSES + 4.0) && (y - tube_y(x)).abs() < within(TUBE[0] + 9.0)) || (x * x + y * y).sqrt() < within(SKYLIGHT + 14.0)
}

/// The lesser of two, rounded where they are within `k` of each other.
pub(crate) fn soft_min(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// How far a place is outside a fallen block about the origin, `size` half
/// its length; `h` says how it lies and what shape it is.
pub(crate) fn block(h: u64, p: V, size: f64) -> f64 {
    let turned = normalize([unit(h, 5) - 0.5, unit(h, 6) - 0.5, 0.35 + unit(h, 7)]);
    let across = normalize(cross(turned, [unit(h, 8) - 0.5, unit(h, 9) - 0.5, 0.01]));
    let axes = [across, cross(turned, across), turned];
    let half = [size, size * (0.6 + 0.4 * unit(h, 10)), size * (0.45 + 0.4 * unit(h, 11))];
    let q: V = std::array::from_fn(|i| dot(p, axes[i]).abs() - half[i] + 0.3);
    length(q.map(|c| c.max(0.0))) + q[0].max(q[1]).max(q[2]).min(0.0) - 0.3
}

fn lava_tube([x, y, z]: V) -> f64 {
    const SEED: u64 = 0x4341_5645;
    let away = (x * x + y * y).sqrt();
    let wide = TUBE[0] + 4.0 * noise(SEED, [x / 55.0, 0.0, 0.5]);
    let tall = TUBE[1] + 2.5 * noise(SEED + 1, [x / 45.0, 0.0, 0.5]);
    let past = (TUBE_ENDS[0] - x).max(x - TUBE_ENDS[1]).max(0.0);
    // An ellipsoid's distance, about.
    let q = [past / TUBE_CLOSES, (y - tube_y(x)) / wide, (z + TUBE_DOWN) / tall];
    let slope = length([q[0] / TUBE_CLOSES, q[1] / wide, q[2] / tall]);
    let out = length(q);
    let mut air = if slope > 0.0 { out * (out - 1.0) / slope } else { -tall };
    // The shaft: ragged round, crumbled back at the top, and undercut.
    let round = 1.0 / away.max(1.0);
    let ragged = 4.0 * noise(SEED + 2, [x * round * 1.7, y * round * 1.7, z / 30.0]);
    let radius = SKYLIGHT + ragged + 7.0 * smoothstep(-9.0, 2.0, z) + 5.0 * smoothstep(-6.0, -20.0, z);
    let narrows = (away - radius + z - NARROWS_M) * std::f64::consts::FRAC_1_SQRT_2;
    air = soft_min(air, (away - radius).max(-TUBE_DOWN - z).max(narrows), 6.0);
    // Nothing below moves a wall more than this.
    const ROUGH: f64 = 4.0;
    if air > ROUGH {
        return air;
    }
    if air > -ROUGH {
        // Flow upon flow: beds that stand out or are eaten back.
        let bed = noise(SEED + 3, [x / 60.0, y / 60.0, z / 3.6]);
        air += 1.4 * noise(SEED + 4, [x / 11.0, y / 11.0, z / 8.0]) + 0.8 * noise(SEED + 5, [x / 4.6, y / 4.6, z / 3.8]) + 1.5 * bed;
    }
    if z > TUBE_FLOOR + 24.0 {
        return air;
    }
    // The floor, and what fell on it.
    let heap = smoothstep(42.0, 3.0, away);
    let floor = |x: f64, y: f64| TUBE_FLOOR + 0.35 * noise(SEED + 6, [x / 22.0, y / 22.0, 0.5]) + 10.0 * heap;
    let here = floor(x, y) + smoothstep(50.0, 32.0, away) * (1.3 * noise(SEED + 7, [x / 7.0, y / 7.0, 0.5]) + 0.6 * noise(SEED + 8, [x / 3.3, y / 3.3, 0.5]));
    let mut rock = -soft_min(-air, z - here, 5.0);
    // Blocks of roof, thick under the skylight, few elsewhere.
    const APART: f64 = 8.0;
    let cell = [(x / APART).floor() as i64, (y / APART).floor() as i64];
    for b in -1..=1 {
        for a in -1..=1 {
            let h = hash(SEED + 9, cell[0] + a, cell[1] + b, 0);
            let at = [((cell[0] + a) as f64 + unit(h, 0)) * APART, ((cell[1] + b) as f64 + unit(h, 1)) * APART];
            let near = smoothstep(62.0, 34.0, (at[0] * at[0] + at[1] * at[1]).sqrt());
            if unit(h, 2) > 0.035 + 0.75 * near {
                continue;
            }
            let size = 1.4 + 2.8 * unit(h, 3) * unit(h, 4) + 0.6 * near;
            let p = [x - at[0], y - at[1], z - (floor(at[0], at[1]) + 0.35 * size)];
            if length(p) > 1.8 * size + 3.0 {
                continue;
            }
            rock = rock.max(-block(h, p, size));
        }
    }
    rock
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe;

    fn volumes() -> Vec<(&'static str, Volume)> {
        SITES.iter().map(|s| (s.planet, Volume::new(s, recipe::by_name(s.planet).unwrap().radius_m, 13, 0.0))).collect()
    }
    /// From -1 to 1, the `k`th.
    fn any(k: usize) -> f64 {
        2.0 * unit(hash(7, k as i64, 0, 0), 0) - 1.0
    }

    /// What every walk through a volume goes by, and the blocks its grid
    /// leaves out: no wall is nearer than half of what `rock` says.
    #[test]
    fn no_wall_is_nearer_than_half_of_what_the_rock_says() {
        for (site, (name, v)) in SITES.iter().zip(volumes()) {
            // The Mun's is rough about its axis high up, where it closes over
            // raised ground; there is nothing there to step over.
            let top = if v.shape.lower.is_some() { site.up } else { NARROWS_M };
            let (mut worst, mut walls) = ((0.0f64, [0.0; 3]), 0);
            for i in 0..60_000 {
                let k = 6 * i;
                let across = |c: usize, [low, high]: [f64; 2]| 0.5 * (low + high) + 0.55 * (high - low) * any(k + c);
                let p = [across(0, site.x), across(1, site.y), across(2, [-site.down, top])];
                let here = (v.shape.rock)(p);
                // Straight to the wall, and any other way.
                let slope = std::array::from_fn(|a| {
                    let mut q = p;
                    q[a] += 0.5;
                    ((v.shape.rock)(q) - here) * -here.signum()
                });
                for way in [slope, [any(k + 3), any(k + 4), any(k + 5)]] {
                    let way = scale(normalize(way), here.abs() / 20.0);
                    let met = (1..40).find(|m| ((v.shape.rock)(add(p, scale(way, *m as f64))) < 0.0) != (here < 0.0));
                    let Some(m) = met else { continue };
                    walls += 1;
                    if 20.0 / m as f64 > worst.0 {
                        worst = (20.0 / m as f64, p);
                    }
                }
            }
            let (worst, at) = worst;
            println!("{name}: {walls} walls met, at worst {worst:.2} times as near as said, from {at:?}");
            assert!(walls > 1_000 && worst <= 2.0, "{name}: a wall {worst} times as near as said");
        }
    }

    /// Nothing the grid does not look at may be air.
    #[test]
    fn air_is_only_where_the_columns_and_the_box_say() {
        for (site, (name, v)) in SITES.iter().zip(volumes()) {
            for i in 0..400_000 {
                let k = 3 * i;
                let p = [1.2 * site.x[0].min(-site.x[1]) * any(k), 1.2 * site.y[0].min(-site.y[1]) * any(k + 1), 0.5 * (site.up - site.down) + 0.6 * (site.up + site.down) * any(k + 2)];
                if (v.shape.rock)(p).max(p[2] - site.up) >= 0.0 {
                    continue;
                }
                let within = |x: f64, [low, high]: [f64; 2]| x > low && x < high;
                assert!(within(p[0], site.x) && within(p[1], site.y) && p[2] > -site.down, "{name}: air at {p:?}, out of its box");
                assert!((v.shape.column)(p[0], p[1], p[2] - 0.1, 0.0), "{name}: air at {p:?}, where no column was said to have any");
            }
        }
    }

    /// A block left out is what it would be, worked out cell by cell.
    #[test]
    fn a_lower_storey_is_the_same_worked_out_cell_by_cell() {
        for (name, v) in volumes() {
            let Some(top) = v.shape.lower else { continue };
            let l = Lower::new(&v, top);
            let [nx, ny, nz] = l.n.map(|n| n - 1);
            for k in 0..nz - 1 {
                for j in 1..ny - 1 {
                    for i in 1..nx - 1 {
                        let d = v.rock(l.middle(i, j, k));
                        assert_eq!(l.rock(i, j, k) < 0.0, d < 0.0, "{name}: cell {i}, {j}, {k}");
                        // Beside a wall it is the very number.
                        let edge = [(i - 1, j, k), (i + 1, j, k), (i, j - 1, k), (i, j + 1, k), (i, j, k + 1)].iter().any(|(a, b, c)| (l.rock(*a, *b, *c) < 0.0) != (d < 0.0));
                        assert!(!edge || l.rock(i, j, k) == d as f32 || k + 2 == nz, "{name}: cell {i}, {j}, {k} of {nz} by a wall: {} and {d}", l.rock(i, j, k));
                    }
                }
            }
        }
    }
}
