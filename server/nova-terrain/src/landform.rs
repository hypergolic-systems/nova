//! Landforms that stand at a place: cliffs, craters and volcanoes, scattered
//! over the sphere or set down by hand.

use crate::math::{add, bent_ranges, cross, dot, floor, hash, length, mask_field, noise, noise_field, normalize, scale, smoothstep, sub, turn, unit, Detail, Field, Highest, V};

/// How far `p` is from the place in direction `centre`, m.
pub fn away_from(p: V, centre: V, radius_m: f64) -> Field {
    let away = sub(p, scale(centre, radius_m));
    let d = length(away);
    Field { v: d, g: scale(away, 1.0 / d.max(1e-9)) }
}

/// From 0 below to 1 on top of a cliff whose brink is where `d` (metres
/// from it, uphill) is zero: a wall `wall_m` across, and below it the talus
/// that fell from it, out to `talus_m`.
///
/// Its slope is the slope of the whole rise, from the foot of the talus to
/// as far behind the brink, not the wall's: gullies take their size from it
/// ([`Detail::erode`]), and one that grew from nothing to its full depth
/// within the wall would leave a row of spires on the brink.
pub fn cliff(d: Field, wall_m: f64, talus_m: f64) -> Field {
    Field { v: 0.68 * smoothstep(-wall_m, 0.0, d.v) + 0.32 * smoothstep(-talus_m, -0.4 * wall_m, d.v), g: d.step(-1.2 * talus_m, talus_m).g }
}

/// A peak ice has bitten into from three or four sides: steep hollow faces
/// that meet in sharp ridges, and a summit where those meet. `p` is on the
/// ground and `centre` its summit's direction; it ends within `radius_m`.
/// `h` is its hash, which turns it and makes its sides unlike.
///
/// Its ridges are sharp but its slope turns from one face to the next over
/// much of both: gullies follow the slope ([`Detail::erode`]), and where it
/// turns within a few metres they tear the ground. Also returns about how fast
/// that slope changes, per metre.
///
/// Its buttresses are apart, in [`Horn::ribs`]: they run down from the summit
/// and widen as they go, as no gully can that only knows the slope.
pub fn horn(p: V, centre: V, planet_m: f64, radius_m: f64, height_m: f64, h: u64) -> Horn {
    let away = away_from(p, centre, planet_m);
    let out = away * (1.0 / radius_m);
    if out.v >= 1.0 {
        return Horn { up: Field::flat(0.0), bend: 0.0, out: 1.0, lie: (1.0, 0.0), away_m: away.v, turn: 0.0 };
    }
    // Two ways across the ground, square to each other.
    let l = (centre[0] * centre[0] + centre[1] * centre[1]).sqrt().max(1e-6);
    let east = [-centre[1] / l, centre[0] / l, 0.0];
    let north = cross(centre, east);
    let d = scale(away.g, away.v / radius_m);
    let (x, y) = (dot(d, east), dot(d, north));
    let faces = if unit(h, 11) < 0.55 { 3 } else { 4 };
    let from = unit(h, 12);
    // How far out it is, by the face it is on: about the greatest of them.
    let (mut most, mut turned, mut all) = (0.0, [0.0; 3], 1e-12);
    for i in 0..faces {
        let (c, s) = turn(from + (i as f64 + 0.45 * (unit(h, 13 + i) - 0.5)) / faces as f64);
        let reach = 0.86 + 0.42 * unit(h, 17 + i);
        let v = (x * c + y * s) * reach;
        if v > 0.0 {
            let v2 = v * v;
            most += v2 * v2 * v2 * v2;
            all += v2;
            turned = add(turned, scale(add(scale(east, c), scale(north, s)), v2 * reach / radius_m));
        }
    }
    let far: f64 = most.sqrt().sqrt().sqrt();
    // A summit some tens of metres round, not a point.
    let far = Field { v: (far * far + 4e-4).sqrt(), g: scale(turned, far / (far * far + 0.01).sqrt() / all) };
    let t = ((1.25 - far.v) / 1.8).clamp(0.0, 1.0);
    let up = far.step(1.25, -0.55) * (2.0 / 1.6);
    let ends = out.step(1.0, 0.55);
    // Once round the summit it turns a whole turn, most of it from one face
    // to the next: as if all the way round, or where it does would show.
    let bend = 1.5 / (radius_m * radius_m * far.v) * 2.0 * up.v * (1.25 * 6.0 / 1.8) * t * (1.0 - t) * ends.v * height_m;
    let up = up * up;
    let flat = (x * x + y * y).sqrt() + 1e-9;
    Horn { up: up * ends * height_m, bend, out: out.v, lie: (x / flat, y / flat), away_m: away.v, turn: from }
}

