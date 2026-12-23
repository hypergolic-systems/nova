//! A patch's relief (`Terrain::relief`) as two textures of the kinds every
//! graphics card unpacks by itself, a byte a texel each, with their mipmaps.

use nova_terrain::{PatchKey, Terrain, Texel, TEXELS};

/// Both textures', all their mipmaps, one after the other from the largest.
pub struct Relief {
    /// BC3 (DXT5). Alpha: the root of the colour's mean. Red and green: the
    /// red and the green of it as shares of its sum, [`SHARES`] as 0 to 1.
    /// Blue: how much is rock.
    pub colour: Vec<u8>,
    /// BC5: the normal's lean along the patch's x and y, −1 to 1 as 0 to 1.
    pub lean: Vec<u8>,
}

/// From this much, and this much more.
pub const SHARES: [f32; 2] = [0.06, 0.80];

/// Of either texture.
pub const BYTES: usize = {
    let (mut side, mut sum) = (TEXELS, 0);
    loop {
        let blocks = if side < 4 { 1 } else { side / 4 };
        sum += blocks * blocks * 16;
        if side == 1 {
            break sum;
        }
        side /= 2;
    }
};

pub fn relief(terrain: &Terrain, key: PatchKey) -> Relief {
    let mut level = terrain.relief(key);
    let mut side = TEXELS;
    let mut out = Relief { colour: Vec::with_capacity(BYTES), lean: Vec::with_capacity(BYTES) };
    loop {
        for y in (0..side).step_by(4) {
            for x in (0..side).step_by(4) {
                let block: [&Texel; 16] = std::array::from_fn(|k| &level[(y + k / 4).min(side - 1) * side + (x + k % 4).min(side - 1)]);
                out.colour.extend(one(block.map(|t| ((t.colour.iter().sum::<f32>() / 3.0).clamp(0.0, 1.0)).sqrt())));
                out.colour.extend(three(block.map(|t| {
                    let sum = t.colour.iter().sum::<f32>().max(1e-6);
                    let share = |c: f32| (c / sum - SHARES[0]) / SHARES[1];
                    [share(t.colour[0]), share(t.colour[1]), t.rock]
                })));
                for c in 0..2 {
                    out.lean.extend(one(block.map(|t| 0.5 + 0.5 * t.lean[c])));
                }
            }
        }
        if side == 1 {
            return out;
        }
        side /= 2;
        level = (0..side * side)
            .map(|k| {
                let (x, y) = (2 * (k % side), 2 * (k / side));
                let four = [0, 1, 2 * side, 2 * side + 1].map(|d| level[y * 2 * side + x + d]);
                let mean = |f: &dyn Fn(&Texel) -> f32| four.iter().map(f).sum::<f32>() * 0.25;
                Texel { lean: [0, 1].map(|c| mean(&|t| t.lean[c])), colour: [0, 1, 2].map(|c| mean(&|t| t.colour[c])), rock: mean(&|t| t.rock) }
            })
            .collect();
    }
}

/// BC4: two ends of eight bits and the sevenths between them.
fn one(v: [f32; 16]) -> [u8; 8] {
    let v = v.map(|v| v.clamp(0.0, 1.0) * 255.0);
    let (low, high) = v.iter().fold((255f32, 0f32), |(a, b), v| (a.min(*v), b.max(*v)));
    let (low, high) = (low.round(), high.round());
    let mut bits = 0u64;
    if high > low {
        for (i, v) in v.iter().enumerate() {
            // 0 is the high end, 1 the low, and from 2 down from the high.
            let down = ((high - v) / (high - low) * 7.0).round().clamp(0.0, 7.0) as u64;
            let index = match down {
                0 => 0,
                7 => 1,
                d => d + 1,
            };
            bits |= index << (3 * i);
        }
    }
    let b = bits.to_le_bytes();
    [high as u8, low as u8, b[0], b[1], b[2], b[3], b[4], b[5]]
}

