//! Which patches are hidden behind nearer ground.
//!
//! Every patch is summed up as [`BLOCKS`] squared blocks, each with the
//! lowest and the highest its surface comes to, in its own shape and in its
//! parent's. Round the eye is a grid of directions and distances. A cell
//! holds the lowest that any block over it comes to: the ground there is at
//! least so high, so whatever is farther and lower against the sky than that
//! ground is hidden. Everything is rounded towards being seen.

use nova_terrain::CELLS;

/// Blocks along a patch's side.
pub const BLOCKS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Block {
    /// Its middle's direction from the planet's centre, unit, body-fixed.
    pub dir: [f32; 3],
    /// How far from that the directions of its points are, at most.
    pub wide: f32,
    /// Above the planet's radius, m. The lowest is -infinity where there may
    /// be no ground to hide anything.
    pub low: f32,
    pub high: f32,
}
pub type Outline = [Block; BLOCKS * BLOCKS];

const SIDE: usize = CELLS + 1;
const EACH: usize = CELLS / BLOCKS;

/// `at`: the vertices' places from the planet's centre, a row at a time, in
/// each shape the patch is drawn in or between.
pub fn outline(radius_m: f64, shapes: [&dyn Fn(usize) -> [f64; 3]; 2]) -> Outline {
    std::array::from_fn(|b| {
        let (bx, by) = (b % BLOCKS * EACH, b / BLOCKS * EACH);
        let middle = unit(shapes[0]((by + EACH / 2) * SIDE + bx + EACH / 2)).map(|c| c as f32);
        let (mut wide, mut low, mut high, mut edge) = (0f64, f64::INFINITY, f64::NEG_INFINITY, 0f64);
        for shape in shapes {
            for y in by..=by + EACH {
                for x in bx..=bx + EACH {
                    let p = shape(y * SIDE + x);
                    let r = dot(p, p).sqrt();
                    low = low.min(r - radius_m);
                    high = high.max(r - radius_m);
                    let d = less(p.map(|c| c / r), middle.map(f64::from));
                    wide = wide.max(dot(d, d).sqrt());
                    if x > bx && y > by {
                        // Triangles' longest edges are the cells' diagonals.
                        for q in [less(p, shape((y - 1) * SIDE + x - 1)), less(shape((y - 1) * SIDE + x), shape(y * SIDE + x - 1))] {
                            edge = edge.max(dot(q, q));
                        }
                    }
                }
            }
        }
        // A flat triangle's middle is lower than its corners. And the
        // rounding to single precision.
        Block { dir: middle, wide: (wide * 1.0001 + 1e-7) as f32, low: (low - edge / (2.0 * radius_m) - 0.01) as f32, high: (high + 0.01) as f32 }
    })
}

/// For a patch with holes or overhangs: it may be hidden, but hides nothing.
pub fn open(radius_m: f64, at: impl Iterator<Item = [f64; 3]> + Clone) -> Outline {
    let mut middle = [0.0; 3];
    for p in at.clone() {
        middle = std::array::from_fn(|c| middle[c] + p[c]);
    }
    let middle = unit(middle).map(|c| c as f32);
    let (mut wide, mut high) = (0f64, f64::NEG_INFINITY);
    for p in at {
        let r = dot(p, p).sqrt();
        high = high.max(r - radius_m);
        let d = less(p.map(|c| c / r), middle.map(f64::from));
        wide = wide.max(dot(d, d).sqrt());
    }
    [Block { dir: middle, wide: (wide * 1.0001 + 1e-7) as f32, low: f32::NEG_INFINITY, high: (high + 0.01) as f32 }; BLOCKS * BLOCKS]
}

/// Steps of direction round the eye, and of distance in a doubling (a power
/// of two).
const AROUND: usize = 128;
const FINE: u32 = 8;
/// The first distance, m, and how many steps there are: more than any planet
/// needs.
const FIRST_M: f64 = 2.0;
const STEPS: usize = 21 * FINE as usize;
/// Beyond this from the point under the eye, as a sine, nothing is judged.
const FARTHEST: f64 = 0.9;
/// Hidden by at least this, as a slope.
const MARGIN: f64 = 1e-4;

/// Its memory, kept from call to call.
pub struct Grid {
    low: Vec<f32>,
    /// The highest slope of the ground at or before each step.
    slope: Vec<f32>,
}

impl Default for Grid {
    fn default() -> Grid {
        Grid { low: vec![0.0; AROUND * STEPS], slope: vec![0.0; AROUND * STEPS] }
    }
}

struct Seen {
    /// The distance along the ground as a sine at the planet's centre.
    t: f64,
    wide: f64,
    around: [i32; 2],
}

struct Eye {
    up: [f64; 3],
    east: [f64; 3],
    north: [f64; 3],
    /// How far off what is under it may be, radians at the planet's centre.
    about: f64,
}

