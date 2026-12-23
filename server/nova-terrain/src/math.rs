//! Noise and the small functions recipes are written with.

pub type V = [f64; 3];

pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn length(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn normalize(a: V) -> V {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
/// 0 below `a`, 1 above `b`, smooth between. `a` may exceed `b`.
pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// The direction at a latitude and longitude, degrees.
pub fn direction(lat_deg: f64, lon_deg: f64) -> V {
    let (la, lo) = (lat_deg.to_radians(), lon_deg.to_radians());
    [libm::cos(la) * libm::cos(lo), libm::cos(la) * libm::sin(lo), libm::sin(la)]
}

/// A hash of a lattice point: every bit depends on every input.
pub fn hash(seed: u64, x: i64, y: i64, z: i64) -> u64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    for v in [x, y, z] {
        h = (h ^ v as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 29;
    }
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 32)
}
/// The `i`th number in [0, 1) that `h` stands for.
pub fn unit(h: u64, i: u64) -> f64 {
    (hash(h, i as i64, 0, 0) >> 11) as f64 / (1u64 << 53) as f64
}

/// The middles of a cube's twelve edges, four of them twice.
const GRADIENTS: [V; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, -1.0, -1.0],
];
const STEP: [u64; 3] = [0x9e37_79b9_7f4a_7c15, 0xc2b2_ae3d_27d4_eb4f, 0x1656_67b1_9e37_79f9];

