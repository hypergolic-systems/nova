//! Vall: a shell of ice broken into plates over a sea nobody sees.
//!
//! Where two plates were pushed together a sharp range stands, so that the
//! ranges make a net, as stock's do; where two were drawn apart the ice lies
//! in grooves, side by side for hundreds of kilometres, as on Ganymede; and
//! some only cracked. Plates that sank were flooded and froze over again: the
//! smooth blue plains between the ranges, stock's basins. Others broke into
//! rafts that froze in where they drifted, as on Europa. In the southern
//! valleys the cracks are still open, and the frost of their vents lies white
//! about them.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, horn, scattered, CraterLaw, Craters, Peaks};
use crate::math::{add, bent_ranges, cross, direction, dot, floor, hash, length, lerp, mask, mask_field, noise_field, normalize, scale, smoothstep, sub, unit, Detail, Field, Highest, V};
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn vall() -> Planet {
    Planet {
        name: "Vall",
        radius_m: 300_000.0,
        max_level: 13,
        sea: None,
        air: None,
        seed: 0x5641_4c4c,
        max_relief_m: 14_000.0,
        dark_rock: false,
        zones: &["Uplands", "Frozen Sea", "Ranges", "Grooved Belt", "Broken Ice", "Open Cracks"],
        palette: [
            // Old ice, refrozen sea, frost, grooved ice, bare ice, salt stain,
            // pale ice, the ice between the rafts.
            [0.215, 0.345, 0.368],
            [0.090, 0.185, 0.225],
            [0.600, 0.700, 0.715],
            [0.285, 0.425, 0.445],
            [0.150, 0.245, 0.275],
            [0.150, 0.150, 0.120],
            [0.380, 0.500, 0.515],
            [0.070, 0.128, 0.145],
        ],
        surface: vall_surface,
        surfaces: |planet, grid| surfaces(planet, grid, vall_land, vall_ground),
        source: include_bytes!("vall.rs"),
    }
}