/// A peak as [`horn`] makes it.
#[derive(Clone, Copy, Debug)]
pub struct Horn {
    pub up: Field,
    /// About how fast its slope changes, per metre.
    pub bend: f64,
    /// How far out it is, of its radius.
    out: f64,
    /// Which way from the summit, as a cosine and a sine.
    lie: (f64, f64),
    away_m: f64,
    turn: f64,
}
impl Horn {
    /// How far its buttresses stand out here, m, and how much more they could
    /// were this looked at more finely.
    ///
    /// Only steep faces have them. `askew` is how many turns they lie askew by,
    /// which may change over the ground as slowly as its ranges do.
    pub fn ribs(&self, askew: f64, detail: &Detail) -> (f64, f64) {
        // As tall as they are wide, so nothing at the summit; and they end in
        // the scree at its foot.
        let tall = self.away_m * smoothstep(1.0, 0.6, self.out) * smoothstep(0.25, 0.65, length(self.up.g));
        if tall <= 0.0 {
            return (0.0, 0.0);
        }
        let wide = self.away_m * std::f64::consts::TAU;
        let (large, small) = (0.060 * tall, 0.022 * tall);
        let (w, w2) = (detail.shown(wide / 22.0), detail.shown(wide / 58.0));
        let omitted = large * (1.0 - w) + small * (1.0 - w2);
        if w <= 0.0 {
            return (0.0, omitted);
        }
        // Two waves round it of unlike numbers, so that no two ribs are
        // alike: a crest wherever they come to nothing.
        let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        let z = mul(self.lie, turn(self.turn + askew));
        let z2 = mul(z, z);
        let z4 = mul(z2, z2);
        let z7 = mul(mul(z4, z2), z);
        let z11 = mul(z7, z4);
        let crest = |a: f64| 1.0 - 2.0 * (a * a + 0.004).sqrt();
        let mut h = large * w * crest(0.55 * z7.0 + 0.45 * z11.1);
        if w2 > 0.0 {
            let z18 = mul(z7, z11);
            h += small * w2 * crest(0.5 * z18.0 + 0.5 * mul(z18, z11).0);
        }
        (h, omitted)
    }
}

/// Things scattered over the sphere, at most one to a cell of `cell_m`,
/// their centres about a cell apart. Calls `f` with each one's direction
/// and hash that may reach `p` (`dir` times the radius); one may reach half
/// a cell from its centre and no farther.
pub fn scattered(seed: u64, dir: V, radius_m: f64, cell_m: f64, mut f: impl FnMut(V, u64)) {
    let shell = radius_m / cell_m;
    let p = scale(dir, shell);
    let base = p.map(|v| floor(v) as f64);
    // A centre is moved up to half a cell onto the sphere, and reaches half
    // a cell across it: so it began within this of `p`, squared. The last of
    // it is the planet's curve, which matters where cells are large.
    let reach2 = 0.5 + 0.125 / shell + 1e-6;
    // Along each axis, for the cell before, `p`'s own, and the one after:
    // how far `p` is from it, and how far up its middle is.
    let gap: [[f64; 3]; 3] = std::array::from_fn(|k| {
        let t = p[k] - base[k];
        [t * t, 0.0, (1.0 - t) * (1.0 - t)]
    });
    let up: [[f64; 3]; 3] = std::array::from_fn(|k| [-0.5, 0.5, 1.5].map(|m| (base[k] + m - p[k]) * dir[k]));
    // A cell is out of the shell if it is wholly above or below it. The
    // sphere falls away from the plane this is judged by.
    let thick = 0.5 + 0.5 * (dir[0].abs() + dir[1].abs() + dir[2].abs()) + 1.6 / shell + 1e-9;
    let (near, far) = ((shell - 0.5).max(0.0), shell + 0.5);
    let (near2, far2) = (near * near, far * far);
    for z in 0..3 {
        for y in 0..3 {
            let (g, u) = (gap[1][y] + gap[2][z], up[1][y] + up[2][z]);
            if g > reach2 {
                continue;
            }
            for x in 0..3 {
                if (g + gap[0][x] > reach2) | ((u + up[0][x]).abs() > thick) {
                    continue;
                }
                let c = [base[0] + x as f64 - 1.0, base[1] + y as f64 - 1.0, base[2] + z as f64 - 1.0];
                let h = hash(seed, c[0] as i64, c[1] as i64, c[2] as i64);
                let at: V = std::array::from_fn(|i| c[i] + (h >> (21 * i) & 0x1f_ffff) as f64 / 2_097_152.0);
                let off = sub(at, p);
                if dot(off, off) > reach2 {
                    continue;
                }
                // One shell a cell thick, so one to about each cell's area.
                let d2 = dot(at, at);
                if d2 > near2 && d2 < far2 {
                    f(scale(at, 1.0 / d2.sqrt()), h);
                }
            }
        }
    }
}

