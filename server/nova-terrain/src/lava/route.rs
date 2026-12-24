//! Which way lava runs: down the ground as it was before it.
//!
//! Lava at a place fills the lowest ground next to what it has filled, and
//! spills over the lowest lip of a hollow: the order in which a flood takes
//! the cells of a grid. The way back from where it got to is its course.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::LazyLock;

use crate::math::turn;

/// A place east and north of the volcano's middle, m.
pub type P = [f64; 2];

pub fn away(a: P, b: P) -> f64 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

/// The ground lava finds its way over: heights on a grid, each worked out
/// when it is first asked for.
pub struct Ground<'a> {
    of: &'a dyn Fn(P) -> f64,
    heights: Vec<f64>,
}

/// Between the grid's points, m, and how many there are to a side.
const CELL_M: f64 = 40.0;
const SIDE: i32 = 512;

impl<'a> Ground<'a> {
    pub fn new(of: &'a dyn Fn(P) -> f64) -> Ground<'a> {
        Ground { of, heights: vec![f64::NAN; (SIDE * SIDE) as usize] }
    }
    fn at(i: i32, j: i32) -> P {
        [(i - SIDE / 2) as f64 * CELL_M, (j - SIDE / 2) as f64 * CELL_M]
    }
    /// The ground at a place, not only at the grid's points.
    pub fn height(&self, p: P) -> f64 {
        (self.of)(p)
    }
    fn cell(&mut self, k: usize) -> f64 {
        if self.heights[k].is_nan() {
            self.heights[k] = (self.of)(Self::at(k as i32 % SIDE, k as i32 / SIDE));
        }
        self.heights[k]
    }
    /// The way out of the hollow round `from`: over its lowest lip, to the
    /// first place below its bottom, or the sea. `None` if there is none
    /// within `most` cells.
    fn spill(&mut self, from: P, most: usize) -> Option<Vec<P>> {
        let near = |c: f64| (c / CELL_M + 0.5).floor() as i32 + SIDE / 2;
        let (i, j) = (near(from[0]), near(from[1]));
        if !(1..SIDE - 1).contains(&i) || !(1..SIDE - 1).contains(&j) {
            return None;
        }
        let start = (j * SIDE + i) as usize;
        const NOBODY: usize = usize::MAX;
        let mut came = vec![NOBODY; self.heights.len()];
        came[start] = start;
        // The lowest first, in millimetres, and the first come of equals.
        let mut edge = BinaryHeap::new();
        let mut order = 0u32;
        edge.push(Reverse(((self.cell(start) * 1e3) as i64, order, start)));
        // How high it has risen, and the lowest it had filled when it last
        // rose.
        let (mut risen, mut lowest, mut bottom) = (i64::MIN, f64::MAX, f64::MIN);
        for _ in 0..most {
            let Reverse((level, _, k)) = edge.pop()?;
            let (i, j) = (k as i32 % SIDE, k as i32 / SIDE);
            let h = self.heights[k];
            if level > risen {
                (risen, bottom) = (level, lowest);
            }
            lowest = lowest.min(h);
            if h < 0.0 || h < bottom - 3.0 && bottom < f64::MAX {
                let mut course = vec![Self::at(i, j)];
                let mut k = k;
                while came[k] != k {
                    k = came[k];
                    course.push(Self::at(k as i32 % SIDE, k as i32 / SIDE));
                }
                course.reverse();
                return Some(course);
            }
            if i < 1 || j < 1 || i >= SIDE - 1 || j >= SIDE - 1 {
                continue;
            }
            for (di, dj) in [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)] {
                let n = ((j + dj) * SIDE + i + di) as usize;
                if came[n] != NOBODY {
                    continue;
                }
                came[n] = k;
                order += 1;
                edge.push(Reverse((((self.cell(n) * 1e3) as i64).max(level), order, n)));
            }
        }
        None
    }
}

/// Twelve ways round.
static ROUND: LazyLock<[P; 12]> = LazyLock::new(|| {
    std::array::from_fn(|k| {
        let (c, s) = turn(k as f64 / 12.0);
        [c, s]
    })
});
/// How far round it lava feels its way, m, and how far it then goes.
const FEEL_M: f64 = 75.0;
pub const STEP_M: f64 = 30.0;

impl Ground<'_> {
    /// The ground round a place: how high, and which way it falls.
    fn lie(&self, p: P) -> (f64, P) {
        let (mut mean, mut fall) = (0.0, [0.0; 2]);
        for d in ROUND.iter() {
            let h = self.height([p[0] + FEEL_M * d[0], p[1] + FEEL_M * d[1]]);
            mean += h / 12.0;
            fall = [fall[0] - h * d[0], fall[1] - h * d[1]];
        }
        (mean, fall)
    }
    /// The way lava goes from `from`: down the fall of the ground, turning
    /// no faster than it can; and where the ground holds it in, over the
    /// lowest lip ([`Ground::spill`]). It ends in the sea, or where `ends`.
    pub fn descend(&mut self, from: P, ends: &dyn Fn(P) -> bool) -> Vec<P> {
        let mut course = vec![from];
        let mut going: Option<P> = None;
        let mut best = (f64::MAX, 0);
        while course.len() < 2_000 {
            let p = course[course.len() - 1];
            let (h, fall) = self.lie(p);
            if h < 0.0 || ends(p) {
                break;
            }
            if h < best.0 - 0.2 {
                best = (h, course.len() - 1);
            } else if course.len() > best.1 + 5 {
                // Held in: back to the lowest, and out as a flood goes.
                course.truncate(best.1 + 1);
                let Some(out) = self.spill(course[best.1], 40_000) else { break };
                course.extend_from_slice(&out[1..]);
                (best, going) = ((f64::MAX, course.len() - 1), None);
                continue;
            }
            let steep = away(fall, [0.0; 2]).max(1e-9);
            let mut d = [fall[0] / steep, fall[1] / steep];
            if let Some(g) = going {
                d = [0.45 * d[0] + 0.55 * g[0], 0.45 * d[1] + 0.55 * g[1]];
            }
            let l = away(d, [0.0; 2]).max(1e-9);
            let d = [d[0] / l, d[1] / l];
            going = Some(d);
            course.push([p[0] + STEP_M * d[0], p[1] + STEP_M * d[1]]);
        }
        // Where it came back to a place it had been, it never left.
        let mut straight = vec![course[0]];
        let mut i = 0;
        while i + 1 < course.len() {
            i = (i + 2..course.len()).rev().find(|j| away(course[i], course[*j]) < 1.3 * STEP_M).unwrap_or(i + 1);
            straight.push(course[i]);
        }
        straight
    }
}

/// A course without the grid's corners, in steps of about `step_m`; its ends
/// stay.
pub fn smooth(mut course: Vec<P>, rounds: usize, step_m: f64) -> Vec<P> {
    for _ in 0..rounds {
        let was = course.clone();
        for i in 1..was.len().saturating_sub(1) {
            course[i] = std::array::from_fn(|c| 0.25 * was[i - 1][c] + 0.5 * was[i][c] + 0.25 * was[i + 1][c]);
        }
    }
    let long: f64 = course.windows(2).map(|w| away(w[0], w[1])).sum();
    let steps = (long / step_m).ceil().max(1.0);
    let step = long / steps;
    let mut out = vec![course[0]];
    let mut left = step;
    for w in course.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        while away(a, b) >= left && out.len() < steps as usize {
            let t = left / away(a, b);
            a = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            out.push(a);
            left = step;
        }
        left -= away(a, b);
    }
    out.push(course[course.len() - 1]);
    out
}