/// What became of a plate.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    /// It sank and was flooded.
    Sank,
    /// It broke up.
    Broke,
    /// It stands as it was.
    Stands,
}
use Fate::*;
struct Plate {
    centre: V,
    level_m: f64,
    fate: Fate,
    /// Plates of one basin have no range between them. 0: of none.
    basin: u8,
}
const NORTHEAST: u8 = 1;
const NORTHWEST: u8 = 2;
const SOUTHERN: u8 = 3;
const VALLEYS: u8 = 4;
/// Its plates, about where stock has its basins: latitude, longitude, the
/// height of the middle.
static PLATES: LazyLock<Vec<Plate>> = LazyLock::new(|| {
    const ALL: [(f64, f64, f64, Fate, u8); 70] = [
        (58.0, -152.0, 700.0, Sank, NORTHEAST),
        (51.0, 166.0, 900.0, Sank, NORTHEAST),
        (40.0, -168.0, 800.0, Sank, NORTHEAST),
        (65.0, -120.0, 900.0, Sank, NORTHEAST),
        (39.0, -98.0, 1_100.0, Sank, 0),
        (50.0, -12.0, 700.0, Sank, NORTHWEST),
        (43.0, 25.0, 650.0, Sank, NORTHWEST),
        (60.0, 14.0, 1_000.0, Sank, NORTHWEST),
        (-40.0, 21.0, 600.0, Sank, SOUTHERN),
        (-64.0, 8.0, 700.0, Sank, SOUTHERN),
        (-60.0, 47.0, 1_000.0, Sank, SOUTHERN),
        (-24.0, -134.0, 600.0, Sank, VALLEYS),
        (-21.0, -160.0, 900.0, Sank, VALLEYS),
        (-44.0, -146.0, 700.0, Sank, VALLEYS),
        (-42.0, -114.0, 700.0, Sank, VALLEYS),
        (-41.0, -174.0, 1_000.0, Sank, VALLEYS),
        (-21.0, 168.0, 900.0, Sank, VALLEYS),
        (68.0, -86.0, 1_800.0, Broke, 0),
        (64.0, -48.0, 1_500.0, Stands, 0),
        (71.0, -18.0, 1_900.0, Broke, 0),
        (52.0, -84.0, 1_300.0, Sank, 0),
        (47.0, -52.0, 1_900.0, Stands, 0),
        (29.0, -76.0, 1_800.0, Broke, 0),
        (18.0, -107.0, 700.0, Sank, 0),
        (9.0, -78.0, 700.0, Sank, 0),
        (14.0, -52.0, 1_600.0, Sank, 0),
        (24.0, -34.0, 2_100.0, Stands, 0),
        (20.0, -14.0, 1_500.0, Broke, 0),
        (4.0, -18.0, 1_900.0, Stands, 0),
        (15.0, 14.0, 1_700.0, Broke, 0),
        (19.0, 44.0, 1_100.0, Sank, 0),
        (40.0, 57.0, 1_000.0, Sank, 0),
        (29.0, 73.0, 2_200.0, Stands, 0),
        (9.0, 75.0, 1_400.0, Sank, 0),
        (-5.0, 48.0, 1_300.0, Sank, 0),
        (-12.0, -66.0, 1_200.0, Broke, 0),
        (-14.0, -47.0, 900.0, Sank, 0),
        (-20.0, -100.0, 700.0, Sank, 0),
        (-3.0, -97.0, 1_700.0, Stands, 0),
        (-7.0, -138.0, 1_300.0, Sank, 0),
        (13.0, -132.0, 1_600.0, Broke, 0),
        (4.0, -158.0, 1_800.0, Stands, 0),
        (22.0, -172.0, 1_300.0, Sank, 0),
        (-6.0, 178.0, 1_500.0, Broke, 0),
        (-21.0, 46.0, 500.0, Sank, 0),
        (-25.0, 16.0, 1_900.0, Broke, 0),
        (-8.0, 4.0, 2_400.0, Stands, 0),
        (-22.0, -18.0, 2_200.0, Stands, 0),
        (-41.0, -52.0, 700.0, Sank, 0),
        (-36.0, -86.0, 1_600.0, Broke, 0),
        (-46.0, -20.0, 1_900.0, Broke, 0),
        (-40.0, 94.0, 900.0, Sank, 0),
        (-36.0, 66.0, 2_400.0, Stands, 0),
        (-30.0, 118.0, 1_600.0, Broke, 0),
        (-12.0, 82.0, 2_300.0, Stands, 0),
        (-18.0, 139.0, 500.0, Sank, 0),
        (-1.0, 119.0, 800.0, Sank, 0),
        (9.0, 146.0, 500.0, Sank, 0),
        (17.0, 104.0, 1_000.0, Sank, 0),
        (47.0, 119.0, 700.0, Sank, 0),
        (32.0, 136.0, 1_700.0, Broke, 0),
        (24.0, 162.0, 700.0, Sank, 0),
        (-52.0, 154.0, 1_100.0, Sank, 0),
        (-57.0, 122.0, 2_200.0, Stands, 0),
        (66.0, 122.0, 1_700.0, Broke, 0),
        (69.0, 84.0, 1_400.0, Sank, 0),
        (55.0, 82.0, 2_100.0, Stands, 0),
        (-68.0, -80.0, 1_900.0, Broke, 0),
        (-82.0, 170.0, 1_500.0, Stands, 0),
        (84.0, 40.0, 1_700.0, Stands, 0),
    ];
    ALL.iter().map(|&(lat, lon, level_m, fate, basin)| Plate { centre: direction(lat, lon), level_m, fate, basin }).collect()
});
/// Where stock's ring of standing stones is: level ground.
static STONES: LazyLock<V> = LazyLock::new(|| direction(-60.089, 83.780));
const STONES_M: f64 = 1_150.0;
const VALL_LAW: CraterLaw = CraterLaw { complex_m: 6_000.0, wear: 0.9 };
/// Its craters but for the smallest: few, for its ice is young.
fn vall_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 4, law: VALL_LAW, largest_m: 26_000.0, smallest_m: 1_300.0, kept: (0.02, 0.34) }
}

/// How the plates meet at a place.
#[derive(Clone, Copy, Default)]
struct Joins {
    /// How far into a range this is, 0 to 1, with its slope; and how high the
    /// ranges here are, about 1.
    range: Highest,
    /// Its crest: 1 along the middle of it, falling away to both sides.
    crest: Highest,
    tall: f64,
    weight: f64,
    /// Grooves: how high they stand, m, and how much of the place is theirs.
    grooves: Option<Field>,
    grooved: f64,
    /// How pale the lane of grooves here is, 0 to 1.
    lanes: f64,
    /// Metres to the nearest crack, and to the nearest that is open.
    crack_m: f64,
    open_m: f64,
}