/// A block of rock `radius_m` across from its middle, 0 to 1, with flat faces:
/// `off` is how far a place is from its middle.
pub fn block(off: V, radius_m: f64, k: u64) -> f64 {
    let q = scale(off, 1.0 / radius_m);
    let mut x = 0.72 * length(q);
    for i in 0..6 {
        let n = [unit(k, 20 + 3 * i) - 0.5, unit(k, 21 + 3 * i) - 0.5, unit(k, 22 + 3 * i) - 0.5];
        x = x.max(dot(q, n) / length(n).max(0.05) * (1.0 + 0.35 * unit(k, 40 + i)));
    }
    let lean = 1.0 + 0.45 * dot(q, [unit(k, 50) - 0.5, unit(k, 51) - 0.5, unit(k, 52) - 0.5]);
    smoothstep(1.0, 0.62, x) * lean
}

/// Boulders of every size up to `largest_m` across, `much` (0 to 1) of all
/// there is room for: how high they stand, and how much of the ground they are.
pub fn boulders(seed: u64, dir: V, r: f64, largest_m: f64, sizes: u32, much: f64, detail: &mut Detail) -> (f64, f64) {
    let p = scale(dir, r);
    let (mut up, mut rock, mut wide) = (0.0f64, 0.0f64, largest_m);
    for i in 0..sizes as u64 {
        let w = detail.shown(0.6 * wide);
        // The tallest there can be of this size.
        let most = 0.5 * wide * 0.85 * 1.4;
        detail.omitted_m += most * smoothstep(0.0, 0.05, much) * (1.0 - w);
        if w > 0.0 && much > 0.0 {
            let mut here = 0.0f64;
            scattered(seed + i, dir, r, 2.6 * wide, |centre, k| {
                // Fewer, not smaller, where there are few: but none cut off.
                let share = much - 0.9 * unit(k, 3);
                if share <= 0.0 {
                    return;
                }
                let radius_m = 0.5 * wide * (0.45 + 0.55 * unit(k, 4)) * smoothstep(0.0, 0.08, share);
                let off = sub(p, scale(centre, r));
                if dot(off, off) < 1.95 * radius_m * radius_m {
                    here = here.max(block(off, radius_m, k) * radius_m * (0.45 + 0.40 * unit(k, 5)));
                }
            });
            up += w * here;
            rock = rock.max(w * smoothstep(0.02, 0.10, here / wide));
        }
        wide *= 0.5;
    }
    (up, rock)
}

