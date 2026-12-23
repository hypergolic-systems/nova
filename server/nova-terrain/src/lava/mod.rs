//! A living volcano's lava: a lake in its crater, the way it runs down to
//! the sea, and the ground it has made on the way.
//!
//! The route is worked out once, from the ground as it was before the lava
//! ([`route`]). What comes of it is a net of short straight pieces, each with
//! the lava's level, width, speed and crust at either end. A place asks the
//! pieces near it: [`Lava::shape`] for the ground, [`Lava::at`] for what
//! flows there.
//!
//! The ground is given with the lava's surface as if it were solid: that is
//! what is drawn, and what a vessel stands on. [`Molten::depth_m`] is how far
//! below it the channel's floor is.
//!
//! Nothing here asks which piece is nearest and takes that one's figures:
//! they are blended by nearness, so the ground is not torn where two pieces
//! are as near as each other.

mod drawn;
pub mod route;

pub use drawn::{LavaVertex, MOVED_M};

use std::sync::{Arc, LazyLock};

use crate::math::{add, cross, direction, dot, lerp, noise, normalize, scale, smoothstep, turn, Detail, V};
use crate::recipe;
use crate::sample::{Planet, MATERIALS, ROCK};
use crate::sphere::PatchKey;
use route::{away, smooth, Ground, P, STEP_M};

/// What flows at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Molten {
    /// How far inside the lava's edge the place is, m; below 0 outside it.
    pub edge_m: f64,
    /// How much of the light of what is drawn here there is: 1, or less where
    /// the spacing is too wide to show the lava and it is drawn wider.
    pub share: f64,
    /// The lava's surface above the radius, m.
    pub surface_m: f64,
    /// How deep it is here, m.
    pub depth_m: f64,
    /// Which way it flows: along the ground, as long as 1.
    pub flow: V,
    /// Its surface's speed here, m/s: fast in the middle, slower at the edge.
    pub speed_m_s: f64,
    /// The share of it under crust: 0 is bare melt, 1 is black.
    pub crust: f64,
    /// How far down the flow from the lake, m, and how long the middle of the
    /// flow has taken to come from there, s. Both go on through forks and
    /// come together again where arms do.
    pub along_m: f64,
    pub travel_s: f64,
    /// How far from the middle, m: to the right of the flow above 0.
    pub across_m: f64,
}

/// A point of a stream's middle line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub at: P,
    pub level_m: f64,
    /// Half its width, m.
    pub wide_m: f64,
    pub depth_m: f64,
    /// How far its banks stand above it, m.
    pub bank_m: f64,
    /// Half the width of the sheet of cooled lava it lies in, m.
    pub sheet_m: f64,
    pub speed_m_s: f64,
    pub crust: f64,
    pub along_m: f64,
    pub travel_s: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    /// It flows.
    Live,
    /// It ran out some years ago: black, its channel empty.
    Cooled,
    /// Weathered, and things grow on it.
    Old,
    /// Ground built out into the sea, level.
    Delta,
}

/// Points one below another, down the flow.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub age: Age,
    pub nodes: Vec<Node>,
    /// Whether its end is in the sea.
    pub to_sea: bool,
}

#[derive(Clone, Copy, Debug)]
struct Piece {
    age: Age,
    a: Node,
    b: Node,
    /// How far from it it changes anything, m.
    reach_m: f64,
    /// About the most the ground is changed by beside it, m.
    most_m: f64,
}

/// A volcano's lava, live and cooled.
#[derive(Clone, Debug)]
pub struct Lava {
    centre: V,
    east: V,
    north: V,
    radius_m: f64,
    streams: Vec<Stream>,
    pieces: Vec<Piece>,
    /// Which pieces reach each square of a grid [`SQUARE_M`] across.
    near: Vec<Vec<u16>>,
    corner: P,
    side: [usize; 2],
    /// The corners of the square ground all that is live is in.
    live: [P; 2],
    /// No place farther from the middle than this is changed, m.
    reach_m: f64,
}

const SQUARE_M: f64 = 80.0;
/// The part of a stream's speed that its banks take off, at the edge.
const SLOWED: f64 = 0.35;

/// How far from its edge the lava's banks can reach, m.
const BANKS_M: f64 = 170.0;
/// The sheets of cooled lava are as thick as this, about, m.
const SHEET_M: f64 = 5.0;
/// Two of them, one on the other, and what is rough on them, m.
const SHEETS_M: f64 = 25.0;
/// A feature of this size is the finest that has to be seen for the lava's
/// ground to be shown.
const FINE_M: f64 = 90.0;
/// How far from its edge the lava's figures are given at the least, m: it
/// lights the ground so far.
pub const LIT_M: f64 = 60.0;
/// The same with vertices so far apart.
fn around(spacing_m: f64) -> f64 {
    (2.0 * spacing_m + 4.0).max(LIT_M)
}
/// The level of a delta at its brink, m.
const DELTA_M: f64 = 5.0;

/// The volcano: the lone island in the west of the archipelago.
pub const LATITUDE: f64 = -16.9964;
pub const LONGITUDE: f64 = -18.2525;
/// The lake lies in the lowest part of the crater's floor, by its north-west
/// wall.
const LAKE: P = [-760.0, 620.0];
const LAKE_M: f64 = 330.0;
const LAKE_M_S: f64 = 0.4;
const LAKE_CRUST: f64 = 0.45;
/// The crater's own radius, m.
const CRATER_M: f64 = 1_632.0;
/// Within this of the crater's middle the way out is worn down to the lake's
/// own level: the breach in the rim, m.
const BREACH_M: f64 = CRATER_M + 700.0;