/// The plates about a place: their level, how much each fate has of it, and
/// how they meet.
struct Plates {
    level_m: f64,
    sank: f64,
    broke: f64,
    joins: Joins,
    /// The place itself, bent as the long cracks are.
    at: V,
}
/// How far from a join anything of it is found, m.
const REACH_M: f64 = 30_000.0;
/// How far past where three plates meet the join of two of them runs on, as
/// the difference of two cosines.
const PAST: f64 = 0.018;

/// Where a place would lie were the plates' edges straight; and without the
/// small bends, which grooves and long cracks do not follow.
fn bends(seed: u64, p: V) -> (Bent, Bent) {
    const REACH: f64 = 17_500.0;
    let mut by = [Field::flat(0.0); 3];
    let mut smooth = by;
    let (mut k, mut a) = (1.0 / 64_000.0, REACH);
    for octave in 0..5 {
        for (i, by) in by.iter_mut().enumerate() {
            let n = noise_field(seed + 15_485_863 * i as u64 + 104_729 * octave, scale(p, k));
            *by = *by + n.map(n.v * a, k * a);
        }
        if octave == 1 {
            smooth = by;
        }
        k *= 2.0;
        a *= 0.5;
    }
    let bent = |by: [Field; 3]| Bent { at: add(p, by.map(|b| b.v)), moved: by.map(|b| b.g) };
    (bent(by), bent(smooth))
}
/// A place moved, as [`crate::math::Warped`].
struct Bent {
    at: V,
    moved: [V; 3],
}
impl Bent {
    fn back(&self, f: Field) -> Field {
        Field { v: f.v, g: self.moved.iter().zip(f.g).fold(f.g, |g, (m, k)| add(g, scale(*m, k))) }
    }
}

fn plates(seed: u64, p: V, r: f64, detail: &Detail) -> Plates {
    let (warped, smooth) = bends(seed + 1, p);
    let q = scale(warped.at, 1.0 / r);
    let mut near: [(f64, usize); 8] = [(-2.0, 0); 8];
    for (i, plate) in PLATES.iter().enumerate() {
        let c = dot(q, plate.centre);
        if c > near[7].0 {
            let mut k = 7;
            while k > 0 && near[k - 1].0 < c {
                near[k] = near[k - 1];
                k -= 1;
            }
            near[k] = (c, i);
        }
    }
    let best = near[0].0;
    // The nearest plate's own, and its neighbours' within some kilometres.
    let (mut level, mut sank, mut broke, mut all) = (0.0, 0.0, 0.0, 0.0);
    for &(c, i) in &near {
        let w = smoothstep(0.045, 0.0, best - c);
        let w = w * w;
        let plate = &PLATES[i];
        level += w * plate.level_m;
        sank += w * (plate.fate == Sank) as u8 as f64;
        broke += w * (plate.fate == Broke) as u8 as f64;
        all += w;
    }
    let mut joins = Joins { crack_m: REACH_M, open_m: REACH_M, ..Joins::default() };
    for a in 0..near.len() {
        for b in a + 1..near.len() {
            // Both must be among the nearest here, or nearly.
            let third = if a > 0 { best } else if b > 1 { near[1].0 } else { near[2].0 };
            let there = smoothstep(PAST, 0.0, third - near[b].0);
            if there <= 0.0 {
                break;
            }
            let (i, j) = (near[a].1.min(near[b].1), near[a].1.max(near[b].1));
            join(seed, p, &warped, &smooth, i, j, there, detail, &mut joins);
        }
    }
    joins.tall /= joins.weight.max(1e-9);
    Plates { level_m: level / all, sank: sank / all, broke: broke / all, joins, at: smooth.at }
}