/// A lattice cell: where in it a point is, and a hash for each corner, the
/// corner's x in the index's first bit, y in the second, z in the third.
struct Cell {
    f: V,
    corners: [u64; 8],
}
/// The whole number at or below `x`, without a call to the C library.
#[inline(always)]
pub(crate) fn floor(x: f64) -> i64 {
    let i = x as i64;
    i - (x < i as f64) as i64
}
#[inline(always)]
fn cell(seed: u64, p: V) -> Cell {
    let i = [floor(p[0]), floor(p[1]), floor(p[2])];
    let mut base = seed.wrapping_mul(0xd6e8_feb8_6659_fd93);
    for k in 0..3 {
        base = base.wrapping_add((i[k] as u64).wrapping_mul(STEP[k]));
    }
    // Neighbours are a step apart before the mixing: one hash's work each.
    let corners = std::array::from_fn(|c| {
        let mut h = base;
        for (k, step) in STEP.iter().enumerate() {
            h = h.wrapping_add(step & 0u64.wrapping_sub((c as u64 >> k) & 1));
        }
        h = (h ^ (h >> 32)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        (h ^ (h >> 29)).wrapping_mul(0x94d0_49bb_1331_11eb)
    });
    Cell { f: [p[0] - i[0] as f64, p[1] - i[1] as f64, p[2] - i[2] as f64], corners }
}
#[inline(always)]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
const NOISE_SCALE: f64 = 0.96;

/// Gradient noise: smooth, zero on the lattice, features about one unit
/// across, from −1 to 1.
pub fn noise(seed: u64, p: V) -> f64 {
    let Cell { f, corners } = cell(seed, p);
    let n: [f64; 8] = std::array::from_fn(|c| {
        let g = &GRADIENTS[(corners[c] >> 60) as usize];
        g[0] * (f[0] - (c & 1) as f64) + g[1] * (f[1] - (c >> 1 & 1) as f64) + g[2] * (f[2] - (c >> 2) as f64)
    });
    let (u, v, w) = (fade(f[0]), fade(f[1]), fade(f[2]));
    let plane = |z: usize| lerp(lerp(n[z], n[z + 1], u), lerp(n[z + 2], n[z + 3], u), v);
    (lerp(plane(0), plane(4), w) * NOISE_SCALE).clamp(-1.0, 1.0)
}

/// The same noise, and which way and how fast it rises.
pub fn noise_field(seed: u64, p: V) -> Field {
    let Cell { f, corners } = cell(seed, p);
    let g: [&V; 8] = std::array::from_fn(|c| &GRADIENTS[(corners[c] >> 60) as usize]);
    let n: [f64; 8] = std::array::from_fn(|c| g[c][0] * (f[0] - (c & 1) as f64) + g[c][1] * (f[1] - (c >> 1 & 1) as f64) + g[c][2] * (f[2] - (c >> 2) as f64));
    let u = f.map(fade);
    let du = f.map(|t| 30.0 * t * t * (t * (t - 2.0) + 1.0));
    let blend = |x: &dyn Fn(usize) -> f64| {
        let plane = |z: usize| lerp(lerp(x(z), x(z + 1), u[0]), lerp(x(z + 2), x(z + 3), u[0]), u[1]);
        lerp(plane(0), plane(4), u[2])
    };
    // Along each axis, how the blend itself turns from one side to the other.
    let across = [
        lerp(lerp(n[1] - n[0], n[3] - n[2], u[1]), lerp(n[5] - n[4], n[7] - n[6], u[1]), u[2]),
        lerp(lerp(n[2] - n[0], n[3] - n[1], u[0]), lerp(n[6] - n[4], n[7] - n[5], u[0]), u[2]),
        lerp(lerp(n[4] - n[0], n[5] - n[1], u[0]), lerp(n[6] - n[2], n[7] - n[3], u[0]), u[1]),
    ];
    Field { v: (blend(&|c| n[c]) * NOISE_SCALE).clamp(-1.0, 1.0), g: std::array::from_fn(|k| NOISE_SCALE * (blend(&|c| g[c][k]) + du[k] * across[k])) }
}

/// The cosine and sine of `t` whole turns, to better than one part in a
/// million.
#[inline(always)]
pub fn turn(t: f64) -> (f64, f64) {
    // Of half the angle, at most a quarter turn, then doubled.
    let x = (t - floor(t + 0.5) as f64) * std::f64::consts::PI;
    let y = x * x;
    let s = x * (1.0 - y * (1.0 / 6.0 - y * (1.0 / 120.0 - y * (1.0 / 5040.0 - y * (1.0 / 362_880.0 - y / 39_916_800.0)))));
    let c = 1.0 - y * (0.5 - y * (1.0 / 24.0 - y * (1.0 / 720.0 - y * (1.0 / 40_320.0 - y * (1.0 / 3_628_800.0 - y / 479_001_600.0)))));
    (1.0 - 2.0 * s * s, 2.0 * s * c)
}
pub fn sin_turns(t: f64) -> f64 {
    turn(t).1
}

/// A value over space with its gradient: what it is, and which way and how
/// fast it grows, per metre. Landforms are written with these, so that the
/// ground knows its own slope: a cliff can stand at a true distance from a
/// line, and gullies run downhill.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub v: f64,
    pub g: V,
}
impl Field {
    pub const fn flat(v: f64) -> Field {
        Field { v, g: [0.0; 3] }
    }
    /// A function of it: its value, and its derivative there.
    #[inline(always)]
    pub fn map(self, v: f64, slope: f64) -> Field {
        Field { v, g: scale(self.g, slope) }
    }
    pub fn abs(self) -> Field {
        if self.v < 0.0 { self * -1.0 } else { self }
    }
    /// [`Field::abs`] with its crease rounded, about `round` to either side.
    pub fn rounded(self, round: f64) -> Field {
        let v = (self.v * self.v + round * round).sqrt();
        self.map(v, self.v / v)
    }
    /// The greater. Its gradient leaps where they cross, so not for ground
    /// gullies are cut in ([`Detail::erode`]): [`Field::over`] is.
    pub fn max(self, o: Field) -> Field {
        if self.v >= o.v { self } else { o }
    }
    pub fn min(self, o: Field) -> Field {
        if self.v <= o.v { self } else { o }
    }
    /// The greater, with the crease filled where they are within `round` of
    /// each other, by a quarter of that at most.
    pub fn over(self, o: Field, round: f64) -> Field {
        let t = (0.5 + 0.5 * (self.v - o.v) / round).clamp(0.0, 1.0);
        Field { v: lerp(o.v, self.v, t) + round * t * (1.0 - t), g: add(o.g, scale(sub(self.g, o.g), t)) }
    }
    /// The less, with the crease rounded off likewise.
    pub fn under(self, o: Field, round: f64) -> Field {
        (self * -1.0).over(o * -1.0, round) * -1.0
    }
    /// [`smoothstep`] of it.
    pub fn step(self, a: f64, b: f64) -> Field {
        let t = ((self.v - a) / (b - a)).clamp(0.0, 1.0);
        self.map(t * t * (3.0 - 2.0 * t), 6.0 * t * (1.0 - t) / (b - a))
    }
    pub fn towards(self, o: Field, t: Field) -> Field {
        self + (o - self) * t
    }
    /// About how far from where it is zero, m, signed as it is. Where it
    /// hardly changes (less than `least` a metre) that means little, and it
    /// is held down.
    pub fn distance(self, least: f64) -> Field {
        let k = 1.0 / (dot(self.g, self.g) + least * least).sqrt();
        self.map(self.v * k, k)
    }
}
/// About the highest of any number of heights, none of them below 0, with no
/// crease where they meet. The order does not matter, nor does adding a 0,
/// so things scattered about can come and go where they are nothing.
#[derive(Clone, Copy, Debug)]
pub struct Highest(Field);
impl Default for Highest {
    fn default() -> Highest {
        Highest(Field::flat(0.0))
    }
}
impl Highest {
    /// The eighth root of the sum of eighth powers.
    pub fn add(&mut self, h: Field) {
        let v2 = h.v * h.v;
        let v7 = v2 * v2 * v2 * h.v;
        self.0 = self.0 + h.map(v7 * h.v, 8.0 * v7);
    }
    pub fn get(self) -> Field {
        if self.0.v < 1e-100 {
            return Field::flat(0.0);
        }
        let v = self.0.v.sqrt().sqrt().sqrt();
        self.0.map(v, v / (8.0 * self.0.v))
    }
}
impl std::ops::Add for Field {
    type Output = Field;
    #[inline(always)]
    fn add(self, o: Field) -> Field {
        Field { v: self.v + o.v, g: add(self.g, o.g) }
    }
}
impl std::ops::Sub for Field {
    type Output = Field;
    #[inline(always)]
    fn sub(self, o: Field) -> Field {
        Field { v: self.v - o.v, g: sub(self.g, o.g) }
    }
}
impl std::ops::Mul for Field {
    type Output = Field;
    #[inline(always)]
    fn mul(self, o: Field) -> Field {
        Field { v: self.v * o.v, g: add(scale(self.g, o.v), scale(o.g, self.v)) }
    }
}
impl std::ops::Mul<f64> for Field {
    type Output = Field;
    #[inline(always)]
    fn mul(self, k: f64) -> Field {
        Field { v: self.v * k, g: scale(self.g, k) }
    }
}
impl std::ops::Add<f64> for Field {
    type Output = Field;
    #[inline(always)]
    fn add(self, k: f64) -> Field {
        Field { v: self.v + k, g: self.g }
    }
}

