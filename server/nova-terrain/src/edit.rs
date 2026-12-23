//! Changes to the ground made while the game runs.
//!
//! An edit is a function of place, applied to what the recipe made, in the
//! order of the edits' ids whatever order they came in. It crosses the
//! protocol and the C interface as [`Edit::BYTES`] bytes.

use std::collections::HashMap;

use crate::math::{dot, length, lerp, smoothstep, sub, Detail, V};
use crate::sample::ROCK;
use crate::sphere::{PatchKey, CELLS};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    pub id: u64,
    /// Where its middle is: a unit vector from the body's centre.
    pub dir: V,
    pub shape: EditShape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditShape {
    /// A bowl `radius_m` from its middle to its rim's crest and `depth_m`
    /// below the ground that was there, with a blanket thrown out round it.
    Crater { radius_m: f64, depth_m: f64 },
    /// Ground brought to `height_m` above the body's radius, level over the
    /// inner part of `radius_m`.
    Flatten { radius_m: f64, height_m: f64 },
    /// A round hill, `height_m` above the ground that was there.
    Mound { radius_m: f64, height_m: f64 },
}

/// Why an edit is not one to accept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditError {
    /// Its direction is no direction, or a size is not finite, not above
    /// zero, or past the most there may be.
    Malformed,
    /// The finest ground is too coarse to show it.
    TooSmall { least_m: f64 },
}
impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            EditError::Malformed => write!(f, "The place or size of the change to the ground is not valid"),
            EditError::TooSmall { least_m } => write!(f, "The change to the ground is too small to show: its radius must be at least {least_m:.1} m"),
        }
    }
}
impl std::error::Error for EditError {}

/// A crater's blanket ends this many radii from its middle.
const BLANKET: f64 = 2.5;
/// A crater's rim stands this share of its depth above the ground.
const RIM: f64 = 0.2;

impl Edit {
    /// How many bytes an edit is.
    pub const BYTES: usize = 49;
    /// No edit is wider or taller than these, m.
    pub const MAX_RADIUS_M: f64 = 5_000.0;
    pub const MAX_HEIGHT_M: f64 = 20_000.0;