/// One piece of a surface broken into pieces ([`piece`]).
pub struct Piece {
    /// Metres to its nearest edge.
    pub edge_m: f64,
    pub hash: u64,
    /// From its middle to the place, m.
    pub from: V,
}
/// The piece `p` lies on, of a surface broken into pieces about `size_m`
/// across: that of the nearest of the middles, of which every cell that wide
/// has one. In cells, a middle is at `middle` of the cell's number and a lot
/// from 0 to 1 along each axis, and inside its cell. Edges are straight; for
/// others bend `p` first. What stands on a piece must come to nothing at its
/// edge.
///
/// The nearest may be two cells away, as may the one across the nearest edge:
/// one place in eight thousand where middles lie anywhere in their cells, next
/// to none where they keep an eighth of it from its sides. Whoever looks only
/// in the 27 cells about a place has a step in the ground where such a one
/// comes in: a cliff on calm ground.
pub fn piece(seed: u64, p: V, size_m: f64, middle: impl Fn(f64, f64) -> f64) -> Piece {
    let q = scale(p, 1.0 / size_m);
    let base = q.map(floor);
    // From a cell's middle to `q`, its square, and the cell's hash.
    let of = |c: [i64; 3]| {
        let h = hash(seed, base[0] + c[0], base[1] + c[1], base[2] + c[2]);
        let off: V = std::array::from_fn(|i| q[i] - middle((base[i] + c[i]) as f64, (h >> (21 * i) & 0x1f_ffff) as f64 / 2_097_152.0));
        (off, dot(off, off), h)
    };
    // The square of how far away the nearest corner of a cell is, by axis, for
    // the cells from two before to two after.
    let gap: [[f64; 5]; 3] = std::array::from_fn(|i| {
        let t = q[i] - base[i] as f64;
        [t + 1.0, t, 0.0, 1.0 - t, 2.0 - t].map(|d| d * d)
    });
    // The cells beyond the 27 that come within a distance.
    let beyond = |within: f64, f: &mut dyn FnMut([i64; 3])| {
        for z in -2..=2i64 {
            for y in -2..=2i64 {
                let side = gap[1][(y + 2) as usize] + gap[2][(z + 2) as usize];
                if side >= within * within {
                    continue;
                }
                for x in -2..=2i64 {
                    if x.abs().max(y.abs()).max(z.abs()) == 2 && side + gap[0][(x + 2) as usize] < within * within {
                        f([x, y, z]);
                    }
                }
            }
        }
    };
    let near: [_; 27] = std::array::from_fn(|k| of([(k % 3) as i64 - 1, (k / 3 % 3) as i64 - 1, (k / 9) as i64 - 1]));
    let mut mine = near[0];
    for one in &near[1..] {
        if one.1 < mine.1 {
            mine = *one;
        }
    }
    beyond(mine.1.sqrt(), &mut |c| {
        let one = of(c);
        if one.1 < mine.1 {
            mine = one;
        }
    });
    let (from, least, h) = mine;
    // From the plane half way between two middles.
    let edge_to = |one: &(V, f64, u64)| if one.0 == from { f64::MAX } else { (one.1 - least) * 0.5 / length(sub(from, one.0)) };
    let mut edge = near.iter().map(edge_to).fold(f64::MAX, f64::min);
    // No plane to a middle `d` away is nearer than half of `d` less `least`'s.
    beyond(least.sqrt() + 2.0 * edge, &mut |c| edge = edge.min(edge_to(&of(c))));
    Piece { edge_m: edge * size_m, hash: h, from: scale(from, size_m) }
}

/// How one crater differs from the next, and one side of it from another:
/// each from −1 to 1.
#[derive(Clone, Copy, Default)]
struct Slump {
    steps: f64,
    floor: f64,
}

/// A crater's height at `x` radii from its middle, before its age: a bowl
/// with a raised rim and a blanket thrown out to 2.5 radii. It is level in
/// the middle, and the same to either side of it (`x` below 0): a slope that
/// is not nothing there would point every way at once.
fn crater_profile(x: f64, depth_m: f64, rim_m: f64, complex: f64, slump: Slump) -> f64 {
    let x = x.abs();
    if x >= 2.5 {
        return 0.0;
    }
    if x >= 1.0 {
        return rim_m * ((1.0 / (x * x * x) - 0.064) / 0.936) * smoothstep(2.5, 1.6, x);
    }
    let bowl = -depth_m + (depth_m + rim_m) * x * x;
    if complex <= 0.0 {
        return bowl;
    }
    // A large crater falls in on itself: a flat floor, a wall that slumped
    // in benches, no two sides alike, and peaks in the middle.
    let wall = ((x - (0.60 + 0.10 * slump.steps)) / (0.40 - 0.10 * slump.steps)).clamp(0.0, 1.0);
    let wall = wall * wall * (1.6 - 0.6 * wall);
    let bench = (0.030 + 0.030 * slump.floor) * libm::sin(wall * 15.0 + 5.0 * slump.steps);
    let steps = wall + bench * (1.0 - wall) * smoothstep(0.0, 0.2, wall) * 2.5;
    let peak = 0.42 * depth_m * smoothstep(0.24 - 0.09 * slump.floor, 0.0, x) * (1.0 + 0.5 * slump.steps);
    let flat = -depth_m + (depth_m + rim_m) * steps + peak;
    bowl + (flat - bowl) * complex
}

/// How a planet's craters change with size.
#[derive(Clone, Copy, Debug)]
pub struct CraterLaw {
    /// The diameter craters begin to fall in on themselves at, m.
    pub complex_m: f64,
    /// The most any crater is worn down by, 0 to 1.
    pub wear: f64,
}