/// How finely the ground is being looked at, and what that leaves out.
///
/// A feature smaller than twice the spacing cannot be drawn and would
/// alias, so an octave fades out as its wavelength nears that; `omitted_m`
/// adds up the most each could have changed the height by. A recipe that
/// scales what these functions return by more than one must scale
/// `omitted_m` with it, and must not feed a faded value to anything steeper
/// than one to one.
#[derive(Clone, Copy, Debug)]
pub struct Detail {
    pub spacing_m: f64,
    pub omitted_m: f64,
    /// What gullies have changed the height by so far, m: apart from the
    /// height, so that a wall they made can be told from one that stands.
    pub cut_m: f64,
}

impl Detail {
    pub fn new(spacing_m: f64) -> Detail {
        Detail { spacing_m, omitted_m: 0.0, cut_m: 0.0 }
    }
    /// How much of a feature of this wavelength is drawn, 0 to 1.
    pub fn shown(&self, wavelength_m: f64) -> f64 {
        smoothstep(2.0, 4.0, wavelength_m / self.spacing_m.max(1e-9))
    }
    /// A sum of octaves from `wavelength_m` down, each `gain` the height of
    /// the last and half its size, within ±`amplitude_m`·Σgainⁱ. `shape`
    /// makes each octave's noise into its height, both from −1 to 1.
    pub fn octaves(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64, shape: impl Fn(f64) -> f64) -> f64 {
        let (mut sum, mut l, mut a) = (0.0, wavelength_m, amplitude_m);
        for i in 0..octaves {
            let w = self.shown(l);
            self.omitted_m += a * (1.0 - w);
            if w > 0.0 {
                sum += a * w * shape(noise(seed.wrapping_add(i as u64 * 7919), scale(p, 1.0 / l)));
            }
            l *= 0.5;
            a *= gain;
        }
        sum
    }
    pub fn fbm(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64) -> f64 {
        self.octaves(seed, p, wavelength_m, amplitude_m, octaves, gain, |n| n)
    }
    /// Sharp crests and round valleys.
    pub fn ridged(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64) -> f64 {
        self.octaves(seed, p, wavelength_m, amplitude_m, octaves, gain, |n| 1.0 - 2.0 * n.abs())
    }
    /// Mountains: sharp crests whose spurs are rough and whose valleys are
    /// smooth, each octave weighed by the one above it. From 0 to about
    /// 2·`amplitude_m`. (An octave that has a finer one below it shown is
    /// itself wholly shown, so the weights are the finest ground's.)
    pub fn crests(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32) -> f64 {
        let (mut sum, mut l, mut a, mut weight) = (0.0, wavelength_m, amplitude_m, 1.0);
        for i in 0..octaves {
            let w = self.shown(l);
            self.omitted_m += a * (1.0 - w);
            if w > 0.0 {
                let n = 1.0 - noise(seed.wrapping_add(i as u64 * 7919), scale(p, 1.0 / l)).abs();
                let n = n * n * weight;
                sum += a * w * n;
                weight = (n * 1.8).min(1.0);
            }
            l *= 0.5;
            a *= 0.5;
        }
        sum
    }
    /// What running water, or falling rock, cuts into ground that slopes as
    /// `slope` (a gradient, metres a metre) at `p`, whose up is `up`: gullies
    /// side by side down the slope, `wavelength_m` apart, with finer ones
    /// running into them, `octaves` sizes in all, each `depth` of its
    /// spacing deep where the ground is steep and less where it is not.
    /// Returns the change of height and the slope with the gullies in it.
    ///
    /// The slope given must be the same at every spacing, so only from what
    /// is always worked out in full or is at least twice `wavelength_m`
    /// wide. (An octave shown at all has all the wider ones wholly shown.)
    ///
    /// The slope must also be continuous over the ground. Where it leaps, the
    /// gullies on either side are cut to other depths and the ground is torn
    /// from top to bottom, by up to their depth. So the ground it is taken
    /// from may have no crease: [`Field::over`], not [`Field::max`].
    ///
    /// `bend` is about how fast the slope itself changes over the ground, per
    /// metre, where that can be too fast for the gullies: near a top, a pass
    /// or a sharp ridge it turns about within less than a gully's width, and
    /// the gullies there would fan out into teeth. So they grow shallower the
    /// farther it turns within one, the widest first, down to nothing. It must
    /// be continuous and the same at every spacing too; 0 leaves them alone.
    ///
    /// After Rune Skovbo Johansen's erosion filter: a wave across the slope
    /// whose phase is blended between lattice corners. Water does not flow
    /// in it: a gully knows the slope at its place and nothing upstream.
    #[allow(clippy::too_many_arguments)]
    pub fn erode(&mut self, seed: u64, p: V, up: V, slope: V, bend: f64, wavelength_m: f64, octaves: u32, depth: f64) -> (f64, V) {
        /// As steep as makes a difference.
        const STEEP: f64 = 0.9;
        /// How far it may turn within one's width before that tells: about a
        /// third of a right angle.
        const TURNS: f64 = 1.0;
        let (mut sum, mut slope, mut l) = (0.0, slope, wavelength_m);
        let (steep2, bend2) = (dot(slope, slope), bend * bend / (TURNS * TURNS));
        for i in 0..octaves {
            let fits = if bend > 0.0 { ((steep2 / (steep2 + bend2 * l * l) - 0.08) / 0.92).max(0.0) } else { 1.0 };
            if fits <= 0.0 {
                l *= 0.5;
                continue;
            }
            // A crest needs more points across it than a swell does, or it is
            // drawn as a saw. Its slope is wanted sooner, for what is cut
            // into it.
            let w = self.shown(0.5 * l);
            let most = depth * l * STEEP * fits;
            self.omitted_m += most * (1.0 - w);
            let steep = length(slope);
            if self.shown(l) > 0.0 && steep > 1e-9 {
                let amplitude = most * steep / (steep * steep + STEEP * STEEP).sqrt();
                let across = scale(cross(up, slope), 1.0 / steep);
                let (c, s) = stripes(seed.wrapping_add(i as u64 * 7919), scale(p, 1.0 / l), across);
                // Sharp crests between round gullies, half and half with a
                // plain wave. A crest is rounded a little: what is cut next
                // follows the slope, which must not leap across it.
                let half = ((1.0 - c).max(0.0) * 0.5 + 0.004).sqrt();
                let (crest, fall) = (1.0 - 2.0 * half, -0.5 * s / half);
                sum += w * amplitude * 0.5 * (c + crest);
                slope = add(slope, scale(across, amplitude * std::f64::consts::TAU / l * 0.5 * (fall - s)));
            }
            l *= 0.5;
        }
        self.cut_m += sum;
        (sum, slope)
    }
    /// The steepest that [`Detail::erode`], given the same, may leave ground
    /// of this steepness at the finest, when here it is `steep` with the
    /// gullies shown at this spacing in it.
    pub fn steepest(&self, mut steep: f64, wavelength_m: f64, octaves: u32, depth: f64) -> f64 {
        let mut l = wavelength_m;
        for _ in 0..octaves {
            if self.shown(l) <= 0.0 {
                steep += depth * 0.9 * std::f64::consts::TAU * steep / (steep * steep + 0.81).sqrt();
            }
            l *= 0.5;
        }
        steep
    }
    /// Broken rock: creases both ways, sharp crests and sharp clefts.
    pub fn broken(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64) -> f64 {
        let ridges = self.octaves(seed, p, wavelength_m, 0.6 * amplitude_m, octaves, gain, |n| 1.0 - 2.4 * n.abs().min(0.8));
        ridges + self.octaves(seed ^ 0x5bd1, p, wavelength_m * 0.71, 0.4 * amplitude_m, octaves, gain, |n| 2.4 * n.abs().min(0.8) - 1.0)
    }
    /// `h` pressed into beds `step_m` thick, `hard` from 0 to 1 as steep
    /// between them as `1 + hard` times what it was.
    pub fn strata(&mut self, h: f64, step_m: f64, hard: f64) -> f64 {
        self.omitted_m *= 1.0 + hard;
        let t = std::f64::consts::TAU;
        h - hard * step_m / t * libm::sin(h / step_m * t)
    }
    /// Beds of unequal thickness, about `step_m`, that need not lie level:
    /// `lie_m` is how far up they are here from where they would be if they
    /// did. As steep between them as `1 + hard` times what it was, where
    /// they lie level. Returns the height, and how many times as steep it is
    /// here: little on a ledge, more on the riser.
    pub fn beds(&mut self, h: f64, lie_m: f64, step_m: f64, hard: f64) -> (f64, f64) {
        self.omitted_m *= 1.0 + hard;
        let t = std::f64::consts::TAU;
        let at = (h - lie_m) / step_m * t;
        let ((s, c), (s2, c2)) = (libm::sincos(at), libm::sincos(at / 0.381 + 1.3));
        (h - hard * step_m / t * (0.62 * s + 0.38 * 0.381 * s2), 1.0 - hard * (0.62 * c + 0.38 * c2))
    }
}