    /// Tag, id, direction, radius, and depth or height; little-endian.
    pub fn to_bytes(&self) -> [u8; Edit::BYTES] {
        let (tag, a, b) = self.numbers();
        let mut out = [0; Edit::BYTES];
        out[0] = tag;
        out[1..9].copy_from_slice(&self.id.to_le_bytes());
        for (i, v) in self.dir.into_iter().chain([a, b]).enumerate() {
            out[9 + i * 8..17 + i * 8].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
    /// None for anything `to_bytes` does not write of a valid edit.
    pub fn from_bytes(bytes: &[u8]) -> Option<Edit> {
        let bytes: &[u8; Edit::BYTES] = bytes.try_into().ok()?;
        let word = |at: usize| -> [u8; 8] { std::array::from_fn(|i| bytes[at + i]) };
        let number = |i: usize| f64::from_le_bytes(word(9 + i * 8));
        let (radius_m, b) = (number(3), number(4));
        let shape = match bytes[0] {
            1 => EditShape::Crater { radius_m, depth_m: b },
            2 => EditShape::Flatten { radius_m, height_m: b },
            3 => EditShape::Mound { radius_m, height_m: b },
            _ => return None,
        };
        let edit = Edit { id: u64::from_le_bytes(word(1)), dir: [number(0), number(1), number(2)], shape };
        edit.is_valid().then_some(edit)
    }
    /// Whether its numbers can be ground. A terrain leaves out one that is
    /// not valid.
    pub fn is_valid(&self) -> bool {
        let (tag, radius, b) = self.numbers();
        // Each comparison is false of a NaN.
        (length(self.dir) - 1.0).abs() < 1e-9
            && radius > 0.0
            && radius <= Edit::MAX_RADIUS_M
            && b.abs() <= Edit::MAX_HEIGHT_M
            && (tag == 2 || b > 0.0)
    }
    /// How far from its middle it changes the ground, m: along the chord,
    /// at the body's radius.
    pub fn reach_m(&self) -> f64 {
        match self.shape {
            EditShape::Crater { radius_m, .. } => BLANKET * radius_m,
            EditShape::Flatten { radius_m, .. } | EditShape::Mound { radius_m, .. } => radius_m,
        }
    }
    pub(crate) fn radius_m(&self) -> f64 {
        self.numbers().1
    }
    fn numbers(&self) -> (u8, f64, f64) {
        match self.shape {
            EditShape::Crater { radius_m, depth_m } => (1, radius_m, depth_m),
            EditShape::Flatten { radius_m, height_m } => (2, radius_m, height_m),
            EditShape::Mound { radius_m, height_m } => (3, radius_m, height_m),
        }
    }
    /// How much of it ground with vertices `spacing_m` apart shows, 0 to 1.
    pub(crate) fn shown(&self, spacing_m: f64) -> f64 {
        Detail::new(spacing_m).shown(2.0 * self.numbers().1)
    }

    /// How far from its middle it leaves no surface `h` high as it was, m: a
    /// crater's bowl, all of it, and whatever ground it moves by over
    /// `moved_m`. 0 if it nowhere does.
    pub(crate) fn hole_m(&self, h: f64, spacing_m: f64, moved_m: f64) -> f64 {
        #[cfg(test)]
        HOLES.with(|n| n.set(n.get() + 1));
        let moved = |d: f64| (self.apply(h, d, &mut [0.0; crate::sample::MATERIALS], &mut Detail::new(spacing_m)) - h).abs() > moved_m;
        if !moved(0.0) {
            return 0.0;
        }
        // From here out it moves the ground ever less.
        let from = match self.shape {
            EditShape::Crater { radius_m, .. } => radius_m,
            _ => 0.0,
        };
        let (mut within, mut beyond) = (from, self.reach_m());
        for _ in 0..20 {
            let d = 0.5 * (within + beyond);
            if moved(d) { within = d } else { beyond = d }
        }
        // Not a hair past the crest of a rim too low to count.
        if moved(from) { beyond } else { from }
    }

    /// The height it makes of `h`, `d` metres from its middle and within
    /// its reach.
    fn apply(&self, h: f64, d: f64, material: &mut [f32], detail: &mut Detail) -> f64 {
        let w = self.shown(detail.spacing_m);
        match self.shape {
            EditShape::Crater { radius_m, depth_m } => {
                let x = d / radius_m;
                let rim = RIM * depth_m;
                let profile = if x < 1.0 {
                    -depth_m + (depth_m + rim) * x * x
                } else {
                    // One at the crest, falling as ejecta do, and level
                    // with the ground where it ends.
                    rim / (x * x * x) * smoothstep(BLANKET, 1.4, x)
                };
                let bare = (0.85 * w * smoothstep(1.5, 0.8, x)) as f32;
                material.iter_mut().for_each(|m| *m *= 1.0 - bare);
                material[ROCK] += bare;
                detail.omitted_m += (1.0 - w) * depth_m;
                h + w * profile
            }
            EditShape::Mound { radius_m, height_m } => {
                let x = d / radius_m;
                detail.omitted_m += (1.0 - w) * height_m;
                h + w * height_m * (1.0 - x * x) * (1.0 - x * x)
            }
            EditShape::Flatten { radius_m, height_m } => {
                let k = smoothstep(1.0, 0.6, d / radius_m);
                // What the finest ground differs by fades with the ground
                // that is replaced.
                detail.omitted_m = detail.omitted_m * (1.0 - k * w) + (height_m - h).abs() * k * (1.0 - w);
                lerp(h, height_m, k * w)
            }
        }
    }
}

// How many holes this thread worked out.
#[cfg(test)]
thread_local!(pub(crate) static HOLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// How wide a patch, or part of one, is on the unit sphere for what it is on
/// the cube, square to its sides and at least. The lines at `u` and `u + d` of
/// a face are great circles; a place `v` along the one is `d / (sqrt(1 + u^2)
/// sqrt(1 + (u + d)^2 + v^2))` or more from the other. That is least at the
/// cube's corners: `d / sqrt(6)`, 0.408 of `d`. (Along a side it is
/// `sqrt(2) / 3`, 0.471.)
const NARROWEST: f64 = 0.408;

/// The levels of the quadtree edits are kept at.
const LEVELS: [u8; 6] = [0, 3, 6, 9, 12, 15];

/// Edits in id order, found by place: each is listed under every patch it
/// touches of the finest of [`LEVELS`] whose patches are wider than it is.
#[derive(Clone, Debug, Default)]
pub(crate) struct Edits {
    list: Vec<Edit>,
    under: [HashMap<PatchKey, Vec<u32>>; LEVELS.len()],
}

impl Edits {
    /// Leaves out what is not valid. Of two with one id the later stands.
    pub fn new(edits: Vec<Edit>, radius_m: f64) -> Edits {
        let by_id: std::collections::BTreeMap<u64, Edit> = edits.into_iter().filter(Edit::is_valid).map(|e| (e.id, e)).collect();
        let list: Vec<Edit> = by_id.into_values().collect();
        let mut out = Edits::default();
        for (i, e) in list.iter().enumerate() {
            let slot = LEVELS.iter().rposition(|l| PatchKey::side(*l) * radius_m * NARROWEST >= 2.0 * e.reach_m()).unwrap_or(0);
            for k in touching(e, LEVELS[slot], radius_m) {
                out.under[slot].entry(k).or_default().push(i as u32);
            }
        }
        out.list = list;
        out
    }
    /// Every edit that reaches a place, in id order, and how far off it is.
    fn reaching(&self, dir: V, radius_m: f64, mut f: impl FnMut(&Edit, f64)) {
        let mut near: [&[u32]; LEVELS.len()] = [&[]; LEVELS.len()];
        for (i, under) in self.under.iter().enumerate() {
            if !under.is_empty() {
                near[i] = under.get(&PatchKey::containing(dir, LEVELS[i])).map_or(&[], |v| v);
            }
        }
        // The lowest id of any level's, until none is left.
        while let Some((slot, i)) = near.iter().enumerate().filter_map(|(s, l)| l.first().map(|i| (s, *i))).min_by_key(|(_, i)| *i) {
            near[slot] = &near[slot][1..];
            let e = &self.list[i as usize];
            let d = length(sub(dir, e.dir)) * radius_m;
            if d < e.reach_m() {
                f(e, d);
            }
        }
    }
    /// The most that edits too small to show on a patch come to at any one's
    /// middle, m: they may lie between its vertices. `ground` is how low and
    /// high the patch may be.
    pub fn left_out(&self, key: PatchKey, spacing_m: f64, radius_m: f64, ground: [f64; 2]) -> f64 {
        let amount = |e: &Edit| {
            let most = match e.shape {
                EditShape::Crater { depth_m, .. } => depth_m,
                EditShape::Mound { height_m, .. } => height_m,
                EditShape::Flatten { height_m, .. } => ground.map(|g| (height_m - g).abs()).into_iter().fold(0.0, f64::max),
            };
            (1.0 - e.shown(spacing_m)) * most
        };
        let mut most = 0f64;
        for e in self.list.iter().filter(|e| e.shown(spacing_m) < 1.0 && reaches(e, key, radius_m)) {
            let mut here = 0.0;
            self.reaching(e.dir, radius_m, |e, _| here += amount(e));
            most = most.max(here);
        }
        most
    }
    /// How far a place is outside every edit's [`Edit::hole_m`], m; less than
    /// 0 within one. Infinite with no such edit within its reach.
    pub fn off_holes(&self, dir: V, radius_m: f64, h: f64, spacing_m: f64, moved_m: f64) -> f64 {
        let mut off = f64::INFINITY;
        self.reaching(dir, radius_m, |e, d| {
            let hole = e.hole_m(h, spacing_m, moved_m);
            if hole > 0.0 {
                off = off.min(d - hole);
            }
        });
        off
    }
    /// Some of its edits, in its order, with their holes in a surface `h`
    /// high: to ask of many places.
    pub fn holes<'a>(&self, some: impl Iterator<Item = &'a Edit>, h: f64, spacing_m: f64, moved_m: f64) -> Holes<'a> {
        Holes { of: some.map(|e| (e, e.hole_m(h, spacing_m, moved_m))).collect(), h, spacing_m, moved_m }
    }
    pub fn list(&self) -> &[Edit] {
        &self.list
    }
    /// The height the edits make of `h`, within `most_m` of the radius.
    pub fn apply(&self, dir: V, radius_m: f64, most_m: f64, h: f64, material: &mut [f32], detail: &mut Detail) -> f64 {
        if self.list.is_empty() {
            return h;
        }
        let (mut out, mut any) = (h, false);
        self.reaching(dir, radius_m, |e, d| {
            out = e.apply(out, d, material, detail);
            any = true;
        });
        if any { out.clamp(-most_m, most_m) } else { h }
    }
}

/// How far lava ends from where edits together moved the ground by `moved`
/// metres, over `most_m` where it is gone, m. Steep, so that it ends near
/// where the ground is so far off.
pub(crate) fn off_moved(moved: f64, most_m: f64) -> f64 {
    8.0 * (most_m - moved)
}

/// Of [`Edits::holes`].
pub(crate) struct Holes<'a> {
    of: Vec<(&'a Edit, f64)>,
    h: f64,
    spacing_m: f64,
    moved_m: f64,
}
impl Holes<'_> {
    /// How far a place is outside every hole and the ground the edits move
    /// together, m, and no more than `far_m`; less than 0 within. `most_m` as
    /// [`Edits::apply`] has it.
    pub fn off(&self, dir: V, radius_m: f64, most_m: f64, far_m: f64) -> f64 {
        let (mut off, mut h, mut any) = (far_m, self.h, false);
        let mut detail = Detail::new(self.spacing_m);
        for (e, hole) in &self.of {
            let to = sub(dir, e.dir);
            let (d2, reach) = (dot(to, to) * (radius_m * radius_m), e.reach_m());
            // Neither nearer than another nor within its reach: most are not.
            let care = (off + hole).max(reach);
            if d2 >= care * care && care > 0.0 {
                continue;
            }
            let d = length(to) * radius_m;
            if *hole > 0.0 {
                off = off.min(d - hole);
            }
            if off > 0.0 && d < reach {
                h = e.apply(h, d, &mut [0.0; crate::sample::MATERIALS], &mut detail);
                any = true;
            }
        }
        // Once within a hole the rest move nothing that counts.
        let moved = if any && off > 0.0 { (h.clamp(-most_m, most_m) - self.h).abs() } else { 0.0 };
        if moved > 0.0 { off.min(off_moved(moved, self.moved_m)) } else { off }
    }
}