impl CraterLaw {
    /// Depth from rim to floor of a new crater, m.
    pub fn depth(&self, diameter_m: f64) -> f64 {
        let simple = 0.2 * diameter_m;
        if diameter_m <= self.complex_m {
            simple
        } else {
            0.2 * self.complex_m * libm::pow(diameter_m / self.complex_m, 0.3)
        }
    }
    /// The height a crater of radius `radius_m` adds `distance_m` from its
    /// middle; `age` from 0 (new) to 1.
    pub fn height(&self, distance_m: f64, radius_m: f64, age: f64) -> f64 {
        self.profile(radius_m, age)(distance_m / radius_m, Slump::default())
    }
    /// The height of a crater by radii from its middle. What is the same all
    /// over it is worked out once.
    fn profile(&self, radius_m: f64, age: f64) -> impl Fn(f64, Slump) -> f64 {
        let d = 2.0 * radius_m;
        let depth = self.depth(d);
        let complex = smoothstep(self.complex_m, 1.6 * self.complex_m, d);
        let kept = 1.0 - self.wear * age;
        move |x, slump| crater_profile(x, depth * 0.8 * kept, depth * 0.2 * kept * kept, complex, slump)
    }
    /// One crater at `p`: its height and slope, and how many radii out `p`
    /// is, with its own ragged outline. `h` is the crater's hash.
    pub fn at(&self, p: V, centre: V, planet_m: f64, radius_m: f64, age: f64, h: u64) -> (Field, f64) {
        let away = away_from(p, centre, planet_m);
        // Not quite round; slumps bite into the wall of a large one.
        let mut lobes = 1.0 + 0.07 * noise(h, scale(away.g, 1.6));
        let q = scale(p, 1.0 / radius_m);
        if radius_m > 350.0 {
            lobes += 0.07 * noise(h + 1, scale(q, 3.1)) + 0.03 * noise(h + 2, scale(q, 8.3));
        }
        let out = away.v / radius_m;
        // However ragged, its blanket ends within the 2.5 radii it is looked
        // for in.
        let ends = smoothstep(2.0, 2.5, out);
        let x = out * lobes + (2.5 - out * lobes) * ends;
        // Over some way, so that the slope turns over at the rim no faster
        // than gullies can follow: else they tear it into teeth.
        const TURN: f64 = 0.12;
        // Only what is inside the rim has slumped.
        let slumped = 2.0 * radius_m > self.complex_m && x - TURN < 1.0;
        let slump = if slumped { Slump { steps: noise(h + 3, scale(q, 2.3)), floor: noise(h + 4, scale(q, 4.7)) } } else { Slump::default() };
        let profile = self.profile(radius_m, age);
        let v = profile(x, slump);
        // Small ones start no gullies.
        if radius_m < 350.0 {
            return (Field::flat(v), x);
        }
        let rise = (profile(x + TURN, slump) - profile(x - TURN, slump)) / (2.0 * TURN) * lobes * (1.0 - ends) / radius_m;
        (Field { v, g: scale(away.g, rise) }, x)
    }
}

/// A scattering of craters of every size from `largest_m` across down to
/// `smallest_m`, each size half the last and four times as many.
#[derive(Clone, Copy, Debug)]
pub struct Craters {
    pub seed: u64,
    pub law: CraterLaw,
    pub largest_m: f64,
    pub smallest_m: f64,
    /// The least and the most of its craters any place keeps: whether one is
    /// kept is only looked up where these leave it open.
    pub kept: (f64, f64),
}

/// One crater of a scattering.
#[derive(Clone, Copy, Debug)]
pub struct Crater {
    pub centre: V,
    pub radius_m: f64,
    pub hash: u64,
    /// The width of its size class, m.
    pub class_m: f64,
}
impl Crater {
    /// From 0 (new) to 1.
    pub fn age(&self) -> f64 {
        unit(self.hash, 7)
    }
}