/// The zone its ground is in: Kerbin's volcanic fields.
pub(crate) const ZONE: u16 = 9;

/// The lava of a planet that has any.
pub(crate) fn of(planet: &Planet) -> Option<Arc<Lava>> {
    static KERBIN: LazyLock<Arc<Lava>> = LazyLock::new(|| Arc::new(Lava::on_kerbin()));
    (planet.name == "Kerbin").then(|| KERBIN.clone())
}

/// From 0 at a cooled front's foot to 1 on top of it, `e` metres in.
fn front(e: f64, tall_m: f64) -> f64 {
    smoothstep(0.0, 2.2 * tall_m, e)
}
/// A delta's ground: nearly level, then down into the sea. `e` is how far
/// inside its brink.
fn delta_ground(e: f64) -> f64 {
    if e > 0.0 { DELTA_M + 2.0 * smoothstep(0.0, 90.0, e) } else { DELTA_M + 1.1 * e }
}

/// How far the outline of a sheet is moved at a place, of the width it is
/// drawn with: from −0.5 to [`LOBES`]. Round where lava bulged out, with
/// clefts between.
fn lobes(p: P) -> f64 {
    let bulge = |seed: u64, l: f64| noise(seed, [p[0] / l, p[1] / l, 0.5]).abs();
    -0.4 + 0.6 * bulge(501, 260.0) + 0.42 * bulge(502, 95.0) + 0.16 * bulge(503, 34.0) + 0.1 * noise(504, [p[0] / 400.0, p[1] / 400.0, 0.5])
}
const LOBES: f64 = 0.88;
/// The same for the lava's own shore.
fn shore(p: P) -> f64 {
    0.13 * noise(511, [p[0] / 83.0, p[1] / 83.0, 0.5]) + 0.05 * noise(512, [p[0] / 27.0, p[1] / 27.0, 0.5])
}

/// Figures of the pieces near a place, blended by nearness.
#[derive(Default)]
struct Blend {
    sum: f64,
    level: f64,
    bank: f64,
    wide: f64,
    depth: f64,
    speed: f64,
    crust: f64,
    along: f64,
    travel: f64,
    across: f64,
    flow: P,
}