/// Adds what stands where plates `i` and `j` meet.
#[allow(clippy::too_many_arguments)]
fn join(seed: u64, p: V, warped: &Bent, smooth: &Bent, i: usize, j: usize, there: f64, detail: &Detail, out: &mut Joins) {
    let (a, b) = (&PLATES[i], &PLATES[j]);
    let across = sub(b.centre, a.centre);
    let l = 1.0 / length(across);
    // Metres from where they meet, below 0 on the first's side.
    let d = Field { v: dot(warped.at, across) * l, g: scale(across, l) };
    if d.v.abs() >= REACH_M {
        return;
    }
    let d = warped.back(d);
    let h = hash(seed, i as i64, j as i64, 7);
    let lot = unit(h, 1);
    let one_basin = a.basin != 0 && a.basin == b.basin;
    if !one_basin && lot < 0.62 {
        // A range, broad or narrow, high or low, with spurs out over the
        // plates and passes through it.
        let wide = 13_000.0 + 8_000.0 * unit(h, 2);
        let pass = mask_field(seed + 11 + i as u64 * 97 + j as u64, p, 52_000.0, 2, 0.5).step(-0.55, 0.10);
        let spurs = mask_field(seed + 14, p, 21_000.0, 3, 0.55) * (1.1 * wide);
        // It swells and thins along its length.
        let thin = mask_field(seed + 17, p, 88_000.0, 2, 0.5);
        let spurs = spurs + thin * 17_000.0;
        let up = (d.rounded(2_500.0) + spurs).step(wide, 1_000.0) * d.abs().step(REACH_M, 0.8 * REACH_M) * pass * there;
        let w = up.v * up.v + 1e-6 * there;
        out.range.add(up);
        let wander = mask_field(seed + 15, p, 26_000.0, 3, 0.5) * 6_500.0;
        let crest = (d + wander).rounded(700.0) * (-1.0 / (0.95 * wide)) + thin * -0.55 + 1.0;
        out.crest.add(crest.over(Field::flat(0.0), 0.12) * pass * there);
        out.tall += w * (0.72 + 0.50 * unit(h, 3));
        out.weight += w;
    } else if !one_basin && lot < 0.88 {
        // Grooves. They start and stop, and lie in lanes of unlike depth.
        let within = d.abs().step(REACH_M, 0.75 * REACH_M).v;
        let d = smooth.back(Field { v: dot(smooth.at, across) * l, g: scale(across, l) });
        let wide = 15_000.0 + 13_000.0 * unit(h, 2);
        let ragged = mask_field(seed + 16, p, 30_000.0, 3, 0.5) * 9_000.0;
        let ends = (d.rounded(500.0) + ragged).step(wide, 0.70 * wide) * (there * within);
        if ends.v <= 0.0 {
            return;
        }
        let apart = 2_300.0 + 1_300.0 * unit(h, 4);
        let lane = d * (1.0 / apart);
        let t = lane.v * std::f64::consts::TAU;
        let deep = 0.45 + 0.55 * libm::sin(0.37 * t + 6.0 * unit(h, 5));
        let along = mask(seed + 12, p, 24_000.0, 2);
        let deep = 150.0 * (0.35 + 0.65 * deep * deep) * (1.0 + 0.9 * along);
        let (c, s) = crate::math::turn(lane.v);
        // Crests narrower than the troughs between them.
        let (c2, s2) = (c * c - s * s, 2.0 * s * c);
        let wave = lane.map(c + 0.28 * c2, -std::f64::consts::TAU * (s + 0.56 * s2));
        let w = detail.shown(apart);
        let stands = wave * (deep * ends.v * w) + ends * -220.0;
        out.grooves = Some(out.grooves.map_or(stands, |g| g + stands));
        out.lanes = lerp(out.lanes, smoothstep(-0.7, 0.8, libm::sin(0.5 * t + 2.0 * libm::sin(0.13 * t) + 6.0 * unit(h, 6)) + 0.4 * libm::sin(0.17 * t) + 1.3 * along), ends.v);
        out.grooved = out.grooved.max(ends.v);
    } else {
        // A crack. In the southern valleys it is open.
        let far = d.v.abs() + (1.0 - there) * REACH_M;
        if a.basin == VALLEYS && one_basin {
            out.open_m = out.open_m.min(far);
        } else {
            out.crack_m = out.crack_m.min(far);
        }
    }
}

