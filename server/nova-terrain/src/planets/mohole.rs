//! The Mohole under its funnel, as a volume (`crate::volume`): the vent the
//! last of Moho's gas blew out of, drained.
//!
//! The funnel ends in a bench. Through that goes a mouth, and under it a
//! throat; then three bells, each blown out wider than the one above ends,
//! and none quite under another, so that their walls overhang and their
//! floors are left as ledges. They end in the roof of the chamber the magma
//! stood in: as it drained it left its shores on the walls and a crust on the
//! floor, still hot in the cracks. One passage goes round from the second
//! ledge to the chamber, another to a small room beside it.

use crate::math::{dot, hash, length, noise, scale, smoothstep, sub, unit, V};
use crate::volume::{block, soft_min, NARROWS_M};

/// The mouth's radius, m, and the most the air is wide or high above the
/// bench.
pub const MOUTH_M: f64 = 72.0;
/// The chamber's floor, under the bench at the mouth.
pub const FLOOR: f64 = -780.0;
/// The rock is worked out more coarsely from here down.
pub const DEEP: f64 = -130.0;

/// What is cut round an axis: where that is, and the outline from its top to
/// its bottom, how far out and how high.
struct Turned {
    at: [f64; 2],
    outline: &'static [[f64; 2]],
}
const SHAFT: [Turned; 3] = [
    Turned { at: [0.0, 0.0], outline: &[[0.0, NARROWS_M + MOUTH_M], [MOUTH_M, NARROWS_M], [74.0, -6.0], [58.0, -34.0], [44.0, -78.0], [41.0, -100.0], [45.0, -128.0], [62.0, -190.0], [76.0, -248.0], [78.0, -262.0], [0.0, -262.0]] },
    Turned { at: [20.0, -12.0], outline: &[[0.0, -232.0], [40.0, -232.0], [41.0, -276.0], [56.0, -340.0], [72.0, -402.0], [76.0, -418.0], [0.0, -418.0]] },
    Turned { at: [-6.0, 16.0], outline: &[[0.0, -388.0], [43.0, -388.0], [44.0, -432.0], [58.0, -484.0], [84.0, -540.0], [84.0, -580.0], [0.0, -580.0]] },
];

/// The chamber: its middle, and half its length and width and its height
/// over that.
const CHAMBER: V = [45.0, -25.0, -740.0];
const CHAMBER_HALF: V = [215.0, 150.0, 235.0];
/// The small room.
const ROOM: V = [-282.0, 116.0, -757.0];
const ROOM_M: f64 = 40.0;
/// The passages, and half their widths.
const ROUND: ([V; 5], f64) = ([[62.0, -58.0, -397.0], [138.0, -108.0, -432.0], [196.0, -130.0, -502.0], [205.0, -80.0, -620.0], [196.0, -55.0, -700.0]], 21.0);
const ASIDE: ([V; 4], f64) = ([[-130.0, -5.0, -762.0], [-195.0, 22.0, -762.0], [-238.0, 72.0, -762.0], [-275.0, 110.0, -762.0]], 21.0);
/// What still holds the roof up: where, and how thick at its waist.
const PILLARS: [([f64; 2], f64); 2] = [([128.0, -78.0], 11.0), ([112.0, 52.0], 8.0)];

/// A box all of its air is in: x and y.
pub const BOX: [[f64; 2]; 2] = [[-338.0, 286.0], [-202.0, 172.0]];