impl Lava {
    fn on_kerbin() -> Lava {
        let planet = recipe::kerbin();
        let radius_m = planet.radius_m;
        let centre = direction(LATITUDE, LONGITUDE);
        let east = normalize([-centre[1], centre[0], 0.0]);
        let north = cross(centre, east);
        let finest = 2.0 / (1u64 << planet.max_level) as f64 * radius_m / crate::sphere::CELLS as f64;
        let bare = |p: P| {
            let dir = normalize(add(centre, scale(add(scale(east, p[0]), scale(north, p[1])), 1.0 / radius_m)));
            (planet.surface)(&planet, dir, &mut Detail::new(finest)).height_m
        };
        let streams = streams(&mut Ground::new(&bare));
        let mut pieces = Vec::new();
        for s in &streams {
            for w in s.nodes.windows(2) {
                let sheet = (1.0 + LOBES) * w[0].sheet_m.max(w[1].sheet_m) + 20.0;
                let reach_m = match s.age {
                    Age::Live => sheet.max(1.2 * w[0].wide_m.max(w[1].wide_m) + BANKS_M),
                    // Down to the sea's bed.
                    Age::Delta => sheet + 150.0,
                    _ => sheet,
                };
                pieces.push(Piece { age: s.age, a: w[0], b: w[1], reach_m, most_m: 0.0 });
            }
        }
        let bound = |f: &dyn Fn(f64, f64) -> f64, k: usize, by: f64, from: f64| pieces.iter().flat_map(|q| [q.a.at[k] + by * q.reach_m, q.b.at[k] + by * q.reach_m]).fold(from, f);
        let corner = [bound(&f64::min, 0, -1.0, f64::MAX), bound(&f64::min, 1, -1.0, f64::MAX)];
        let far = [bound(&f64::max, 0, 1.0, f64::MIN), bound(&f64::max, 1, 1.0, f64::MIN)];
        let side: [usize; 2] = std::array::from_fn(|k| ((far[k] - corner[k]) / SQUARE_M) as usize + 1);
        let mut near = vec![Vec::new(); side[0] * side[1]];
        for (k, square) in near.iter_mut().enumerate() {
            let middle = [corner[0] + ((k % side[0]) as f64 + 0.5) * SQUARE_M, corner[1] + ((k / side[0]) as f64 + 0.5) * SQUARE_M];
            square.extend(pieces.iter().enumerate().filter(|(_, q)| q.from(middle).0 < q.reach_m + 0.7072 * SQUARE_M).map(|(i, _)| i as u16));
        }
        let reach_m = pieces.iter().map(|q| away(q.a.at, [0.0; 2]).max(away(q.b.at, [0.0; 2])) + q.reach_m).fold(0.0, f64::max);
        let mut live = [[f64::MAX; 2], [f64::MIN; 2]];
        for n in streams.iter().filter(|s| s.age == Age::Live).flat_map(|s| &s.nodes) {
            #[allow(clippy::needless_range_loop)]
            for k in 0..2 {
                live[0][k] = live[0][k].min(n.at[k] - 1.2 * n.wide_m);
                live[1][k] = live[1][k].max(n.at[k] + 1.2 * n.wide_m);
            }
        }
        let mut lava = Lava { centre, east, north, radius_m, streams, pieces, near, corner, side, live, reach_m };
        // By trying it: on the lava, at the top of its banks and up the walls
        // they are cut from, all round where it is broad.
        let most: Vec<f64> = lava.pieces.iter().map(|q| {
            if matches!(q.age, Age::Cooled | Age::Old) {
                return SHEETS_M;
            }
            let wide = q.a.wide_m.max(q.b.wide_m).max(if q.age == Age::Delta { 0.6 * q.a.sheet_m } else { 0.0 });
            let ways = if wide > 100.0 { 32 } else { 4 };
            let middle = std::array::from_fn(|k| 0.5 * (q.a.at[k] + q.b.at[k]));
            let by = |p: P| {
                let was = bare(p);
                (lava.shape(lava.direction(p), was, &mut [0.0; MATERIALS], &mut Detail::new(finest)).0 - was).abs()
            };
            let round = (0..ways).flat_map(|k| [8.0, 60.0].map(|out| step(middle, turned([1.0, 0.0], k as f64 / ways as f64), wide + out)));
            round.map(by).fold(by(middle), f64::max) + 2.0 * SHEET_M
        }).collect();
        lava.pieces.iter_mut().zip(most).for_each(|(q, m)| q.most_m = m);
        lava
    }

    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }
    /// The direction of the volcano's middle.
    pub fn centre(&self) -> V {
        self.centre
    }
    /// No place farther from the middle than this is changed, m.
    pub fn reach_m(&self) -> f64 {
        self.reach_m
    }
    /// The direction of a place east and north of the middle.
    pub fn direction(&self, p: P) -> V {
        normalize(add(self.centre, scale(add(scale(self.east, p[0]), scale(self.north, p[1])), 1.0 / self.radius_m)))
    }
    /// The place in direction `dir`, if it is within `more_m` of what the
    /// lava reaches.
    fn place(&self, dir: V, more_m: f64) -> Option<P> {
        let up = dot(dir, self.centre);
        let far = (self.reach_m + more_m) / self.radius_m;
        // cos² of the angle whose tangent is `far`.
        if up <= 0.0 || up * up * (1.0 + far * far) < 1.0 {
            return None;
        }
        let k = self.radius_m / up;
        Some([dot(dir, self.east) * k, dot(dir, self.north) * k])
    }
    fn reaching(&self, p: P) -> &[u16] {
        let (x, y) = ((p[0] - self.corner[0]) / SQUARE_M, (p[1] - self.corner[1]) / SQUARE_M);
        if x < 0.0 || y < 0.0 || x >= self.side[0] as f64 || y >= self.side[1] as f64 {
            return &[];
        }
        &self.near[y as usize * self.side[0] + x as usize]
    }
    /// How much of what it changes on a patch of vertices `spacing_m` apart is
    /// not drawn, and may lie between them, m: 0 where none of it reaches.
    pub(crate) fn left_out(&self, key: PatchKey, spacing_m: f64) -> f64 {
        let hidden = 1.0 - Detail::new(spacing_m).shown(FINE_M);
        if hidden <= 0.0 || key.distance(self.centre, 0) * self.radius_m > self.reach_m {
            return 0.0;
        }
        hidden * self.pieces.iter().fold(0.0, |most, q| {
            if q.most_m <= most {
                return most;
            }
            let middle = std::array::from_fn(|k| 0.5 * (q.a.at[k] + q.b.at[k]));
            let off = key.distance(self.direction(middle), 0) * self.radius_m - 0.5 * away(q.a.at, q.b.at);
            // Farther off than its banks there are only sheets.
            let banks = if q.age == Age::Live { 1.2 * q.a.wide_m.max(q.b.wide_m) + BANKS_M } else { q.reach_m };
            most.max(if off < banks { q.most_m } else if off < q.reach_m { q.most_m.min(SHEETS_M) } else { 0.0 })
        })
    }

    /// The ground the lava has made of ground `h` high, and what it is made
    /// of.
    ///
    /// Each step gives heights no farther apart than it is given, so
    /// `detail.omitted_m` still bounds what was left out before.
    pub(crate) fn shape(&self, dir: V, h: f64, material: &mut [f32; MATERIALS], detail: &mut Detail) -> (f64, bool) {
        let Some(p) = self.place(dir, 0.0) else { return (h, false) };
        let near = self.reaching(p);
        if near.is_empty() {
            return (h, false);
        }
        let spacing = detail.spacing_m;
        let (lobed, wavy) = (1.0 + lobes(p), 1.0 + shore(p));
        // How far inside each sheet, the delta and the empty channels.
        let (mut old, mut cooled, mut delta, mut empty) = (f64::MIN, f64::MIN, f64::MIN, f64::MAX);
        // The same with the sheets no narrower than can be drawn, and how
        // much of their colour that leaves.
        let (mut seen, mut pale) = ([f64::MIN; 2], [0f64; 2]);
        // How far outside the lava.
        let mut q = f64::MAX;
        let mut mix = Blend::default();
        for i in near {
            let s = &self.pieces[*i as usize];
            let (d, t, _) = s.from(p);
            if d >= s.reach_m {
                continue;
            }
            let sheet = lerp(s.a.sheet_m, s.b.sheet_m, t);
            let e = sheet * lobed - d;
            let layer = match s.age {
                Age::Old => {
                    old = old.max(e);
                    0
                }
                Age::Delta => {
                    delta = delta.max(e);
                    1
                }
                _ => {
                    cooled = cooled.max(e);
                    1
                }
            };
            let drawn = sheet.max(0.75 * spacing);
            let e = if drawn > sheet { drawn - d } else { e };
            if e > seen[layer] {
                (seen[layer], pale[layer]) = (e, sheet / drawn);
            }
            let wide = lerp(s.a.wide_m, s.b.wide_m, t) * wavy;
            match s.age {
                Age::Live => {
                    q = q.min(d - wide);
                    mix.add(s, d, t, 0.0, wide, BANKS_M);
                }
                Age::Delta => {}
                // Filled up where it is narrow, and gone where it has no width.
                _ => empty = empty.min(d - wide + 15.0 * smoothstep(4.0, 0.0, wide)),
            }
        }
        // Islands of older ground the sheet went round, not beside the lava.
        let left = 170.0 * (0.36 - noise(521, [p[0] / 230.0, p[1] / 230.0, 0.5])) + 2.0 * (70.0 - q).max(0.0) + 1.5 * delta.max(0.0);
        cooled = cooled.min(left);
        seen[1] = if delta > cooled { seen[1] } else { seen[1].min(left.max(-spacing)) };

        let was = h;
        let mut h = h;
        let on_old = front(old, SHEET_M);
        let on_new = front(cooled.max(delta), SHEET_M);
        let tall = 1.0 + 0.45 * noise(522, [p[0] / 140.0, p[1] / 140.0, 0.5]);
        h += SHEET_M * tall * (0.8 * on_old + on_new);
        if delta > f64::MIN {
            h = h.max(delta_ground(delta));
        }
        // Blocks and ridges, now one and now the other.
        let blocky = smoothstep(-0.15, 0.2, noise(523, [p[0] / 260.0, p[1] / 260.0, 0.5]));
        let on = on_old.max(on_new);
        if on > 0.0 {
            let at = [p[0], p[1], 0.5 * FINE_M];
            h += on * (0.35 + 0.65 * blocky) * detail.broken(524, at, 21.0, 1.5, 3, 0.55);
            h += on * detail.fbm(525, at, 60.0, 1.3, 2, 0.5);
        }
        if empty < 14.0 {
            // An empty channel: its banks, and the floor lava ran out over.
            h += on * (2.2 * smoothstep(-1.0, 3.0, empty) * smoothstep(14.0, 5.0, empty) - 3.6 * smoothstep(1.0, -5.0, empty));
        }
        let mut bank = 0.0;
        if q < BANKS_M {
            let z = mix.level / mix.sum;
            let b = mix.bank / mix.sum * (0.75 + 0.5 * noise(526, [p[0] / 37.0, p[1] / 37.0, 0.5]));
            if q <= 0.0 {
                h = z;
            } else {
                // Banks, from the lava's edge up. What was lower beyond them
                // is buried under their outer side, what was higher is cut
                // back to a steep one.
                let out = (q - 7.0).max(0.0);
                let low = z + b * smoothstep(0.0, 6.0, q) - 0.55 * out - 0.010 * out * out;
                let high = z + b * smoothstep(0.0, 4.0, q) + 0.95 * out + 0.010 * out * out;
                h = h.clamp(low, high);
            }
            bank = smoothstep(-2.0, 2.0, q) * smoothstep(18.0, 6.0, q);
        }

        let shown = detail.shown(FINE_M);
        // What is cut deep is wide too, with its banks: it is still seen where
        // the rest is not. Without it, the crater's rim stands across the lava
        // in its breach from some kilometres off.
        let cut = detail.shown(FINE_M + 2.0 * (h - was).abs());
        detail.omitted_m += (1.0 - cut) * (h - was).abs();
        // In what is drawn, blurred by the distance between the vertices.
        let edge = |e: f64| smoothstep(-0.5 * spacing, 0.5 * spacing + 2.0, e);
        let mut lay = |m: usize, share: f64| {
            let share = share.clamp(0.0, 1.0) as f32;
            material.iter_mut().for_each(|w| *w *= 1.0 - share);
            material[m] += share;
        };
        let share_old = edge(seen[0]) * pale[0];
        let share_new = edge(seen[1]) * pale[1];
        if share_old > 0.0 {
            let grown = smoothstep(-0.35, 0.45, noise(527, [p[0] / 120.0, p[1] / 120.0, 0.5]) + 0.5 * noise(528, [p[0] / 33.0, p[1] / 33.0, 0.5]));
            lay(7, share_old * (0.92 - 0.45 * grown));
            lay(2, share_old * 0.22 * grown);
        }
        if share_new > 0.0 {
            lay(7, 0.97 * share_new);
            lay(ROCK, 0.16 * share_new * blocky * (1.0 - bank));
        }
        if bank > 0.0 {
            lay(7, bank * shown);
            lay(ROCK, 0.40 * bank * shown);
        }
        if q < 0.0 {
            lay(7, shown);
        }
        (if cut < 1.0 { lerp(was, h, cut) } else { h }, share_new.max(share_old) > 0.5)
    }

    /// What flows at a place, or beside it: `None` farther from the lava than
    /// two vertices `spacing_m` apart.
    ///
    /// Lava too narrow to show at the spacing is made wider and fainter, so
    /// that from any distance it is an unbroken line that gives off as much
    /// light as it should.
    pub fn at(&self, dir: V, spacing_m: f64) -> Option<Molten> {
        let margin = around(spacing_m);
        let p = self.place(dir, margin)?;
        if (0..2).any(|k| p[k] < self.live[0][k] - margin || p[k] > self.live[1][k] + margin) {
            return None;
        }
        let wavy = 1.0 + shore(p);
        let least = 0.75 * spacing_m;
        let fades_m = BANKS_M.max(2.0 * margin);
        let (mut edge, mut share, mut inner) = (f64::MIN, 0.0, 0.0);
        let mut mix = Blend::default();
        let mut take = |s: &Piece| {
            if s.age != Age::Live {
                return;
            }
            let (d, t, across) = s.from(p);
            let wide = lerp(s.a.wide_m, s.b.wide_m, t) * wavy;
            let drawn = wide.max(least);
            if drawn - d > edge {
                (edge, share) = (drawn - d, wide / drawn);
            }
            inner = f64::max(inner, 1.0 - d / drawn);
            mix.add(s, d, t, across, drawn, fades_m);
        };
        if fades_m == BANKS_M {
            self.reaching(p).iter().for_each(|i| take(&self.pieces[*i as usize]));
        } else {
            // Those farther off add nothing: `Blend::add`.
            let near = |s: &&Piece| {
                let far = fades_m + least.max(1.2 * s.a.wide_m.max(s.b.wide_m));
                (0..2).all(|k| p[k] > s.a.at[k].min(s.b.at[k]) - far && p[k] < s.a.at[k].max(s.b.at[k]) + far)
            };
            self.pieces.iter().filter(near).for_each(take);
        }
        if edge < -margin || mix.sum <= 0.0 {
            return None;
        }
        let k = 1.0 / mix.sum;
        let out = 1.0 - inner;
        let flow = {
            let l = away(mix.flow, [0.0; 2]).max(1e-12);
            let f = add(scale(self.east, mix.flow[0] / l), scale(self.north, mix.flow[1] / l));
            // Along the ground here, not at the volcano's middle.
            normalize(add(f, scale(dir, -dot(f, dir))))
        };
        let crust = mix.crust * k;
        Some(Molten {
            edge_m: edge,
            share,
            // As `shape` has it, to the bit.
            surface_m: mix.level / mix.sum,
            depth_m: mix.depth * k * (1.0 - out * out).max(0.0),
            flow,
            // As a plug that slides past its banks. It does not stop at them:
            // where two streams meet, the edge of each is in the middle of
            // the other, and what is drawn would be torn there.
            speed_m_s: mix.speed * k * (1.0 - SLOWED * (out * out * out).min(1.0)),
            crust: lerp(crust, 1.0, 0.8 * smoothstep(0.55, 1.0, out)),
            along_m: mix.along * k,
            travel_s: mix.travel * k,
            across_m: mix.across * k,
        })
    }
}