/// Long cracks that cross everything, a ridge either side where they were
/// pressed shut again and again: the way across each, and the way along it to
/// the middle of its length.
static LINES: LazyLock<Vec<(V, V)>> = LazyLock::new(|| {
    (0..46)
        .map(|k| {
            let h = hash(0x4c49_4e45, k, 0, 0);
            let across = normalize([0, 1, 2].map(|i| unit(h, i) - 0.5));
            let other = normalize([3, 4, 5].map(|i| unit(h, i) - 0.5));
            (across, normalize(cross(across, other)))
        })
        .collect()
});
/// Metres to the nearest of them, and how plain it is there, 0 to 1.
fn lines(q: V, r: f64) -> (f64, f64) {
    let (mut least, mut plain) = (LINE_M, 0.0f64);
    for (across, along) in LINES.iter() {
        let off = dot(q, *across);
        if off.abs() < LINE_M {
            // Each runs over a part of the globe only.
            let there = smoothstep(0.50, 0.68, dot(q, *along) / r);
            least = least.min(off.abs() + (1.0 - there) * LINE_M);
            plain = plain.max(there * smoothstep(LINE_M, 0.5 * LINE_M, off.abs()));
        }
    }
    (least, plain)
}
const LINE_M: f64 = 9_000.0;

/// One piece of a surface broken into pieces about `size_m` across.
pub(crate) struct Piece {
    /// Metres to its nearest edge.
    pub edge_m: f64,
    pub hash: u64,
    /// From its middle to the place, m.
    pub from: V,
}
/// The piece `p` lies on. Its edges are straight; for others bend `p` first.
/// What stands on a piece must come to nothing at its edge.
pub(crate) fn piece(seed: u64, p: V, size_m: f64) -> Piece {
    let q = scale(p, 1.0 / size_m);
    let base = q.map(floor);
    let mut all = [([0.0; 3], 0u64); 27];
    let (mut least, mut mine) = (f64::MAX, 0);
    for (k, one) in all.iter_mut().enumerate() {
        let c = [base[0] + (k % 3) as i64 - 1, base[1] + (k / 3 % 3) as i64 - 1, base[2] + (k / 9) as i64 - 1];
        let h = hash(seed, c[0], c[1], c[2]);
        let at: V = std::array::from_fn(|i| c[i] as f64 + 0.15 + 0.7 * (h >> (21 * i) & 0x1f_ffff) as f64 / 2_097_152.0);
        let off = sub(q, at);
        let d = dot(off, off);
        *one = (off, h);
        if d < least {
            (least, mine) = (d, k);
        }
    }
    let (from, h) = all[mine];
    let mut edge = f64::MAX;
    for (k, (off, _)) in all.iter().enumerate() {
        if k != mine {
            // From the plane halfway between the two.
            let way = sub(from, *off);
            edge = edge.min((dot(*off, *off) - least) * 0.5 / length(way));
        }
    }
    Piece { edge_m: edge * size_m, hash: h, from: scale(from, size_m) }
}

fn vall_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = vall_land(planet, dir, detail);
    vall_ground(planet, dir, &land, detail)
}

land! {
    /// Vall but for its rafts, its gullies and all that is smaller.
    VallLand { bend, range, ribs_m, ribs_left_m, frozen, shore, grooved, lanes, crack_m, open_m, line_m, line, broke, broad, fine, fresh, floors, stones }
}