/// Stripes one unit apart that run square to `across` (unit), as the cosine
/// and sine of where in a stripe `p` is. Each lattice corner has its own
/// stripes; between corners they are blended, so stripes fork and join.
fn stripes(seed: u64, p: V, across: V) -> (f64, f64) {
    let Cell { f, corners } = cell(seed, p);
    let u = f.map(fade);
    let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let step = [turn(-across[0]), turn(-across[1]), turn(-across[2])];
    // Where in its stripes the point is for each corner, before its phase.
    let mut at = [turn(dot(f, across)); 8];
    let mut w = [1.0; 8];
    for a in 0..3 {
        for k in 0..1 << a {
            at[k | 1 << a] = mul(at[k], step[a]);
            w[k | 1 << a] = w[k] * u[a];
            w[k] *= 1.0 - u[a];
        }
    }
    let phases = &*PHASES;
    let (mut c, mut s) = (0.0, 0.0);
    for k in 0..8 {
        let v = mul(at[k], phases[(corners[k] >> 59) as usize]);
        c += w[k] * v.0;
        s += w[k] * v.1;
    }
    let l = 1.0 / (c * c + s * s + 0.01).sqrt();
    (c * l, s * l)
}
/// Thirty-two directions round a circle.
static PHASES: std::sync::LazyLock<[(f64, f64); 32]> = std::sync::LazyLock::new(|| std::array::from_fn(|i| turn(i as f64 / 32.0)));