impl Craters {
    /// Each crater whose blanket reaches `dir`, for the size classes
    /// `shown` says to look at. `kept` is the share, 0 to 1, of craters that
    /// the ground at a place has kept.
    pub fn reaching(&self, dir: V, radius_m: f64, mut shown: impl FnMut(f64) -> bool, kept: impl Fn(V, f64) -> f64, mut f: impl FnMut(Crater)) {
        let p = scale(dir, radius_m);
        let (mut d, mut class) = (self.largest_m, 0u64);
        while d >= self.smallest_m {
            if shown(d) {
                // Reaches 2.5 radii: within half a cell.
                scattered(self.seed.wrapping_add(class * 6151), dir, radius_m, 2.6 * d, |centre, h| {
                    let r = 0.5 * d * (0.5 + 0.5 * unit(h, 5));
                    let away = sub(p, scale(centre, radius_m));
                    let lot = unit(h, 6);
                    if dot(away, away) < 6.25 * r * r && lot <= self.kept.1 && (lot <= self.kept.0 || lot <= kept(centre, d)) {
                        f(Crater { centre, radius_m: r, hash: h, class_m: d });
                    }
                });
            }
            d *= 0.5;
            class += 1;
        }
    }
    /// Their height with its slope, how much of the place is new ejecta, and
    /// how much is a crater's floor. The slope is in full from craters whose size class is wholly
    /// shown, and leaves out those under 700 m across.
    pub fn at(&self, dir: V, radius_m: f64, detail: &mut Detail, kept: impl Fn(V, f64) -> f64) -> (Field, f64, f64) {
        let p = scale(dir, radius_m);
        let (mut height, mut fresh, mut floor) = (Field::flat(0.0), 0.0f64, 0.0f64);
        let look = *detail;
        let mut omitted = 0.0;
        self.reaching(
            dir,
            radius_m,
            |d| {
                let w = look.shown(d);
                omitted += (1.0 - w) * 3.0 * self.law.depth(d);
                w > 0.0
            },
            kept,
            |c| {
                let w = look.shown(c.class_m);
                let age = c.age();
                let (h, x) = self.law.at(p, c.centre, radius_m, c.radius_m, age, c.hash);
                height = height + h * w;
                // Some hold more dust than others.
                floor = floor.max(smoothstep(0.80, 0.55, x) * unit(c.hash, 8) * w);
                if age < 0.12 {
                    fresh = fresh.max((1.0 - age / 0.12) * smoothstep(2.4, 0.8, x) * w);
                }
            },
        );
        detail.omitted_m += omitted;
        (height, fresh, floor)
    }
}

/// [`Craters::at`], for the height alone.
#[allow(clippy::too_many_arguments)]
pub fn craters(seed: u64, dir: V, radius_m: f64, law: CraterLaw, largest_m: f64, smallest_m: f64, detail: &mut Detail, kept: impl Fn(V, f64) -> f64) -> (f64, f64) {
    let (h, fresh, _) = Craters { seed, law, largest_m, smallest_m, kept: (0.0, 1.0) }.at(dir, radius_m, detail, kept);
    (h.v, fresh)
}

/// A volcano set down at a place.
#[derive(Clone, Copy, Debug)]
pub struct Volcano {
    pub centre: V,
    pub radius_m: f64,
    pub height_m: f64,
    pub caldera_m: f64,
    pub caldera_depth_m: f64,
    /// How hollow its flanks are: 1 is a cone, 2 steepens to the top; below
    /// 1 is a shield.
    pub hollow: f64,
    pub seed: u64,
}

impl Volcano {
    /// Its height above the ground it stands on, and how much of the place
    /// is its rock, 0 to 1. Gullies are for the recipe to cut
    /// ([`Detail::erode`]).
    pub fn field(&self, dir: V, planet_m: f64) -> (Field, f64) {
        let p = scale(dir, planet_m);
        let away = away_from(p, self.centre, planet_m);
        if away.v >= self.radius_m * 1.15 || dot(dir, self.centre) <= 0.0 {
            return (Field::flat(0.0), 0.0);
        }
        // Flanks built up more on one side than another, and a rim with
        // notches in it.
        let bent = noise_field(self.seed, scale(p, 1.7 / self.radius_m));
        let d = away * (bent.map(bent.v * 0.11, 0.11 * 1.7 / self.radius_m) + 1.0);
        if d.v >= self.radius_m {
            return (Field::flat(0.0), 0.0);
        }
        let notch = noise_field(self.seed + 1, scale(p, 2.1 / self.caldera_m));
        let rim = d + notch.map(notch.v * 0.16 * self.caldera_m, 0.16 * 2.1);
        let x = d.over(Field::flat(self.caldera_m), 0.3 * self.caldera_m) * (1.0 / self.radius_m);
        let left = 1.0 - x.v;
        let flank = x.map(self.height_m * libm::pow(left, self.hollow), -self.height_m * self.hollow * libm::pow(left, self.hollow - 1.0));
        let h = flank * x.step(1.0, 0.75);
        (h + rim.step(self.caldera_m, 0.78 * self.caldera_m) * -self.caldera_depth_m, smoothstep(1.0, 0.75, x.v))
    }
    /// [`Volcano::field`], for the height alone.
    pub fn at(&self, dir: V, planet_m: f64) -> (f64, f64) {
        let (h, rock) = self.field(dir, planet_m);
        (h.v, rock)
    }
}