fn vall_land(planet: &Planet, dir: V, detail: &mut Detail) -> VallLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let Plates { level_m, sank, broke, joins, at } = plates(s, p, r, detail);
    let range = joins.range.get();
    let mut bend = 2e-5;

    // Old ice, uneven; more so where it stands.
    let swell = mask_field(s + 2, p, 46_000.0, 5, 0.55);
    let mut shape = Field::flat(level_m) + swell * lerp(1_900.0, 1_300.0, sank);
    // Where it stands, the stumps of older ranges.
    let old = (1.0 - sank) * (1.0 - broke) * (1.0 - range.v);
    if old > 0.0 {
        let (ridge, ridge_bend) = bent_ranges(s + 20, p, 27_000.0, 4);
        shape = shape + ridge * (1_150.0 * old);
        bend += ridge_bend * 1_150.0 * old;
    }
    let mut ribs = (0.0, 0.0);
    if range.v > 0.0 {
        let (ridge, ridge_bend) = bent_ranges(s + 3, p, 19_000.0, 4);
        // Peaks stand on the crest and its spurs, not beside it.
        let crest = joins.crest.get() * range.step(0.0, 0.6);
        let share = (range * (ridge * 0.6 + crest * 0.7)).step(0.25, 0.85);
        let mut peaks = Peaks::default();
        if share.v > 0.0 {
            for (class, cell) in [(0, 15_000.0), (1, 7_500.0)] {
                scattered(s + 82 + class, dir, r, cell, |centre, k| {
                    let radius_m = cell * (0.38 + 0.12 * unit(k, 4));
                    peaks.add(horn(p, centre, r, radius_m, radius_m * (0.20 + 0.18 * unit(k, 5)), k), 0.16 * ridge.v, detail);
                });
            }
            ribs = peaks.ribs();
            ribs = (joins.tall * share.v * ribs.0, joins.tall * share.v * ribs.1);
        }
        let (peaks, peaks_bend) = peaks.get();
        shape = shape + (range * (ridge * 2_900.0 + 300.0) + crest * 2_600.0 + peaks * share) * joins.tall;
        bend += joins.tall * (range.v * ridge_bend * 2_900.0 + peaks_bend * share.v + 3e-5 * smoothstep(0.0, 0.1, range.v));
    }
    if let Some(grooves) = joins.grooves {
        shape = shape + grooves;
        // Few gullies in a groove's side: it is no wider than one.
        bend += 6e-4 * joins.grooved;
    }
    detail.omitted_m += 700.0 * joins.grooved * (1.0 - detail.shown(2_300.0));

    // Large craters. The sea that froze has buried most that lay low.
    let kept = |c: V, _: f64| if mask(s + 5, scale(c, r), 90_000.0, 2) > 0.0 { 0.34 } else { 0.10 };
    let (young, fresh, floors) = vall_craters(planet).at(dir, r, detail, kept);
    shape = shape + young * (1.0 - 0.8 * range.v);

    // What rose through the plates that sank froze level, and its shores
    // follow the ground it found.
    let (mut frozen, mut shore) = (0.0, 0.0);
    if sank > 0.0 {
        // Below any ground there is where the plates that sank end.
        let level = level_m + 60.0 - 7_000.0 * smoothstep(0.75, 0.0, sank);
        let rough = smoothstep(0.0, 0.3, sank) * detail.fbm(s + 6, p, 7_000.0, 90.0, 4, 0.5);
        frozen = smoothstep(-60.0, 70.0, level - shape.v - rough);
        shore = smoothstep(500.0, 0.0, level - shape.v - rough) * frozen;
        let sea = Field::flat(level + detail.fbm(s + 7, p, 26_000.0, 34.0, 3, 0.5));
        let flat = shape + Field::flat(rough);
        shape = flat.over(sea, 130.0);
        bend += 1e-3 * frozen;
    }
    let broke = smoothstep(0.34, 0.74, broke * (0.66 + 1.6 * mask(s + 8, p, 70_000.0, 5))) * (1.0 - smoothstep(0.02, 0.3, range.v)) * (1.0 - joins.grooved) * (1.0 - frozen);
    let stones = away_from(p, *STONES, r).step(3_200.0, 700.0);
    shape = shape.towards(Field::flat(STONES_M), stones);
    let broad = mask(s + 9, p, 80_000.0, 5);
    let fine = mask(s + 10, p, 14_000.0, 4);
    let (line_m, line) = lines(at, r);
    VallLand { shape, bend, range: range.v, ribs_m: ribs.0, ribs_left_m: ribs.1, frozen, shore, grooved: joins.grooved, lanes: joins.lanes, crack_m: joins.crack_m, open_m: joins.open_m, line_m, line, broke, broad, fine, fresh, floors, stones: stones.v }
}

/// The ridges of a crack `x_m` away, one either side, `tall_m` high at most.
fn double_ridge(x_m: f64, wide_m: f64, tall_m: f64, detail: &mut Detail) -> f64 {
    if x_m >= 1.5 * wide_m {
        return 0.0;
    }
    let w = detail.shown(1.6 * wide_m);
    detail.omitted_m += (1.0 - w) * tall_m;
    w * tall_m * smoothstep(1.5 * wide_m, 0.62 * wide_m, x_m) * smoothstep(-0.25 * wide_m, 0.62 * wide_m, x_m)
}