/// Whether an edit reaches a patch, or the ring of vertices round it that
/// its normals are made from.
pub(crate) fn reaches(e: &Edit, key: PatchKey, radius_m: f64) -> bool {
    reaches_within(e, key, radius_m, 1)
}

/// Whether an edit reaches a patch or `cells` of its cells round it.
pub(crate) fn reaches_within(e: &Edit, key: PatchKey, radius_m: f64, cells: i64) -> bool {
    // A hair over: what is just within reach must not be missed.
    let reach = (e.reach_m() + 1e-3) / radius_m;
    dot(e.dir, key.centre()) > -0.5 && key.distance(e.dir, cells) <= reach
}

/// Whether an edit that reaches a patch may reach one of its sides.
pub(crate) fn reaches_a_side(e: &Edit, key: PatchKey, radius_m: f64) -> bool {
    let cells = (e.reach_m() / (PatchKey::side(key.level) * radius_m / CELLS as f64 * NARROWEST)).ceil();
    cells * 2.0 >= CELLS as f64 || key.distance(e.dir, -(cells as i64)) > 0.0
}

/// The patches of a level an edit reaches.
pub(crate) fn touching(e: &Edit, level: u8, radius_m: f64) -> Vec<PatchKey> {
    let mut found: Vec<PatchKey> = (0..6).map(PatchKey::root).filter(|k| reaches(e, *k, radius_m)).collect();
    for _ in 0..level {
        found = found.iter().flat_map(|k| k.children()).filter(|k| reaches(e, *k, radius_m)).collect();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{hash, unit};

    /// Edits near the corners of patches at the cube's corners, where cells
    /// are narrowest, and near every other kind of place.
    #[test]
    fn an_edit_said_to_keep_off_a_patchs_sides_does() {
        let radius_m = 200_000.0;
        let (mut kept_off, mut close) = (0, 0);
        for i in 0..60_000i64 {
            let h = hash(7, i, 0, 0);
            let r = |k: u64| unit(h, k);
            let level = 1 + (r(0) * 12.0) as u8;
            let last = (1u32 << level) - 1;
            let at = |r: f64| if i % 3 == 0 { (r * last as f64) as u32 } else if r < 0.5 { 0 } else { last };
            let key = PatchKey { face: (r(1) * 6.0) as u8, level, x: at(r(2)), y: at(r(3)) };
            let side = |s: usize, k: i64| match s {
                0 => key.direction(0, k),
                1 => key.direction(CELLS as i64, k),
                2 => key.direction(k, 0),
                _ => key.direction(k, CELLS as i64),
            };
            let dir = key.direction((r(4) * 33.0) as i64, (r(5) * 33.0) as i64);
            let off = (0..4).flat_map(|s| (0..=CELLS as i64).map(move |k| (s, k))).map(|(s, k)| length(sub(side(s, k), dir)) * radius_m).fold(f64::MAX, f64::min);
            // Reaches from well short of the nearest side to well over it.
            let e = Edit { id: 1, dir, shape: EditShape::Flatten { radius_m: (off * (0.6 + 0.8 * r(6))).max(1.0), height_m: 0.0 } };
            if !reaches_a_side(&e, key, radius_m) {
                assert!(off >= e.reach_m(), "{key:?}: {:.1} m of reach, a side {off:.1} m away", e.reach_m());
                kept_off += 1;
                close += (off < 1.5 * e.reach_m()) as i32;
            }
        }
        // It is not enough to say of every edit that it may.
        assert!(kept_off > 1000 && close > 100, "{kept_off} {close}");
    }
}
