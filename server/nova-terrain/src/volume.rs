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
//! Its air ends a fixed way above the ground the recipe gave it, narrowing
//! as it goes, so ground raised over an opening narrows it and then buries
//! it, and a mesh is never of more than the volume's own box.
//!
//! Coarser patches have no hole: they show the pit as a height, down to
//! what the sky sees of the floor (`Terrain::sample`).

use crate::edit::{self, Edit};
use crate::math::{add, cross, direction, dot, hash, length, noise, normalize, scale, smoothstep, sub, unit, V};
use crate::mesh::{single, PatchMesh};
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
    /// About how far a point is inside rock, m; below zero in air. The point
    /// is x, y and the height over the volume's datum.
    rock: fn(V) -> f64,
    /// Whether there may be air within some metres of a column.
    column: fn(f64, f64, f64) -> bool,
}

/// Where the Mun's cave has its skylight.
pub const MUN_CAVE_LATITUDE: f64 = 5.25;
pub const MUN_CAVE_LONGITUDE: f64 = 31.5;

const SITES: [Site; 1] = [Site {
    planet: "Mun",
    latitude: MUN_CAVE_LATITUDE,
    longitude: MUN_CAVE_LONGITUDE,
    heading: 86.0,
    x: [-190.0, 240.0],
    y: [-75.0, 75.0],
    down: 78.0,
    up: SHAFT_NARROWS + SKYLIGHT + 18.0,
    opening_m: 68.0,
    shape: Shape { rock: lava_tube, column: lava_tube_column },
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
            if rock(below) >= 0.0 {
                let (mut a, mut b) = (above.min(below + step), below);
                for _ in 0..12 {
                    let m = 0.5 * (a + b);
                    if rock(m) >= 0.0 { b = m } else { a = m }
                }
                return b;
            }
            above = below;
            k -= 1.0;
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
            (v.shape.column)(l[0], l[1], 6.0 * v.cell_m)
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
        let mut down = 0.0;
        while down < most_m {
            let p = scale(dir, self.planet().radius_m + height_m - down);
            let rock = self.volumes.iter().map(|v| v.rock(p)).fold(f64::MAX, f64::min);
            if rock < 0.0 {
                return down;
            }
            // `rock` is about a distance: never twice one.
            down += STEP_M.max(0.5 * rock);
        }
        return f64::INFINITY;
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
                if length(sub(dir, edit.dir)) * v.radius_m > edit.reach_m() || !(v.shape.column)(l[0], l[1], 0.0) {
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
}

/// The direction and `surface_rock` of the corner `a`, `b` from `i`, `j`.
fn lattice(v: &Volume, top: &[f64], nx: usize, i: usize, j: usize, a: i64, b: i64) -> (V, f64) {
    let (i, j) = ((i as i64 + a) as usize, (j as i64 + b) as usize);
    (v.corner(i, j), top[j * nx + i])
}

impl Grid<'_> {
    fn new<'a>(terrain: &'a Terrain, volume: &'a Volume) -> Grid<'a> {
        let [cx, cy] = volume.cells;
        let mut n = [cx + 1, cy + 1, 0];
        let mut ground = vec![None; n[0] * n[1]];
        let mut highest = f64::MIN;
        let mut top = vec![f64::MAX; n[0] * n[1]];
        for j in 0..n[1] {
            for i in 0..n[0] {
                let dir = volume.corner(i, j);
                let l = volume.local(scale(dir, volume.radius_m + volume.datum_m));
                if (volume.shape.column)(l[0], l[1], 6.0 * volume.cell_m) {
                    let h = terrain.surface(dir, 0.0).height_m;
                    ground[j * n[0] + i] = Some((dir, h));
                    highest = highest.max(h);
                    top[j * n[0] + i] = terrain.surface_rock(dir, h);
                }
            }
        }
        // The tallest column's layers are a cell thick.
        let layers = ((highest.min(volume.lid()) - volume.datum_m + volume.down_m) / volume.cell_m).ceil().max(4.0) as usize;
        n[2] = layers + 1;
        let open: Vec<bool> = (0..n[0] * n[1])
            .map(|c| {
                let (i, j) = (c % n[0], c / n[0]);
                // Nothing is open at the border.
                i > 0 && j > 0 && i < n[0] - 1 && j < n[1] - 1 && matches!(terrain.rim(|a, b| lattice(volume, &top, n[0], i, j, a, b)), Rim::Open)
            })
            .collect();
        let mut grid = Grid { terrain, volume, n, ground, top, open, rock: vec![DEEP; cx * cy * layers] };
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
        grid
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
        let bottom = (v.datum_m - v.down_m).min(ground - 20.0);
        scale(dir, v.radius_m + ground + (bottom - ground) * (down / (self.n[2] - 1) as f64))
    }
    fn middle(&self, i: usize, j: usize, k: usize) -> V {
        let down = k as f64 + 0.5;
        let sum = add(add(self.corner(i, j, down), self.corner(i + 1, j, down)), add(self.corner(i, j + 1, down), self.corner(i + 1, j + 1, down)));
        scale(sum, 0.25)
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
        let cell = |c: usize| (i - 1 + (c & 1), j - 1 + (c >> 1 & 1), k - 1 + (c >> 2));
        let (d, p): ([f64; 8], [V; 8]) = (std::array::from_fn(|c| { let (i, j, k) = cell(c); self.rock(i, j, k) as f64 }), std::array::from_fn(|c| { let (i, j, k) = cell(c); self.middle(i, j, k) }));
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
        scale(sum, 1.0 / n)
    }

    fn mesh(&self) -> PatchMesh {
        let [nx, ny, nz] = self.n;
        let mut index = vec![u32::MAX; nx * ny * nz];
        let place = |c: [usize; 3]| sub(self.vertex(c[0], c[1], c[2]), self.volume.centre);
        let mut corners: Vec<[usize; 3]> = Vec::new();
        let mut places: Vec<V> = Vec::new();
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        let centre = self.volume.centre;
        for k in 0..nz - 2 {
            for j in 1..ny - 2 {
                for i in 1..nx - 2 {
                    if self.rock(i, j, k) >= 0.0 {
                        continue;
                    }
                    for (axis, up) in [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)] {
                        let mut to = [i, j, k];
                        if up {
                            to[axis] += 1;
                        } else if axis == 2 && k == 0 {
                            continue; // The sky.
                        } else {
                            to[axis] -= 1;
                        }
                        if self.rock(to[0], to[1], to[2]) < 0.0 {
                            continue;
                        }
                        // Round the face, seen from the end its axis points
                        // to; from the other end where the air is there.
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut round = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[a, b]| {
                            let mut c = [i, j, k];
                            c[axis] += up as usize;
                            c[u] += a;
                            c[v] += b;
                            let slot = &mut index[(c[2] * ny + c[1]) * nx + c[0]];
                            if *slot == u32::MAX {
                                *slot = places.len() as u32;
                                places.push(place(c));
                                corners.push(c);
                            }
                            *slot
                        });
                        if up {
                            round.reverse();
                        }
                        // Cut along the shorter diagonal.
                        let [a, b, c, d] = round;
                        let long = |p: u32, q: u32| { let e = sub(places[p as usize], places[q as usize]); dot(e, e) };
                        if long(a, c) <= long(b, d) {
                            triangles.extend([[a, b, c], [a, c, d]]);
                        } else {
                            triangles.extend([[a, b, d], [b, c, d]]);
                        }
                    }
                }
            }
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
                            places.push(place(c));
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
            normals: normals.into_iter().map(single).collect(),
            material,
            triangles,
            bounds_m: places.iter().map(|p| length(*p)).fold(0.0, f64::max) as f32,
            error_m: 0.0,
        }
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
        m[0] = level * (0.25 + 0.45 * dust);
        m[1] = level * (0.75 - 0.45 * dust);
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
/// How far over the plain the shaft begins to close, at 45 degrees: raised
/// ground narrows the skylight, and buries it once it is over the point.
const SHAFT_NARROWS: f64 = 12.0;

/// The tube's middle, which winds, and passes under the skylight's.
fn tube_y(x: f64) -> f64 {
    16.0 * libm::sin(x / 62.0) + 5.0 * libm::sin(x / 21.0)
}

fn lava_tube_column(x: f64, y: f64, margin: f64) -> bool {
    let within = |a: f64| a + margin;
    let past = (TUBE_ENDS[0] - x).max(x - TUBE_ENDS[1]);
    // Its middle is no steeper than one to two, so this is a little wide.
    (past < within(TUBE_CLOSES + 4.0) && (y - tube_y(x)).abs() < within(TUBE[0] + 9.0)) || (x * x + y * y).sqrt() < within(SKYLIGHT + 14.0)
}

/// The lesser of two, rounded where they are within `k` of each other.
fn soft_min(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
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
    let narrows = (away - radius + z - SHAFT_NARROWS) * std::f64::consts::FRAC_1_SQRT_2;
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
            let turned = normalize([unit(h, 5) - 0.5, unit(h, 6) - 0.5, 0.35 + unit(h, 7)]);
            let across = normalize(cross(turned, [unit(h, 8) - 0.5, unit(h, 9) - 0.5, 0.01]));
            let axes = [across, cross(turned, across), turned];
            let half = [size, size * (0.6 + 0.4 * unit(h, 10)), size * (0.45 + 0.4 * unit(h, 11))];
            let q: V = std::array::from_fn(|i| dot(p, axes[i]).abs() - half[i] + 0.3);
            let block = length(q.map(|c| c.max(0.0))) + q[0].max(q[1]).max(q[2]).min(0.0) - 0.3;
            rock = rock.max(-block);
        }
    }
    rock
}