impl Eye {
    fn see(&self, b: &Block) -> Option<Seen> {
        let dir = b.dir.map(f64::from);
        let (x, y, z) = (dot(dir, self.east), dot(dir, self.north), dot(dir, self.up));
        let (t, wide) = ((x * x + y * y).sqrt(), b.wide as f64 + self.about);
        if z <= 0.0 || t + wide > FARTHEST {
            return None;
        }
        let around = if t <= wide * 1.1 {
            [0, AROUND as i32 - 1]
        } else {
            // Where round a diamond instead of a circle: no arc tangent, and
            // it turns at most as fast as the angle in radians.
            let p = y / (x.abs() + y.abs());
            let p = if x >= 0.0 { 1.0 + p } else { 3.0 - p };
            let half = wide / (t * t - wide * wide).sqrt();
            let step = AROUND as f64 / 4.0;
            let (from, to) = (((p - half) * step).floor() as i32, ((p + half) * step).floor() as i32);
            if to - from >= AROUND as i32 { [0, AROUND as i32 - 1] } else { [from, to] }
        };
        Some(Seen { t, wide, around })
    }
}

/// The step a distance is in: distances grow as the bits of a float do.
fn step(from_first: f64) -> i32 {
    const SHIFT: u32 = 23 - FINE.trailing_zeros();
    ((from_first as f32).to_bits() >> SHIFT) as i32 - (127 * FINE) as i32
}
fn distance(step: usize) -> f64 {
    const SHIFT: u32 = 23 - FINE.trailing_zeros();
    f32::from_bits((step as u32 + 127 * FINE) << SHIFT) as f64
}

/// `eye`: from the planet's centre, m, above the ground under it; what is told
/// holds for any eye within `about` m of it. All ground nearer than `known` (radians at the planet's centre from under the eye)
/// must be in `patches`. What stands on a patch, water, reaches `top` m above
/// the radius (-infinity: nothing does). Tells `hidden` of each patch.
pub fn hidden<'a>(grid: &mut Grid, radius_m: f64, eye: [f64; 3], about: f64, known: f64, top: f32, patches: impl Iterator<Item = &'a Outline> + Clone, mut tell: impl FnMut(usize, bool)) {
    let d = dot(eye, eye).sqrt();
    let up = eye.map(|c| c / d);
    let across = if up[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let east = unit(cross(across, up));
    let axes = Eye { up, east, north: cross(up, east), about: 2.0 * about / d };
    let first = FIRST_M / radius_m;
    // The slope up to a height at a distance, as a tangent. What hides is
    // seen from the highest the eye may be, what is hidden from the lowest.
    let slope = |d: f64, r: f64, t: f64| (r * (1.0 - t * t).sqrt() - d) / (r * t);
    let (lowest, highest) = (d - about, d + about);

    grid.low.fill(f32::INFINITY);
    for b in patches.clone().flatten() {
        let Some(s) = axes.see(b) else { continue };
        let to = step((s.t + s.wide) / first).min(STEPS as i32 - 1);
        if to < 0 {
            continue;
        }
        let from = step(((s.t - s.wide) / first).max(1.0));
        for a in s.around[0]..=s.around[1] {
            let row = a.rem_euclid(AROUND as i32) as usize * STEPS;
            for cell in &mut grid.low[row + from as usize..=row + to as usize] {
                *cell = cell.min(b.low);
            }
        }
    }
    let known = libm::sin((known - axes.about).clamp(0.0, libm::asin(FARTHEST)));
    let edges: [f64; STEPS + 1] = std::array::from_fn(|k| distance(k) * first);
    let steps = edges[1..].iter().take_while(|&&e| e <= known).count();
    for a in 0..AROUND {
        let mut most = f64::NEG_INFINITY;
        for k in 0..STEPS {
            let low = grid.low[a * STEPS + k];
            if k < steps && low.is_finite() {
                let r = radius_m + low as f64;
                most = most.max(slope(highest, r, edges[k])).max(slope(highest, r, edges[k + 1]));
            }
            grid.slope[a * STEPS + k] = (most - MARGIN) as f32;
        }
    }

    for (i, blocks) in patches.enumerate() {
        tell(i, blocks.iter().all(|b| {
            let Some(s) = axes.see(b) else { return false };
            let (near, far) = (s.t - s.wide, s.t + s.wide);
            let before = step((near / first).max(0.5)) - 1;
            if before < 0 {
                return false;
            }
            let r = radius_m + b.high.max(top) as f64;
            // Higher than the eye, it is steepest where it is nearest; lower,
            // where the line of sight touches a planet of that height.
            let steepest = if r >= lowest { near } else { (1.0 - (r / lowest) * (r / lowest)).sqrt().clamp(near, far) };
            let most = slope(lowest, r, steepest) as f32;
            (s.around[0]..=s.around[1]).all(|a| most < grid.slope[a.rem_euclid(AROUND as i32) as usize * STEPS + (before as usize).min(STEPS - 1)])
        }));
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn less(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|c| a[c] - b[c])
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    a.map(|c| c / l)
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