impl Blend {
    /// Adds a piece `d` metres off, `t` of the way along it. One `fades_m`
    /// from its edge adds nothing.
    fn add(&mut self, s: &Piece, d: f64, t: f64, across: f64, wide: f64, fades_m: f64) {
        let q = (d - wide).max(0.0);
        let fade = (1.0 - q / fades_m).max(0.0);
        let near = 1.0 / (q + 3.0);
        let w = fade * fade * near * near * near * near / (1.0 + 4.0 * d * d / (wide * wide + 1.0));
        let mix = |a: f64, b: f64| w * lerp(a, b, t);
        self.sum += w;
        self.level += mix(s.a.level_m, s.b.level_m);
        self.bank += mix(s.a.bank_m, s.b.bank_m);
        self.wide += mix(s.a.wide_m, s.b.wide_m);
        self.depth += mix(s.a.depth_m, s.b.depth_m);
        self.speed += mix(s.a.speed_m_s, s.b.speed_m_s);
        self.crust += mix(s.a.crust, s.b.crust);
        self.along += mix(s.a.along_m, s.b.along_m);
        self.travel += mix(s.a.travel_s, s.b.travel_s);
        self.across += w * across;
        let l = away(s.a.at, s.b.at).max(1e-9);
        self.flow = std::array::from_fn(|k| self.flow[k] + w * (s.b.at[k] - s.a.at[k]) / l);
    }
}