/// Peaks side by side: about the highest of them, whose slope goes over from
/// one's to the next's as [`horn`]'s does from face to face.
#[derive(Clone, Copy, Default)]
pub struct Peaks {
    most: f64,
    turned: V,
    all: f64,
    leans: V,
    steep2: f64,
    bend: f64,
    ribs: f64,
    omitted: f64,
}
impl Peaks {
    pub fn add(&mut self, peak: Horn, askew: f64, detail: &Detail) {
        let (h, bend) = (peak.up, peak.bend);
        let v2 = h.v * h.v;
        let v8 = v2 * v2 * v2 * v2;
        if v8 <= 0.0 {
            return;
        }
        let (ribs, omitted) = peak.ribs(askew, detail);
        self.ribs += v8 * ribs;
        self.omitted += v8 * omitted;
        self.most += v8;
        self.turned = add(self.turned, scale(h.g, h.v));
        self.all += h.v;
        self.leans = add(self.leans, h.g);
        self.steep2 += dot(h.g, h.g);
        self.bend += bend * h.v;
    }
    /// The buttresses of whichever peak is here, m, and how much more they
    /// could be ([`Horn::ribs`]).
    pub fn ribs(&self) -> (f64, f64) {
        let k = 1.0 / (self.most + 1e-9);
        (k * self.ribs, k * self.omitted)
    }
    /// Their height and slope, and about how fast that changes.
    pub fn get(self) -> (Field, f64) {
        let all = 1.0 / (self.all + 1.0);
        let g = scale(self.turned, all);
        (Field { v: self.most.sqrt().sqrt().sqrt(), g }, all * (self.bend + (self.steep2 - dot(g, self.leans)).max(0.0)))
    }
}