pub fn column(x: f64, y: f64, over: f64, margin: f64) -> bool {
    let away = (x * x + y * y).sqrt();
    if away < MOUTH_M + 24.0 + margin {
        return true;
    }
    if over >= DEEP {
        return false;
    }
    let flat = |p: V| [p[0], p[1], 0.0];
    let q = [(x - CHAMBER[0]) / (CHAMBER_HALF[0] + 24.0 + margin), (y - CHAMBER[1]) / (CHAMBER_HALF[1] + 24.0 + margin)];
    let shaft = SHAFT.iter().any(|t| libm::hypot(x - t.at[0], y - t.at[1]) < 100.0 + margin);
    let passage = |(way, wide): (&[V], f64)| way.windows(2).any(|s| from_line([x, y, 0.0], flat(s[0]), flat(s[1])) < wide + 12.0 + margin);
    shaft || q[0] * q[0] + q[1] * q[1] < 1.0 || libm::hypot(x - ROOM[0], y - ROOM[1]) < ROOM_M + 12.0 + margin || passage((&ROUND.0, ROUND.1)) || passage((&ASIDE.0, ASIDE.1))
}

fn from_line(p: V, a: V, b: V) -> f64 {
    let (to, way) = (sub(p, a), sub(b, a));
    length(sub(to, scale(way, (dot(to, way) / dot(way, way)).clamp(0.0, 1.0))))
}

/// How far outside a turned outline a place is, `r` from its axis.
fn outside(outline: &[[f64; 2]], r: f64, z: f64) -> f64 {
    let (mut near, mut within) = (f64::MAX, false);
    for s in outline.windows(2) {
        let ([ar, az], [br, bz]) = (s[0], s[1]);
        let (wr, wz) = (br - ar, bz - az);
        let t = (((r - ar) * wr + (z - az) * wz) / (wr * wr + wz * wz)).clamp(0.0, 1.0);
        let (dr, dz) = (r - ar - t * wr, z - az - t * wz);
        near = near.min(dr * dr + dz * dz);
        if (az > z) != (bz > z) && r < ar + (z - az) / (bz - az) * wr {
            within = !within;
        }
    }
    if within { -near.sqrt() } else { near.sqrt() }
}

/// About how far outside an ellipsoid a place is.
fn off_round(p: V, middle: V, half: V) -> f64 {
    let q: V = std::array::from_fn(|i| (p[i] - middle[i]) / half[i]);
    let slope = length(std::array::from_fn(|i| q[i] / half[i]));
    let out = length(q);
    if slope > 1e-9 { out * (out - 1.0) / slope } else { -half[0].min(half[1]).min(half[2]) }
}

const SEED: u64 = 0x4d4f_484f_4c45;
/// Under this the chamber's own ground begins.
const BELOW: f64 = -560.0;
/// The floor under the shaft, where what fell in lies.
const HEAP: [f64; 2] = [-4.0, 12.0];

/// How far a place on the floor is from the nearest crack of its crust, m.
fn crack(x: f64, y: f64) -> f64 {
    const PLATE: f64 = 46.0;
    let cell = [(x / PLATE).floor() as i64, (y / PLATE).floor() as i64];
    let site = |a: i64, b: i64| {
        let h = hash(SEED + 20, cell[0] + a, cell[1] + b, 0);
        [((cell[0] + a) as f64 + 0.12 + 0.76 * unit(h, 0)) * PLATE - x, ((cell[1] + b) as f64 + 0.12 + 0.76 * unit(h, 1)) * PLATE - y]
    };
    let mut own = ([0.0; 2], f64::MAX, (0, 0));
    for b in -1..=1 {
        for a in -1..=1 {
            let s = site(a, b);
            let d = s[0] * s[0] + s[1] * s[1];
            if d < own.1 {
                own = (s, d, (a, b));
            }
        }
    }
    let mut least = f64::MAX;
    for b in -2..=2 {
        for a in -2..=2 {
            if (own.2 .0 + a, own.2 .1 + b) == own.2 {
                continue;
            }
            let s = site(own.2 .0 + a, own.2 .1 + b);
            let way = [s[0] - own.0[0], s[1] - own.0[1]];
            let far = libm::hypot(way[0], way[1]);
            least = least.min((0.5 * (s[0] + own.0[0]) * way[0] + 0.5 * (s[1] + own.0[1]) * way[1]) / far.max(1e-6));
        }
    }
    least.max(0.0)
}

