//! The cube-sphere: six faces, each a quadtree of patches. The faces and
//! their axes are `nova_sim::QuadLattice::cube`'s.

use crate::math::{add, cross, dot, length, normalize, scale, sub, V};

/// Cells along a patch's side.
pub const CELLS: usize = 32;

/// Each face's centre on a cube of half-side 1, and where its x and y run.
const FACES: [[V; 3]; 6] = [
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
    [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
    [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
    [[0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
    [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0]],
    [[0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatchKey {
    pub face: u8,
    pub level: u8,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    XMinus,
    XPlus,
    YMinus,
    YPlus,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::XMinus, Side::XPlus, Side::YMinus, Side::YPlus];
}

fn on_face(face: u8, u: f64, v: f64) -> V {
    let [c, x, y] = FACES[face as usize % 6];
    add(add(c, scale(x, u)), scale(y, v))
}

impl PatchKey {
    pub fn root(face: u8) -> PatchKey {
        PatchKey { face, level: 0, x: 0, y: 0 }
    }
    /// Whether there is such a patch.
    pub fn is_valid(&self) -> bool {
        self.face < 6 && self.level <= 24 && self.x >> self.level == 0 && self.y >> self.level == 0
    }
    /// The side of the patch on the cube (half-side 1).
    pub fn side(level: u8) -> f64 {
        2.0 / (1u64 << level) as f64
    }
    pub fn children(&self) -> [PatchKey; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| PatchKey { face: self.face, level: self.level + 1, x: self.x * 2 + i, y: self.y * 2 + j })
    }
    pub fn parent(&self) -> Option<PatchKey> {
        (self.level > 0).then(|| PatchKey { face: self.face, level: self.level - 1, x: self.x / 2, y: self.y / 2 })
    }
    /// The direction of the point `i`, `j` cells from the patch's corner;
    /// beyond the patch too. A point two patches share, on one face or two,
    /// is the same bits from both.
    pub fn direction(&self, i: i64, j: i64) -> V {
        let n = ((CELLS as u64) << self.level) as f64;
        let at = |k: u32, c: i64| -1.0 + 2.0 * ((k as i64 * CELLS as i64 + c) as f64 / n);
        normalize(on_face(self.face, at(self.x, i), at(self.y, j)))
    }
    /// The direction of a place between the vertices, `x` and `y` cells from
    /// the patch's corner; beyond the patch too.
    pub fn between(&self, x: f64, y: f64) -> V {
        let n = ((CELLS as u64) << self.level) as f64;
        let at = |k: u32, c: f64| -1.0 + 2.0 * (((k as i64 * CELLS as i64) as f64 + c) / n);
        normalize(on_face(self.face, at(self.x, x), at(self.y, y)))
    }
    /// The way its face's x runs.
    pub(crate) fn along_x(&self) -> V {
        FACES[self.face as usize % 6][1]
    }
    pub fn centre(&self) -> V {
        self.direction(CELLS as i64 / 2, CELLS as i64 / 2)
    }
    /// The patch of `level` that `dir` is in.
    pub fn containing(dir: V, level: u8) -> PatchKey {
        let mut face = 0u8;
        for f in 1..6u8 {
            if dot(dir, FACES[f as usize][0]) > dot(dir, FACES[face as usize][0]) {
                face = f;
            }
        }
        let [c, x, y] = FACES[face as usize];
        let depth = dot(dir, c).max(1e-300);
        let n = 1u64 << level;
        let cell = |t: f64| ((((t / depth) + 1.0) * 0.5 * n as f64).floor().max(0.0) as u64).min(n - 1) as u32;
        PatchKey { face, level, x: cell(dot(dir, x)), y: cell(dot(dir, y)) }
    }
    /// Where `dir` is on a face's lattice of the vertices of `level`: how
    /// many cells from the face's corner, along its x and y.
    pub(crate) fn on_lattice(face: u8, level: u8, dir: V) -> [f64; 2] {
        let [c, x, y] = FACES[face as usize];
        let depth = dot(dir, c).max(1e-300);
        [x, y].map(|a| (dot(dir, a) / depth + 1.0) * 0.5 * ((CELLS as u64) << level) as f64)
    }
    /// How far `dir` is from the patch widened by `margin` cells all round,
    /// along the chord of a unit sphere; 0 inside it.
    pub fn distance(&self, dir: V, margin: i64) -> f64 {
        let (a, b) = (-margin, CELLS as i64 + margin);
        // Clockwise seen from the sky.
        let corners = [(a, a), (b, a), (b, b), (a, b)].map(|(i, j)| self.direction(i, j));
        let sides: [(V, V); 4] = std::array::from_fn(|i| (corners[i], corners[(i + 1) % 4]));
        if sides.iter().all(|(a, b)| dot(cross(*a, *b), dir) <= 0.0) {
            return 0.0;
        }
        let mut nearest = f64::MAX;
        for (a, b) in sides {
            let n = normalize(cross(a, b));
            let on = normalize(sub(dir, scale(n, dot(dir, n))));
            let between = dot(cross(a, on), n) >= 0.0 && dot(cross(on, b), n) >= 0.0;
            for p in [a, b].into_iter().chain(between.then_some(on)) {
                nearest = nearest.min(length(sub(dir, p)));
            }
        }
        nearest
    }
    /// The patch of the same level across a side.
    pub fn neighbour(&self, side: Side) -> PatchKey {
        let last = (1u32 << self.level) - 1;
        let same = |x, y| PatchKey { x, y, ..*self };
        match side {
            Side::XMinus if self.x > 0 => return same(self.x - 1, self.y),
            Side::XPlus if self.x < last => return same(self.x + 1, self.y),
            Side::YMinus if self.y > 0 => return same(self.x, self.y - 1),
            Side::YPlus if self.y < last => return same(self.x, self.y + 1),
            _ => {}
        }
        // Over the cube's edge: from the middle of the side, half a patch
        // down the face beyond it.
        let h = PatchKey::side(self.level) * 0.5;
        let mid = |k: u32| -1.0 + (2 * k + 1) as f64 * h;
        let (u, v) = match side {
            Side::XMinus => (-1.0, mid(self.y)),
            Side::XPlus => (1.0, mid(self.y)),
            Side::YMinus => (mid(self.x), -1.0),
            Side::YPlus => (mid(self.x), 1.0),
        };
        let p = add(on_face(self.face, u, v), scale(FACES[self.face as usize][0], -h));
        PatchKey::containing(p, self.level)
    }
}