/// Land raised out of the sea for something that stands there: hills with a
/// shore round them, and level ground where the buildings are.
///
/// Stock sets its other sites' buildings on whatever ground is at their
/// middle, so the ground must have, round it, the shape the buildings were
/// made for.
#[derive(Clone, Debug)]
pub struct Island {
    /// The middle of the buildings.
    pub site: V,
    /// It changes nothing farther than this from the site, m.
    pub reach_m: f64,
    pub hills: Vec<Hill>,
    /// How far its shore wanders, m.
    pub ragged_m: f64,
    /// How high the ground at the site is, m.
    pub height_m: f64,
    /// Half as long and as wide as the ground that is wholly level (or as the
    /// stands make it), east and north, about a place that far from the site;
    /// and how far beyond it the island's own ground is reached again.
    pub yard: [f64; 4],
    pub yard_fades_m: f64,
    /// How much of the woods is cleared off the yard, 0 to 1.
    pub cleared: f64,
    /// Buildings with a level place of their own: metres east and north of the
    /// site, how wide it is, and how much higher than the site.
    pub stands: Vec<[f64; 4]>,
    pub seed: u64,
}
/// One hill of an island, and the land about it: where it is from the site,
/// half as long and as wide as its shore, the way it is long in (the sine and
/// cosine of its bearing), and how high it is.
#[derive(Clone, Copy, Debug)]
pub struct Hill {
    pub east_m: f64,
    pub north_m: f64,
    pub long_m: f64,
    pub wide_m: f64,
    pub way: (f64, f64),
    pub height_m: f64,
}
/// What an [`Island`] makes of the ground at a place.
#[derive(Clone, Copy, Debug)]
pub struct Raised {
    pub up: Field,
    /// How much of the ground here is the island's, 0 to 1.
    pub isle: f64,
    /// How much of it is the buildings', and the height they need.
    pub yard: f64,
    pub level_m: f64,
    /// About how fast the slope changes, per metre ([`Detail::erode`]).
    pub bend: f64,
}
impl Island {
    /// The ground at `p` (`dir` times the radius), which was `ground` high
    /// before; nothing where the island does not reach.
    #[inline(always)]
    pub fn raise(&self, p: V, dir: V, radius_m: f64, ground: Field) -> Option<Raised> {
        let reach = self.reach_m / radius_m;
        if dot(dir, self.site) <= 1.0 - 0.5 * reach * reach {
            return None;
        }
        self.raised(p, radius_m, ground)
    }
    #[inline(never)]
    fn raised(&self, p: V, radius_m: f64, ground: Field) -> Option<Raised> {
        let near = away_from(p, self.site, radius_m).step(self.reach_m, 0.85 * self.reach_m);
        let east = normalize([-self.site[1], self.site[0], 0.0]);
        let north = cross(self.site, east);
        let along = |way: V, from: f64| Field { v: dot(p, way) - from, g: way };
        // How far inland of its shore this is, and its hills.
        let (mut inland, mut hills, mut bend) = (Field::flat(-1e5), Highest::default(), 0.0);
        for hill in &self.hills {
            let (x, y) = (along(east, hill.east_m), along(north, hill.north_m));
            let (s, c) = hill.way;
            let (u, v) = ((x * s + y * c) * (1.0 / hill.long_m), (x * c + y * -s) * (1.0 / hill.wide_m));
            let out = u * u + v * v;
            // Round on top, not a point.
            let far = (out.v + 0.01).sqrt();
            let far = out.map(far, 0.5 / far);
            inland = inland.over((far * -1.0 + 1.0) * hill.wide_m, 250.0);
            let up = far.step(1.0, 0.1);
            hills.add(up * hill.height_m);
            bend += up.v * hill.height_m * 6.0 / (hill.wide_m * hill.wide_m);
        }
        // A beach, and a shelf before it that falls away into deep water: most
        // of the reach is that water, where nothing more need be asked.
        let shelf = |inland: Field| inland.step(-6_000.0, 1_500.0) * 430.0 + -385.2;
        if inland.v < -2.0 * self.ragged_m && shelf(inland + 2.0 * self.ragged_m).v <= ground.v {
            return None;
        }
        // Its shore is ragged, but not the feet of its hills.
        let foot = inland.step(0.0, 900.0);
        let inland = inland + mask_field(self.seed, p, 1_900.0, 6, 0.64) * (2.0 * self.ragged_m);
        let hills = hills.get();
        let (spurs, spurs_bend) = bent_ranges(self.seed + 10, p, 2_900.0, 3);
        let top = shelf(inland) + hills * (spurs * 0.75 + 0.62) * foot;
        let isle = (top - ground).step(0.0, 60.0) * near;
        let up = ground.towards(top, isle);
        // The buildings' own ground.
        let (x, y) = (along(east, self.yard[0]), along(north, self.yard[1]));
        let beyond = |x: Field, half: f64| if x.v.abs() > half { x.abs() + -half } else { Field::flat(0.0) };
        let (x, y) = (beyond(x, self.yard[2]), beyond(y, self.yard[3]));
        let off2 = x * x + y * y;
        let off = off2.v.sqrt();
        let yard = off2.map(off, 0.5 / off.max(1e-3)).step(self.yard_fades_m, 0.0);
        let level = if yard.v > 0.0 { self.level(along(east, 0.0), along(north, 0.0)) } else { Field::flat(self.height_m) };
        // Gullies as wide as the island is have no place on it: as if its
        // slope always turned about within one.
        const TURNS: f64 = 1.0e-3;
        Some(Raised { up: up.towards(level, yard), isle: isle.v, yard: yard.v, level_m: level.v, bend: isle.v * (TURNS + bend * (0.62 + 0.75 * spurs.v) + spurs_bend * 0.75 * hills.v) })
    }
    /// The height the buildings need: each stand's own on it, and between them
    /// the nearer's the more.
    fn level(&self, x: Field, y: Field) -> Field {
        let (mut sum, mut all) = (Field::flat(0.0), Field::flat(0.0));
        for [east, north, wide, up] in &self.stands {
            let (x, y) = ((x + -east) * (1.0 / wide), (y + -north) * (1.0 / wide));
            let d2 = x * x + y * y + 0.05;
            let w = 1.0 / (d2.v * d2.v);
            let w = d2.map(w, -2.0 * w / d2.v);
            (sum, all) = (sum + w * *up, all + w);
        }
        if all.v <= 0.0 {
            return Field::flat(self.height_m);
        }
        sum * all.map(1.0 / all.v, -1.0 / (all.v * all.v)) + self.height_m
    }
}