/// How far the crust's cracks gape, 0 to 1: here and there, and all over the
/// small room.
fn gapes(x: f64, y: f64) -> f64 {
    let room = smoothstep(80.0, 45.0, libm::hypot(x - ROOM[0], y - ROOM[1]));
    let heap = smoothstep(95.0, 60.0, libm::hypot(x - HEAP[0], y - HEAP[1]));
    let some = smoothstep(-0.05, 0.40, noise(SEED + 21, [x / 88.0, y / 88.0, 0.5]) + 0.12);
    some.max(0.9 * room) * (1.0 - heap)
}

/// The same crack, wavering.
fn floor_crack(x: f64, y: f64) -> f64 {
    let q = [x / 24.0, y / 24.0, 0.5];
    crack(x + 5.0 * noise(SEED + 22, q), y + 5.0 * noise(SEED + 23, q))
}

pub fn rock(p: V) -> f64 {
    let [x, y, z] = p;
    let mut air = f64::MAX;
    for (i, t) in SHAFT.iter().enumerate() {
        let (dx, dy) = (x - t.at[0], y - t.at[1]);
        let away = (dx * dx + dy * dy).sqrt();
        let (top, bottom) = (t.outline[0][1], t.outline[t.outline.len() - 1][1]);
        if z > top + 60.0 || z < bottom - 60.0 {
            air = air.min((z - top).max(bottom - z).max(away - 100.0));
            continue;
        }
        let round = 1.0 / away.max(1.0);
        let s = SEED + 2 * i as u64;
        let ragged = smoothstep(4.0, 34.0, away) * (5.5 * noise(s, [dx * round * 1.5, dy * round * 1.5, z / 62.0]) + 2.6 * noise(s + 1, [dx * round * 4.1, dy * round * 4.1, z / 31.0]));
        air = soft_min(air, outside(t.outline, (away - ragged).max(0.0), z), 7.0);
    }
    if z < BELOW + 90.0 {
        let swell = 15.0 * noise(SEED + 8, scale(p, 1.0 / 95.0)) + 6.0 * noise(SEED + 9, scale(p, 1.0 / 41.0));
        air = soft_min(air, off_round(p, CHAMBER, CHAMBER_HALF) + swell, 16.0);
    }
    let mut aside = f64::MAX;
    for (way, wide) in [(&ROUND.0[..], ROUND.1), (&ASIDE.0[..], ASIDE.1)] {
        let near = way.windows(2).map(|s| from_line(p, s[0], s[1])).fold(f64::MAX, f64::min) - wide;
        if near < 60.0 {
            air = soft_min(air, near + 2.2 * noise(SEED + 10, scale(p, 1.0 / 29.0)), 12.0);
        } else {
            air = air.min(near);
        }
        aside = aside.min(near);
    }
    let room = off_round(p, ROOM, [ROOM_M, ROOM_M, 0.75 * ROOM_M]);
    air = soft_min(air, room, 10.0);

    // Nothing below moves a wall more than this.
    const ROUGH: f64 = 9.0;
    if air > ROUGH {
        return air;
    }
    if air > -ROUGH {
        // Beds that stand out or are eaten back, and what broke off.
        let fine = smoothstep(DEEP + 8.0, DEEP + 40.0, z);
        let bed = noise(SEED + 11, [x / 85.0, y / 85.0, z / 9.5]);
        air += 2.8 * noise(SEED + 12, scale(p, 1.0 / 27.0)) + 1.5 * noise(SEED + 13, [x / 13.0, y / 13.0, z / 11.0]) + 2.0 * bed;
        if fine > 0.0 {
            air += fine * (0.8 * noise(SEED + 14, [x / 4.8, y / 4.8, z / 4.0]) + 1.2 * noise(SEED + 15, [x / 60.0, y / 60.0, z / 3.8]));
        }
    }
    if z > BELOW + 180.0 {
        return air;
    }
    let mut rock = air;
    // The shores the magma left as it sank, wide here and gone there.
    for (i, (level, wide)) in [(-742.0, 26.0), (-760.0, 13.0)].into_iter().enumerate() {
        let wide = wide * smoothstep(-0.35, 0.35, noise(SEED + 16 + i as u64, [x / 120.0, y / 120.0, 0.5]));
        rock = -soft_min(-rock, -(level - z).min(off_round(p, CHAMBER, CHAMBER_HALF) + wide).min(aside.min(room) - 3.0), 4.0);
    }
    // What still stands between floor and roof.
    const ROOF: f64 = BELOW + 60.0;
    for (at, waist) in PILLARS {
        let up = (z.min(ROOF) - FLOOR) / 205.0 - 0.45;
        let thick = waist + 52.0 * up * up + 2.0 * noise(SEED + 18, scale(p, 1.0 / 19.0));
        rock = rock.max(((thick - libm::hypot(x - at[0], y - at[1])) * 0.85).min(ROOF - z));
    }
    if z > FLOOR + 48.0 {
        // No farther than what lies on the floor stands up.
        return rock.max(FLOOR + 26.0 - z);
    }
    // The floor, and what fell on it.
    let from_heap = libm::hypot(x - HEAP[0], y - HEAP[1]);
    let heap = smoothstep(88.0, 0.0, from_heap);
    let floor = |x: f64, y: f64| FLOOR + 0.8 * noise(SEED + 24, [x / 55.0, y / 55.0, 0.5]) + 19.0 * smoothstep(88.0, 0.0, libm::hypot(x - HEAP[0], y - HEAP[1]));
    let mut here = floor(x, y) + heap * 2.2 * noise(SEED + 25, [x / 12.0, y / 12.0, 0.5]);
    let open = gapes(x, y);
    if open > 0.0 && z < FLOOR + 14.0 {
        here -= 4.5 * open * smoothstep(5.0 * open, 1.0, floor_crack(x, y));
    }
    rock = -soft_min(-rock, z - here, 6.0);
    const APART: f64 = 17.0;
    let cell = [(x / APART).floor() as i64, (y / APART).floor() as i64];
    for b in -1..=1 {
        for a in -1..=1 {
            let h = hash(SEED + 26, cell[0] + a, cell[1] + b, 0);
            let at = [((cell[0] + a) as f64 + unit(h, 0)) * APART, ((cell[1] + b) as f64 + unit(h, 1)) * APART];
            let near = smoothstep(100.0, 55.0, libm::hypot(at[0] - HEAP[0], at[1] - HEAP[1]));
            if unit(h, 2) > 0.02 + 0.6 * near {
                continue;
            }
            let size = 3.4 + 4.0 * unit(h, 3) * unit(h, 4) + 1.2 * near;
            let q = [x - at[0], y - at[1], z - (floor(at[0], at[1]) + 0.35 * size)];
            if length(q) < 1.8 * size + 4.0 {
                rock = rock.max(-block(h, q, size));
            }
        }
    }
    rock
}

/// How hot the rock is: in the cracks of the floor's crust, and in some that
/// go up the walls and are cold before they are half way.
pub fn heat(p: V) -> f64 {
    let [x, y, z] = p;
    let mut hot = 0.0f64;
    if z < FLOOR + 12.0 {
        hot = gapes(x, y) * smoothstep(7.5, 0.0, floor_crack(x, y));
    }
    let up = smoothstep(-330.0, -760.0, z);
    if up > 0.0 {
        let some = smoothstep(0.05, 0.42, noise(SEED + 30, scale(p, 1.0 / 120.0)) + 0.16 * up);
        if some > 0.0 {
            let n = noise(SEED + 31, scale(p, 1.0 / 64.0)) + 0.16 * noise(SEED + 32, scale(p, 1.0 / 19.0));
            // Its slope is about two in its own unit of length.
            hot = hot.max(some * (0.35 + 0.65 * up) * smoothstep(6.0, 0.0, n.abs() * 32.0));
        }
    }
    hot
}