impl Piece {
    /// How far `p` is from it, m, how far along it the nearest point is, 0 to
    /// 1, and how far to the right of its line `p` is.
    fn from(&self, p: P) -> (f64, f64, f64) {
        let (a, b) = (self.a.at, self.b.at);
        let run = [b[0] - a[0], b[1] - a[1]];
        let long2 = (run[0] * run[0] + run[1] * run[1]).max(1e-12);
        let off = [p[0] - a[0], p[1] - a[1]];
        let t = ((off[0] * run[0] + off[1] * run[1]) / long2).clamp(0.0, 1.0);
        let d = away(p, [a[0] + run[0] * t, a[1] + run[1] * t]);
        (d, t, (off[0] * run[1] - off[1] * run[0]) / long2.sqrt())
    }
}

/// How far a place is from a course, m.
fn from_course(course: &[P], p: P) -> f64 {
    course.iter().map(|c| away(*c, p)).fold(f64::MAX, f64::min)
}
/// Which way a course goes at its `k`th point.
fn heading(course: &[P], k: usize) -> P {
    let (a, b) = (course[k.saturating_sub(4)], course[(k + 4).min(course.len() - 1)]);
    let l = away(a, b).max(1e-9);
    [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
}
fn step(p: P, way: P, far_m: f64) -> P {
    [p[0] + way[0] * far_m, p[1] + way[1] * far_m]
}
fn turned(way: P, turns: f64) -> P {
    let (c, s) = turn(turns);
    [way[0] * c - way[1] * s, way[0] * s + way[1] * c]
}
fn even(values: &mut [f64], rounds: usize) {
    for _ in 0..rounds {
        let was = values.to_vec();
        for i in 1..was.len().saturating_sub(1) {
            values[i] = 0.25 * was[i - 1] + 0.5 * was[i] + 0.25 * was[i + 1];
        }
    }
}

/// Everything that has flowed from the volcano.
fn streams(ground: &mut Ground) -> Vec<Stream> {
    let mut out = Vec::new();
    // Flows of other years, over other parts of the rim and down other
    // sides. Turns from east, how far they got (m), and how wide they are.
    for (age, from, long_m, sheet_m) in [
        (Age::Old, 0.28, 9_000.0, 190.0),
        (Age::Old, 0.40, 9_000.0, 240.0),
        (Age::Old, 0.555, 9_000.0, 210.0),
        (Age::Old, 0.90, 3_600.0, 170.0),
        (Age::Cooled, 0.345, 3_300.0, 150.0),
        (Age::Cooled, 0.60, 2_600.0, 130.0),
    ] {
        let start = step([0.0; 2], turned([1.0, 0.0], from), CRATER_M + 330.0);
        let mut course = smooth(ground.descend(start, &|_| false), 6, 2.0 * STEP_M);
        course.truncate((long_m / (2.0 * STEP_M)) as usize);
        let n = course.len() as f64;
        let nodes = course.iter().enumerate().map(|(k, at)| {
            let x = k as f64 / n;
            // It spreads as it slows, and ends in a lobe.
            let sheet_m = sheet_m * (0.55 + 0.75 * x + 0.35 * noise(531, [k as f64 / 9.0, from * 40.0, 0.5]));
            let wide_m = if age == Age::Cooled { 11.0 * smoothstep(1.0, 0.75, x) } else { 7.0 * smoothstep(0.8, 0.5, x) };
            Node { at: *at, level_m: 0.0, wide_m, depth_m: 0.0, bank_m: 0.0, sheet_m, speed_m_s: 0.0, crust: 1.0, along_m: k as f64 * 2.0 * STEP_M, travel_s: 0.0 }
        });
        out.push(Stream { age, nodes: nodes.collect(), to_sea: false });
    }

    let main = smooth(ground.descend(LAKE, &|_| false), 12, STEP_M);
    let mut live = flowing(ground, &main, None);
    let trunk = live.clone();
    // Where the ground beside it falls away another way, it divides.
    let mut taken = vec![main.clone()];
    let (mut arms, mut forks) = (Vec::new(), Vec::new());
    let mut k = 0;
    while k + 40 < main.len() && arms.len() < 2 {
        k += 5;
        if away(main[k], [0.0; 2]) < CRATER_M + 900.0 {
            continue;
        }
        let way = heading(&main, k);
        for side in [-1.0, 1.0] {
            let from = step(main[k], [way[1] * side, -way[0] * side], 75.0);
            // Over its bank, no more.
            if ground.height(from) > live[k].level_m + 9.0 {
                continue;
            }
            let back = |p: P| taken.iter().any(|t| from_course(&t[if std::ptr::eq(t, &taken[0]) { k + 3 } else { 0 }..], p) < 55.0);
            let arm = ground.descend(from, &back);
            let end = arm[arm.len() - 1];
            if back(end) || arm.len() < 30 || taken.iter().any(|t| away(t[t.len() - 1], end) < 500.0) {
                continue;
            }
            let mut course = vec![main[k - 1], main[k]];
            course.extend_from_slice(&arm);
            let course = smooth(course, 8, STEP_M);
            arms.push((course.clone(), live[k - 1]));
            taken.push(course);
            forks.push(k);
            k += 25;
            break;
        }
    }
    let lake = Node { at: LAKE, wide_m: LAKE_M, depth_m: 40.0, bank_m: 5.0, sheet_m: 0.78 * CRATER_M, speed_m_s: LAKE_M_S, crust: LAKE_CRUST, ..live[0] };
    let mut floor = lake;
    floor.at = step([0.0; 2], heading(&main, 0), 5.0);
    out.push(Stream { age: Age::Cooled, nodes: vec![Node { at: [0.0; 2], wide_m: 0.0, ..lake }, Node { wide_m: 0.0, ..floor }], to_sea: false });
    out.push(Stream { age: Age::Live, nodes: vec![Node { sheet_m: 0.0, ..lake }, Node { at: step(LAKE, heading(&main, 0), 60.0), sheet_m: 0.0, ..lake }], to_sea: false });
    braid(&mut out, &mut live, &forks);
    to_the_sea(ground, &mut out, main, live, &[-0.13, 0.015, 0.12], 235.0);
    for (course, from) in arms {
        let nodes = flowing(ground, &course, Some((from, &trunk)));
        to_the_sea(ground, &mut out, course, nodes, &[-0.03, 0.10], 130.0);
    }
    out
}

/// The lava down a course: out of the lake, or out of another stream at a
/// point of it.
fn flowing(ground: &Ground, course: &[P], from: Option<(Node, &[Node])>) -> Vec<Node> {
    let n = course.len();
    // It fills every hollow to its lip and stands a little proud of the
    // ground.
    let lake = ground.height(LAKE) - 4.0;
    let mut level = vec![0.0; n];
    let mut next = f64::MIN;
    for k in (0..n).rev() {
        let stands = ground.height(course[k]) + 0.8 * SHEET_M;
        next = if away(course[k], [0.0; 2]) < BREACH_M { stands.min(lake) } else { stands }.max(next);
        level[k] = next;
    }
    if let Some((f, other)) = from {
        // One surface with the other's until it is clear of it, and then down
        // to its own no more steeply than lava falls.
        let mut was = f.level_m;
        for (z, p) in level.iter_mut().zip(course) {
            let beside = |w: &[Node]| {
                let (d, t, _) = Piece { age: Age::Live, a: w[0], b: w[1], reach_m: 0.0, most_m: 0.0 }.from(*p);
                (d - w[0].wide_m, lerp(w[0].level_m, w[1].level_m, t))
            };
            let (off, held) = other.windows(2).map(beside).fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
            let least = lerp(held, was - 0.3 * STEP_M, smoothstep(20.0, 70.0, off));
            *z = z.max(least).min(was);
            was = *z;
        }
    }
    let from = from.map(|(f, _)| f);
    even(&mut level, 6);
    let slope: Vec<f64> = (0..n).map(|k| (level[k.saturating_sub(2)] - level[(k + 2).min(n - 1)]) / (STEP_M * 4.0)).collect();
    let part = if from.is_some() { 0.62 } else { 1.0 };
    let mut speed: Vec<f64> = slope.iter().map(|s| 1.6 + 19.0 * s.min(0.6)).collect();
    even(&mut speed, 4);
    // As much goes through everywhere: where it is slow it is wide.
    let mut wide: Vec<f64> = speed.iter().map(|v| part * (105.0 / v).clamp(13.0, 42.0)).collect();
    even(&mut wide, 6);
    let (mut along, mut travel, crust) = from.map_or((LAKE_M, 0.0, 0.12), |f| (f.along_m, f.travel_s, f.crust));
    (0..n)
        .map(|k| {
            if k > 0 {
                let far = away(course[k - 1], course[k]);
                along += far;
                travel += far / (0.5 * (speed[k - 1] + speed[k]));
            }
            // It crusts over with time, and is torn open where it is fast.
            let old = 1.0 - libm::exp(-(along - LAKE_M).max(0.0) / 7_000.0);
            let crust = crust.max(0.12 + 0.75 * old - 0.022 * (speed[k] - 3.0)).min(0.85);
            // One surface with the lake's, until it is out of it.
            let gone = if from.is_some() { 1.0 } else { smoothstep(0.7 * LAKE_M, 1.15 * LAKE_M, away(course[k], LAKE)) };
            let crust = lerp(LAKE_CRUST, crust, gone);
            let spread = noise(532, [along / 700.0, part * 9.0, 0.5]);
            Node {
                at: course[k],
                level_m: level[k],
                wide_m: wide[k],
                depth_m: 2.5 + 0.1 * wide[k],
                bank_m: 3.4,
                sheet_m: wide[k] + part * (190.0 + 90.0 * spread + 110.0 * smoothstep(3_000.0, 7_000.0, along)),
                speed_m_s: lerp(LAKE_M_S, speed[k], gone),
                crust,
                along_m: along,
                travel_s: travel,
            }
        })
        .collect()
}

/// Parts a live stream in two, for a little way, where it is wide and slow
/// and nothing else happens: the ground between is an island.
fn braid(out: &mut Vec<Stream>, nodes: &mut [Node], forks: &[usize]) {
    const LONG: usize = 15;
    let mut k = 0;
    while k + LONG + 20 < nodes.len() {
        let middle = nodes[k + LONG / 2];
        let busy = forks.iter().any(|f| k < f + 8 && *f < k + LONG + 8);
        if busy || middle.wide_m < 27.0 || away(middle.at, [0.0; 2]) < BREACH_M {
            k += 1;
            continue;
        }
        let was: Vec<Node> = nodes[k..=k + LONG].to_vec();
        let course: Vec<P> = was.iter().map(|n| n.at).collect();
        let arm = |side: f64| -> Vec<Node> {
            let part = |(i, n): (usize, &Node)| {
                let s = turn(0.5 * i as f64 / LONG as f64).1;
                let (apart, way) = (s * s, heading(&course, i));
                let off = side * apart * (0.8 * n.wide_m + 11.0);
                Node { at: step(n.at, [way[1], -way[0]], off), wide_m: n.wide_m * lerp(1.0, 0.55 + 0.08 * side, apart), ..*n }
            };
            was.iter().enumerate().map(part).collect()
        };
        nodes[k..=k + LONG].copy_from_slice(&arm(1.0));
        out.push(Stream { age: Age::Live, nodes: arm(-1.0), to_sea: false });
        k += LONG + 25;
    }
}

/// Lays down a live stream whose course ends at the shore: the delta it has
/// built there, and the toes it goes over its brink by, each turned from the
/// stream's way by so many turns. One that ends anywhere else just ends.
fn to_the_sea(ground: &Ground, out: &mut Vec<Stream>, course: Vec<P>, mut nodes: Vec<Node>, toes: &[f64], wide_m: f64) {
    let last = course.len() - 1;
    let way = heading(&course, last);
    let shore = course[last];
    let end = nodes[last];
    let sea = |p: P| ground.height(p) < 0.0;
    if !sea(step(shore, way, 0.75 * wide_m)) {
        out.push(Stream { age: Age::Live, nodes, to_sea: false });
        return;
    }
    let base = Node { sheet_m: wide_m, wide_m: 0.0, level_m: DELTA_M, bank_m: 0.0, depth_m: 0.0, ..end };
    // It fans out, and at each toe farther: some have run longer than others.
    let lobe = |way: P, ends: [(f64, f64); 2]| ends.map(|(k, w)| Node { at: step(shore, way, k * wide_m), sheet_m: w * wide_m, ..base });
    let mut delta = vec![lobe(way, [(-0.6, 0.6), (0.55, 0.85)])];
    delta.extend(toes.iter().map(|turns| {
        let uneven = |seed: u64| noise(seed, [turns * 37.0, 0.3, 0.5]);
        lobe(turned(way, 1.4 * turns), [(0.4, 0.5), (1.15 + 0.6 * uneven(534), 0.36 + 0.2 * uneven(535))])
    }));
    let brink = |p: P| {
        let from = |d: &[Node; 2]| {
            let (off, t, _) = Piece { age: Age::Delta, a: d[0], b: d[1], reach_m: 0.0, most_m: 0.0 }.from(p);
            lerp(d[0].sheet_m, d[1].sheet_m, t) * (1.0 + lobes(p)) - off
        };
        delta.iter().map(from).fold(f64::MIN, f64::max)
    };
    // The toes leave it where the delta begins.
    let fork = last.saturating_sub((0.5 * wide_m / STEP_M) as usize + 1);
    let least = delta_ground(1e3) + 1.0;
    for n in nodes.iter_mut() {
        n.level_m = n.level_m.max(least);
    }
    let from = nodes[fork];
    for turns in toes {
        let mut toe = vec![from];
        let own = |seed: u64, x: f64| noise(seed, [x, turns * 90.0, 0.5]);
        // How wide it is where it goes over, and how far it feels its way.
        let narrow = 10.0 + 5.0 * own(536, 0.3);
        for k in 1..70 {
            let was = toe[k - 1];
            let x = k as f64;
            let mut bend = turns * (x / 7.0).min(1.0) + (x / 9.0).min(1.0) * (0.17 * own(533, x / 9.0) + 0.06 * own(537, x / 3.7));
            // Not along the beach.
            for _ in 0..6 {
                if x < 8.0 || sea(step(was.at, turned(way, bend), 60.0)) {
                    break;
                }
                bend *= 0.6;
            }
            let at = step(was.at, turned(way, bend), 0.5 * STEP_M);
            let e = brink(at);
            let far = 0.5 * STEP_M;
            let speed_m_s = lerp(was.speed_m_s, if e < 10.0 { 3.0 } else { 1.3 }, 0.2);
            toe.push(Node {
                at,
                level_m: was.level_m.min(delta_ground(e) + 0.8 + (from.level_m - least) * smoothstep(8.0, 0.0, k as f64)),
                wide_m: lerp(was.wide_m, narrow * (1.0 + 0.7 * own(538, x / 5.0)), 0.22),
                bank_m: 1.6,
                sheet_m: 0.0,
                speed_m_s,
                crust: (was.crust + 0.012).min(0.88),
                along_m: was.along_m + far,
                travel_s: was.travel_s + far / speed_m_s,
                ..was
            });
            // Down into the water.
            if e < -14.0 {
                break;
            }
        }
        out.push(Stream { age: Age::Live, nodes: toe, to_sea: true });
    }
    nodes.truncate(fork + 1);
    out.push(Stream { age: Age::Live, nodes, to_sea: false });
    out.extend(delta.iter().map(|d| Stream { age: Age::Delta, nodes: d.to_vec(), to_sea: false }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_route_is_the_same_each_time_it_is_worked_out() {
        let made: Vec<Lava> = std::thread::scope(|s| (0..3).map(|_| s.spawn(Lava::on_kerbin)).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        // Debug text of an f64 says all its bits.
        assert_eq!(format!("{:?}", made[0]), format!("{:?}", made[1]));
        assert_eq!(format!("{:?}", made[0]), format!("{:?}", made[2]));
    }
    #[test]
    fn the_grid_misses_no_piece() {
        let l = Lava::on_kerbin();
        for k in 0..40_000 {
            let p: P = std::array::from_fn(|c| 9_000.0 * noise(40 + c as u64, [k as f64 * 0.37, 0.2, 0.6]));
            for (i, _) in l.pieces.iter().enumerate().filter(|(_, q)| q.from(p).0 < q.reach_m) {
                assert!(l.reaching(p).contains(&(i as u16)), "piece {i} is missing at {p:?}");
            }
        }
    }
}