/// How far the ice between the rafts lies below them, m.
const RAFT_M: f64 = 230.0;

fn vall_ground(planet: &Planet, dir: V, land: &VallLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let VallLand { shape, bend, range, frozen, shore, grooved, lanes, crack_m, open_m, line_m, line, broke, broad, fine, fresh, floors, stones, .. } = *land;
    let mut h = shape.v + land.ribs_m;
    detail.omitted_m += land.ribs_left_m;

    // Ice falls down its steep faces in chutes.
    let wear = lerp(0.08, 0.20, range) * (1.0 - frozen);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, bend, 3_000.0, 5, wear);
    h += cut;
    // Flutes in a face, as ice falling down it leaves, and crags between.
    let faces = smoothstep(0.05, 0.4, range);
    let (flutes, fluted) = if faces > 0.0 { detail.erode(s + 48, p, dir, slope, 0.0, 330.0, 3, 0.17 * faces) } else { (0.0, slope) };
    h += flutes;
    let finest = detail.steepest(detail.steepest(length(slope), 3_000.0, 5, wear), 330.0, 3, 0.17 * faces);
    h += broken_where_steep(s + 41, p, 9.0 + 14.0 * faces, length(fluted), finest, detail);
    let slope = fluted;

    // Rafts: pieces of the old ice, that drifted, tipped and froze in. Toward
    // the edge of such country more of them are whole and closer together.
    let (mut raft, mut matrix) = (0.0, 0.0);
    if broke > 0.0 {
        let bent = add(p, [0, 1, 2].map(|i| 1_500.0 * mask(s + 30 + i, p, 7_000.0, 4)));
        let mut gone: f64 = 0.0;
        let mut tipped = 0.0;
        for (k, size) in [(0, 9_500.0), (1, 3_700.0)] {
            let one = piece(s + 33 + k, bent, size);
            let lost = smoothstep(0.10, 0.0, unit(one.hash, 1) - broke * (0.20 + 0.16 * k as f64));
            let gap = size * (0.010 + 0.060 * unit(one.hash, 2)) * broke;
            let on = smoothstep(gap, gap + 330.0, one.edge_m);
            gone = gone.max(1.0 - on * (1.0 - lost));
            let tip = [0, 1, 2].map(|i| 0.05 * (unit(one.hash, 3 + i) - 0.5));
            tipped += on * (dot(one.from, tip) + 90.0 * (unit(one.hash, 6) - 0.5)).clamp(-120.0, 120.0);
        }
        matrix = broke * gone;
        raft = broke * (1.0 - gone);
        h += raft * tipped - matrix * (RAFT_M - detail.octaves(s + 34, p, 1_300.0, 70.0, 7, 0.55, |n| 1.0 - 2.4 * n.abs().min(0.8)).max(-90.0));
    }

    // Cracks: ridges in pairs. Where they are open, a deep slot, and vents
    // along it with their frost.
    let mut stain: f64 = 0.0;
    let quiet = 1.0 - 0.85 * range;
    if crack_m < 9_000.0 {
        h += double_ridge(crack_m, 900.0 + 500.0 * fine, 260.0 * quiet, detail);
        stain = stain.max(quiet * smoothstep(7_500.0, 300.0, crack_m) * (0.62 + 0.9 * fine));
    }
    if line > 0.0 {
        h += double_ridge(line_m, 620.0 + 500.0 * fine, 170.0 * line * quiet, detail);
        stain = stain.max(quiet * line * smoothstep(3_600.0, 200.0, line_m) * (0.62 + 0.9 * fine));
    }
    // And everywhere on old plains a web of small ones.
    let web = (1.0 - faces) * (1.0 - grooved) * smoothstep(-0.25, 0.15, fine + 0.5 * broad);
    if web > 0.0 {
        for (k, apart, wide, tall) in [(0, 6_100.0, 210.0, 34.0), (1, 2_900.0, 110.0, 15.0)] {
            if detail.shown(1.6 * wide) > 0.0 {
                let n = noise_field(s + 60 + k, scale(p, 1.0 / apart));
                let x = n.map(n.v, 1.0 / apart).distance(0.35 / apart).v.abs();
                h += double_ridge(x, wide, tall * web, detail);
            } else {
                detail.omitted_m += tall * web;
            }
        }
    }
    let (mut slot, mut frost, mut vent) = (0.0, 0.0f64, 0.0f64);
    if open_m < 24_000.0 {
        h += double_ridge(open_m, 1_700.0, 300.0, detail);
        // Its walls are broken back in bays, with fallen ice below them.
        let wall_m = open_m + 420.0 * mask(s + 36, p, 2_600.0, 5) - 300.0 * fine;
        let w = detail.shown(1_500.0);
        detail.omitted_m += (1.0 - w) * 700.0;
        slot = w * (0.60 * smoothstep(900.0, 520.0, wall_m) + 0.40 * smoothstep(700.0, 100.0, wall_m));
        h -= 700.0 * slot;
        if slot > 0.0 {
            h += slot * detail.broken(s + 37, p, 170.0, 13.0, 5, 0.55);
        }
        frost = smoothstep(1.0, 0.0, open_m / 11_000.0 - 1.9 * fine - 0.9 * broad);
        scattered(s + 35, dir, r, 7_000.0, |centre, k| {
            let radius_m = 1_000.0 + 1_600.0 * unit(k, 4);
            let x = length(sub(p, scale(centre, r))) / radius_m;
            if x < 1.0 && unit(k, 3) < 0.8 {
                // Only by the crack, and there not in it.
                let on = smoothstep(5_200.0, 3_600.0, open_m) * smoothstep(900.0, 2_000.0, open_m);
                let cone = smoothstep(1.0, 0.10, x);
                h += on * radius_m * (0.24 * cone * cone - 0.13 * smoothstep(0.16, 0.05, x));
                vent = vent.max(on * cone);
            }
        });
    }

    // Small craters, and the ice's own unevenness: hummocks on old ice, long
    // low swells on the frozen seas.
    let calm = 1.0 - 0.75 * frozen;
    let (small, small_fresh) = craters(s + 11, dir, r, VALL_LAW, 900.0, 9.0, detail, |_, _| 0.16);
    h += small * (1.0 - 0.5 * matrix);
    h += calm * detail.fbm(s + 12, p, 1_300.0, 13.0, 10, 0.50) + 0.25 * detail.fbm(s + 14, p, 60.0, 1.6, 6, 0.55);
    if stones > 0.0 {
        detail.omitted_m += 60.0 * stones * (1.0 - detail.shown(100.0));
        h = lerp(h, shape.v, stones * detail.shown(100.0));
    }

    let edge = Frayed::at(s + 50, p, 5_000.0, detail);
    let steep = length(slope);
    let pale = edge.edge(smoothstep(-0.18, 0.34, broad), 0.9);
    // Frost settles on what is high and level; the sun and the sliding ice
    // keep it off the faces.
    let high = smoothstep(3_100.0, 6_600.0, shape.v + 2_200.0 * broad + 700.0 * fine) * smoothstep(1.1, 0.5, steep);
    let hollow = smoothstep(4.0, 90.0, -cut) * (1.0 - frozen);
    let sea = edge.edge(frozen, 0.5);
    let m = Cover::of(0)
        .lay(6, 0.65 * pale)
        .lay(3, grooved * (0.25 + 0.65 * lanes))
        .lay(1, 0.55 * grooved * (1.0 - lanes))
        .lay(1, 0.45 * hollow)
        .lay(6, 0.25 * raft)
        .lay(7, 0.72 * matrix)
        .lay(1, sea * lerp(0.90, 0.60, shore) * lerp(1.0, 0.62, smoothstep(-0.05, 0.35, broad)))
        .lay(5, 0.60 * stain.clamp(0.0, 1.0))
        .lay(1, 0.4 * floors * (1.0 - frozen))
        .lay(6, 0.50 * smoothstep(0.1, 0.8, range) * smoothstep(1.2, 0.6, steep))
        .lay(2, (0.80 * high).max(0.75 * fresh).max(0.4 * small_fresh))
        .lay(2, (0.66 * edge.edge(frost, 0.9)).max(0.9 * vent))
        .lay(1, 0.8 * slot)
        .weights();
    let zone = if open_m < 6_000.0 {
        5
    } else if range > 0.25 {
        2
    } else if grooved > 0.4 {
        3
    } else if frozen > 0.5 {
        1
    } else if broke > 0.5 {
        4
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