/// BC1: two ends of 5, 6 and 5 bits and the thirds between them, the ends
/// those of the line through the middle along which the colours spread.
fn three(v: [[f32; 3]; 16]) -> [u8; 8] {
    let v = v.map(|c| c.map(|c| c.clamp(0.0, 1.0)));
    let mean: [f32; 3] = std::array::from_fn(|c| v.iter().map(|v| v[c]).sum::<f32>() / 16.0);
    let mut spread = [[0f32; 3]; 3];
    for v in &v {
        for a in 0..3 {
            for b in 0..3 {
                spread[a][b] += (v[a] - mean[a]) * (v[b] - mean[b]);
            }
        }
    }
    // The way they spread most, found from the axis they spread most along.
    let most = (0..3).max_by(|a, b| spread[*a][*a].total_cmp(&spread[*b][*b])).unwrap_or(0);
    let mut along = spread[most];
    for _ in 0..4 {
        let next: [f32; 3] = std::array::from_fn(|a| (0..3).map(|b| spread[a][b] * along[b]).sum());
        let l = next.iter().fold(0f32, |m, c| m.max(c.abs()));
        if l <= 1e-12 {
            break;
        }
        along = next.map(|c| c / l);
    }
    let l2 = along.iter().map(|c| c * c).sum::<f32>();
    let on = |v: &[f32; 3]| if l2 > 1e-12 { (0..3).map(|c| (v[c] - mean[c]) * along[c]).sum::<f32>() / l2 } else { 0.0 };
    let (low, high) = v.iter().map(on).fold((f32::MAX, f32::MIN), |(a, b), t| (a.min(t), b.max(t)));
    const MOST: [f32; 3] = [31.0, 63.0, 31.0];
    let end = |t: f32| -> [u16; 3] { std::array::from_fn(|c| ((mean[c] + along[c] * t).clamp(0.0, 1.0) * MOST[c]).round() as u16) };
    let packed = |e: [u16; 3]| e[0] << 11 | e[1] << 5 | e[2];
    let (mut a, mut b) = (end(high), end(low));
    if packed(a) < packed(b) {
        std::mem::swap(&mut a, &mut b);
    }
    let mut bits = 0u32;
    if packed(a) != packed(b) {
        let real = |e: [u16; 3]| -> [f32; 3] { std::array::from_fn(|c| e[c] as f32 / MOST[c]) };
        let (a, b) = (real(a), real(b));
        let way: [f32; 3] = std::array::from_fn(|c| b[c] - a[c]);
        let l2 = way.iter().map(|c| c * c).sum::<f32>();
        for (i, v) in v.iter().enumerate() {
            let t = (0..3).map(|c| (v[c] - a[c]) * way[c]).sum::<f32>() / l2;
            let index = [0, 2, 3, 1][(t * 3.0).round().clamp(0.0, 3.0) as usize];
            bits |= index << (2 * i);
        }
    }
    let ([a0, a1], [b0, b1], i) = (packed(a).to_le_bytes(), packed(b).to_le_bytes(), bits.to_le_bytes());
    [a0, a1, b0, b1, i[0], i[1], i[2], i[3]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack_one(b: &[u8; 8]) -> [f32; 16] {
        let (high, low) = (b[0] as f32, b[1] as f32);
        let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
        std::array::from_fn(|i| {
            let down = match bits >> (3 * i) & 7 {
                0 => 0,
                1 => 7,
                k => k - 1,
            };
            (high + (low - high) * down as f32 / 7.0) / 255.0
        })
    }
    fn unpack_three(b: &[u8; 8]) -> [[f32; 3]; 16] {
        let end = |k: usize| {
            let e = u16::from_le_bytes([b[k], b[k + 1]]);
            [(e >> 11) as f32 / 31.0, (e >> 5 & 63) as f32 / 63.0, (e & 31) as f32 / 31.0]
        };
        let (a, z, bits) = (end(0), end(2), u32::from_le_bytes([b[4], b[5], b[6], b[7]]));
        std::array::from_fn(|i| {
            let t = [0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0][(bits >> (2 * i) & 3) as usize];
            std::array::from_fn(|c| a[c] + (z[c] - a[c]) * t)
        })
    }

    /// A block unpacks to what it was made of, within a step of what lies
    /// between its ends and the rounding of those.
    #[test]
    fn blocks_unpack_to_what_was_packed() {
        for k in 0..200 {
            let r = |i: usize| (libm(k as f32 * 12.9898 + i as f32 * 78.233) * 43758.547).fract().abs();
            let (from, wide) = (r(90) * 0.7, r(91) * 0.3);
            let v: [f32; 16] = std::array::from_fn(|i| from + wide * r(i));
            for (a, b) in v.iter().zip(unpack_one(&one(v))) {
                assert!((a - b).abs() <= wide / 14.0 + 1.01 / 255.0, "{a} came back as {b}");
            }
            // Colours on a line, as two grounds and what lies between them.
            let (p, q): ([f32; 3], [f32; 3]) = (std::array::from_fn(|c| r(50 + c)), std::array::from_fn(|c| r(60 + c)));
            let v: [[f32; 3]; 16] = std::array::from_fn(|i| std::array::from_fn(|c| p[c] + (q[c] - p[c]) * r(i)));
            for (a, b) in v.iter().zip(unpack_three(&three(v))) {
                for c in 0..3 {
                    assert!((a[c] - b[c]).abs() <= (p[c] - q[c]).abs() / 6.0 + 1.5 / 31.0, "{a:?} came back as {b:?}");
                }
            }
        }
    }

    /// No ground is of a hue the colour texture has no value for.
    #[test]
    fn every_ground_has_a_hue_the_texture_can_hold() {
        for p in nova_terrain::recipe::all() {
            for k in 0..p.palette.len() {
                let mut m = [0.0; nova_terrain::MATERIALS];
                m[k] = 1.0;
                for upright in [1.0, 0.0] {
                    let c = p.colour(&m, upright);
                    let sum: f32 = c.iter().sum();
                    for v in [c[0], c[1]] {
                        assert!(sum == 0.0 || (SHARES[0]..=SHARES[0] + SHARES[1]).contains(&(v / sum)), "{}'s material {k} is {c:?}", p.name);
                    }
                }
            }
        }
    }
    fn libm(x: f32) -> f32 {
        x.sin()
    }
}