/// Noise at full detail whatever the spacing, from −1 to 1: for masks and
/// warps, which decide where things are.
pub fn mask(seed: u64, p: V, wavelength_m: f64, octaves: u32) -> f64 {
    let (mut sum, mut k, mut a, mut total) = (0.0, 1.0 / wavelength_m, 1.0, 0.0);
    for i in 0..octaves {
        sum += a * noise(seed.wrapping_add(i as u64 * 104_729), scale(p, k));
        total += a;
        k *= 2.0;
        a *= 0.5;
    }
    sum / total
}
/// `p` moved by up to about `reach_m`, smoothly.
pub fn warp(seed: u64, p: V, wavelength_m: f64, reach_m: f64, octaves: u32) -> V {
    add(p, [0, 1, 2].map(|i| reach_m * mask(seed.wrapping_add(i * 15_485_863), p, wavelength_m, octaves)))
}
/// [`mask`] with its gradient, each octave `gain` the height of the last.
pub fn mask_field(seed: u64, p: V, wavelength_m: f64, octaves: u32, gain: f64) -> Field {
    let (mut sum, mut k, mut a, mut total) = (Field::flat(0.0), 1.0 / wavelength_m, 1.0, 0.0);
    for i in 0..octaves {
        let n = noise_field(seed.wrapping_add(i as u64 * 104_729), scale(p, k));
        sum = sum + n.map(n.v * a, k * a);
        total += a;
        k *= 2.0;
        a *= gain;
    }
    sum * (1.0 / total)
}
/// Ranges of mountains, from 0 to about 1, with their slope: crests with
/// spurs off them, smooth in the valleys.
pub fn ranges(seed: u64, p: V, wavelength_m: f64, octaves: u32) -> Field {
    bent_ranges(seed, p, wavelength_m, octaves).0
}
/// [`ranges`], and about how fast the slope itself changes over the ground, per
/// metre ([`Detail::erode`]).
#[inline(always)]
pub fn bent_ranges(seed: u64, p: V, wavelength_m: f64, octaves: u32) -> (Field, f64) {
    let (mut sum, mut weight, mut k, mut a) = (Field::flat(0.0), Field::flat(1.0), 1.0 / wavelength_m, 0.6);
    let mut bend = 0.0;
    for i in 0..octaves {
        let n = noise_field(seed.wrapping_add(i as u64 * 104_729), scale(p, k));
        // Crests a few tens of metres round, not knife edges.
        let round = (n.v * n.v + 0.03 * 0.03).sqrt();
        // By how the crest turns over, which tells some way off it, and by how
        // the noise bends.
        let rise2 = dot(n.g, n.g);
        bend += 2.0 * a * weight.v * k * k * (rise2 * 0.3 / (n.v * n.v + 0.09) + 3.0 * round);
        let n = n.map(1.03 - round, -k * n.v / round);
        let n = n * n * weight;
        sum = sum + n * a;
        weight = (n * 1.6).under(Field::flat(1.0), 0.4);
        k *= 2.0;
        a *= 0.42;
    }
    (sum, bend)
}
/// A [`warp`] that can also turn a gradient found at the warped place back
/// into one at the place itself.
pub struct Warped {
    pub at: V,
    moved: [V; 3],
}
pub fn warp_field(seed: u64, p: V, wavelength_m: f64, reach_m: f64, octaves: u32) -> Warped {
    let by = [0, 1, 2].map(|i| mask_field(seed.wrapping_add(i * 15_485_863), p, wavelength_m, octaves, 0.5) * reach_m);
    Warped { at: add(p, by.map(|b| b.v)), moved: by.map(|b| b.g) }
}
impl Warped {
    pub fn back(&self, f: Field) -> Field {
        let mut g = f.g;
        for (i, m) in self.moved.iter().enumerate() {
            g = add(g, scale(*m, f.g[i]));
        }
        Field { v: f.v, g }
    }
}
